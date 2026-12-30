//! Native table rows occupy one entry in the vertical height index. Each
//! cell wraps independently, so a single source row can have several text
//! baselines. These fragments are also the geometry for keyboard input,
//! painting, accessibility, selection, find and point hit testing.
use super::{Atom, Grid, Table};
use crate::layout::{atom_advance, AtomKind};
use crate::{LineBox, LineStops, Point, Rect, ShapeStyle, TextMetrics};
use kern_core::{Affinity, DisplayMap};
use std::ops::Range;

/// One independently shaped line within a table cell. Geometry and
/// offsets follow the same coordinate conventions as the owning layout.
#[derive(Debug, Clone, PartialEq)]
pub struct CellLine {
    /// Cell number from the left, starting at zero.
    pub column: usize,
    /// One line of this cell. Its line number is the containing table row.
    pub line: LineBox,
    /// Horizontal caret positions relative to the cell line's left edge.
    pub stops: LineStops,
}

impl CellLine {
    pub(crate) fn absolute(&self, owner: &LineBox, source: usize, display: usize) -> Self {
        let mut line = self.line.clone();
        line.block = owner.block;
        line.x += owner.x;
        line.y += owner.y;
        for range in [&mut line.source, &mut line.content_source] {
            range.start += source;
            range.end += source;
        }
        for range in [&mut line.display, &mut line.content_display] {
            range.start += display;
            range.end += display;
        }
        Self {
            column: self.column,
            line,
            stops: self.stops.rebased(source, display),
        }
    }
}

impl Grid {
    pub(crate) fn cells(&self, row: usize) -> Option<&[CellLine]> {
        self.wrapped
            .get(row)
            .filter(|row| !row.is_empty())
            .map(Vec::as_slice)
    }

    pub(crate) fn cell_for_source(
        &self,
        row: usize,
        source: usize,
        affinity: Affinity,
    ) -> Option<&CellLine> {
        let cells = self.cells(row)?;
        let at = cells
            .partition_point(|c| c.line.source.start <= source)
            .saturating_sub(1);
        let cell = &cells[at];
        if affinity == Affinity::Before
            && at > 0
            && cell.line.source.start == source
            && cells[at - 1].line.source.end == source
            && cells[at - 1].column == cell.column
        {
            return cells.get(at - 1);
        }
        Some(cell)
    }

    pub(crate) fn caret(
        &self,
        line: &LineBox,
        source: usize,
        display: usize,
        affinity: Affinity,
        metrics: &impl TextMetrics,
    ) -> Option<Rect> {
        let cell = self.cell_for_source(line.line, source, affinity)?;
        let mut rect = crate::hit::text_caret(
            &cell.line,
            cell.stops.x_at_with(display, affinity),
            metrics,
            ShapeStyle::REGULAR,
        );
        rect.x += line.x;
        rect.y += line.y;
        Some(rect)
    }

    pub(crate) fn hit(
        &self,
        line: &LineBox,
        point: Point,
        affinity: Affinity,
        map: &DisplayMap,
    ) -> Option<usize> {
        let cells = self.cells(line.line)?;
        let col = self.dividers.partition_point(|x| *x <= point.x - line.x);
        let start = cells.partition_point(|c| c.column < col);
        let end = cells.partition_point(|c| c.column <= col);
        let col = cells.get(start..end)?;
        let at = col
            .partition_point(|c| c.line.y <= point.y - line.y)
            .saturating_sub(1);
        let cell = col.get(at)?;
        let x = point.x - line.x - cell.line.x;
        let display = cell.stops.nearest_display(x, affinity)?;
        Some(
            map.display_to_source_with(display, affinity)
                .clamp(cell.line.source.start, cell.line.source.end),
        )
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(self)
            + std::mem::size_of_val(&*self.dividers)
            + self
                .horizontal
                .as_ref()
                .map_or(0, |h| h.align.capacity() * std::mem::size_of::<f32>())
            + self.wrapped.capacity() * std::mem::size_of::<Vec<CellLine>>()
            + self
                .wrapped
                .iter()
                .map(|row| {
                    row.capacity() * std::mem::size_of::<CellLine>()
                        + row.iter().map(|c| c.stops.heap_bytes()).sum::<usize>()
                })
                .sum::<usize>()
    }
}

/// Minimum widths include the widest indivisible cluster in each column.
/// Cap the larger natural widths at a common level. This gives short
/// columns their natural size before spending the balance on longer text.
fn columns(minimum: &[f32], full: &[f32], width: f32, pad: f32) -> Option<Vec<f32>> {
    let available = width - (minimum.len() as f32 * 2.0 * pad);
    let required = minimum.iter().sum::<f32>();
    if !available.is_finite() || available < required {
        return None;
    }
    let mut widths = minimum.to_vec();
    let mut left = available - required;
    let mut open: Vec<usize> = (0..full.len()).collect();
    while !open.is_empty() {
        let share = left / open.len() as f32;
        let before = open.len();
        open.retain(|&i| {
            let extra = (full[i] - widths[i]).max(0.0);
            if extra < share {
                widths[i] += extra;
                left -= extra;
                false
            } else {
                true
            }
        });
        if before == open.len() {
            for &i in &open {
                widths[i] += share;
            }
            break;
        }
    }
    Some(widths)
}

fn wrap(
    atoms: &[Atom],
    width: f32,
    metrics: &impl TextMetrics,
    out: &mut Vec<(Range<usize>, f32)>,
) {
    out.clear();
    let mut start = 0;
    while start < atoms.len() {
        let mut end = start;
        let mut x = 0.0;
        let mut last = None;
        while let Some(atom) = atoms.get(end) {
            if atom.kind == AtomKind::CellBreak {
                break;
            }
            let advance = atom_advance(atom, x, metrics);
            if x > 0.0 && x + advance > width {
                if let Some((split, w)) = last {
                    end = split;
                    x = w;
                }
                break;
            }
            x += advance;
            end += 1;
            if atom.break_after && x > 0.0 {
                last = Some((end, x));
            }
        }
        out.push((start..end, x));
        start = end
            + usize::from(
                atoms
                    .get(end)
                    .is_some_and(|a| a.kind == AtomKind::CellBreak),
            );
    }
    if atoms.is_empty() || atoms.last().is_some_and(|a| a.kind == AtomKind::CellBreak) {
        out.push((start..start, 0.0));
    }
}

fn cell_range(len: usize, pipes: &[(usize, f32)], column: usize) -> Range<usize> {
    let start = if column == 0 {
        0
    } else {
        pipes[column - 1].0 + 1
    };
    let end = pipes.get(column).map_or(len, |p| p.0);
    start..end
}

pub(super) fn wrapped(
    map: &DisplayMap,
    metrics: &impl TextMetrics,
    width: f32,
    mut rows: Vec<Vec<Atom>>,
    pipes: &[Vec<(usize, f32)>],
    spec: super::ColumnSpec<'_>,
) -> Option<Table> {
    let super::ColumnSpec {
        first,
        paged,
        horizontal,
        depth,
        left,
        align,
        formulas,
    } = spec;
    let em = metrics.line_height();
    let mut minimum = vec![metrics.advance(' ').max(1.0); align.len()];
    let mut full = minimum.clone();
    for (row, (atoms, boundaries)) in rows.iter().zip(pipes).enumerate() {
        if first && row == 1 {
            continue;
        }
        if boundaries.is_empty() {
            return None;
        }
        for c in 0..align.len() {
            let span = cell_range(atoms.len(), boundaries, c + left);
            let mut x = 0.0;
            for atom in &atoms[span] {
                if atom.kind == AtomKind::CellBreak {
                    full[c] = full[c].max(x);
                    x = 0.;
                    continue;
                }
                let w = atom_advance(atom, x, metrics);
                let min = if atom.kind == AtomKind::Tab {
                    metrics.tab_advance(0.0)
                } else if atom.kind == AtomKind::Math
                    || (atom.kind == AtomKind::Widget && atom.widget_height > em)
                {
                    w.min(em)
                } else {
                    w
                };
                minimum[c] = minimum[c].max(min);
                x += w;
            }
            full[c] = full[c].max(x);
        }
    }
    let pad = (em * 0.25)
        .min(width / (align.len() as f32 * 12.0))
        .max(1.0);
    let columns = if horizontal.is_some() {
        full
    } else if paged {
        // Widths must be independent of which subset of rows is resident.
        let stride = width / align.len() as f32 - 2. * pad;
        if !stride.is_finite() || minimum.iter().any(|&w| w > stride) {
            return None;
        }
        vec![stride; align.len()]
    } else {
        columns(&minimum, &full, width, pad)?
    };
    let mut right = 0.;
    let mut dividers = Vec::new();
    for &w in &columns {
        right += w + 2. * pad;
        dividers.push(right);
    }
    dividers.pop();
    let mut wrapped = Vec::with_capacity(rows.len());
    let mut ranges = Vec::new();
    for (row, (atoms, boundaries)) in rows.iter_mut().zip(pipes).enumerate() {
        let mut cells = Vec::with_capacity(align.len());
        if !first || row != 1 {
            let mut x = pad;
            for (col, &w) in columns.iter().enumerate() {
                let span = cell_range(atoms.len(), boundaries, col + left);
                let anchor = boundaries
                    .get(col + left)
                    .map(|p| (atoms[p.0].source.start, atoms[p.0].display.start))
                    .unwrap_or((
                        map.lines()[row].content_source.end,
                        map.lines()[row].content_display.end,
                    ));
                let content = &mut atoms[span];
                if content
                    .first()
                    .is_some_and(|a| a.bidi.flow != crate::bidi::Flow::Plain)
                {
                    crate::bidi::resolve(content, map.source(), map.block().start);
                }
                for atom in content.iter_mut() {
                    if atom.kind == AtomKind::Math {
                        let entry = &map.entries()[map.entry_at_source(atom.source.start)?];
                        if let kern_core::DisplayKind::Math { styles, text } = &entry.kind {
                            let style = ShapeStyle::from_set(*styles).with_bold(
                                (first && row == 0) || ShapeStyle::from_set(*styles).bold,
                            );
                            formulas.fit(atom, text, style, w, metrics);
                        }
                    }
                    if atom.kind == AtomKind::Widget && atom.advance > w && atom.widget_height > em
                    {
                        atom.widget_height *= w / atom.advance;
                        atom.advance = w;
                    }
                }
                wrap(content, w, metrics, &mut ranges);
                let mut y = 0.0;
                for (i, (part, len)) in ranges.iter().enumerate() {
                    let (source, display) = if part.is_empty() {
                        let (s, d) = part
                            .start
                            .checked_sub(1)
                            .and_then(|j| content.get(j))
                            .map_or(anchor, |a| (a.source.end, a.display.end));
                        (s..s, d..d)
                    } else {
                        let start = &content[part.start];
                        let end = &content[part.end - 1];
                        (
                            start.source.start..end.source.end,
                            start.display.start..end.display.end,
                        )
                    };
                    let (mut height, baseline) = metrics.line_geometry(
                        em,
                        ShapeStyle::REGULAR,
                        first && row == 0 && i == 0,
                        depth,
                    );
                    height += content[part.clone()]
                        .iter()
                        .map(|a| a.widget_height)
                        .fold(em, f32::max)
                        - em;
                    let line = LineBox {
                        block: 0,
                        line: row,
                        content_source: source.clone(),
                        content_display: display.clone(),
                        source,
                        display,
                        x: x + (w - len).max(0.) * align[col],
                        y,
                        width: *len,
                        height,
                        baseline,
                    };
                    let stops = LineStops::from_atoms(&content[part.clone()], &line, metrics, 0, 0);
                    cells.push(CellLine {
                        column: col,
                        line,
                        stops,
                    });
                    y += height;
                }
                x += w + 2.0 * pad;
            }
        }
        wrapped.push(cells);
    }
    Some(Table {
        grid: Grid {
            width: if horizontal.is_some() {
                right
            } else {
                right.min(width)
            },
            horizontal,
            dividers: dividers.into(),
            wrapped,
        },
        rows: Vec::new(),
    })
}
