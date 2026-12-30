//! Shape each row once. Tables with room use separator advances to align
//! cells. Constrained tables wrap the same clusters inside each column.
pub(crate) mod cells;
pub(crate) mod overflow;
use kern_core::{DisplayKind, DisplayMap, StyleSet};
use overflow::Horizontal;

use crate::layout::{display_line_atoms, Atom, AtomKind};
use crate::{ShapeStyle, TextMetrics};

/// A hidden separator still needs a hit target so a click can reveal
/// the Markdown. Revealing it restores the full text row.
pub(crate) fn divider_geometry(metrics: &impl TextMetrics) -> (f32, f32) {
    let height = metrics.line_height() * 0.35;
    (height, height * 0.8)
}

/// One allocation shared by all the rows of a fitted table. Positions are
/// relative to the left edge. The two outside borders are implicit.
#[derive(Debug)]
pub(crate) struct Grid {
    pub width: f32,
    pub dividers: std::rc::Rc<[f32]>,
    wrapped: Vec<Vec<cells::CellLine>>,
    pub(crate) horizontal: Option<Horizontal>,
}

pub(crate) struct Table {
    pub rows: Vec<Vec<Atom>>,
    pub grid: Grid,
}

struct ColumnSpec<'a> {
    first: bool,
    paged: bool,
    horizontal: Option<Horizontal>,
    depth: usize,
    left: usize,
    align: &'a [f32],
    formulas: &'a crate::math::Formulas,
}

pub(crate) fn aligned_rows<M: TextMetrics>(
    map: &DisplayMap,
    metrics: &M,
    width: f32,
    index: &kern_core::BlockIndex,
    position: usize,
    formulas: &crate::math::Formulas,
) -> Option<Table> {
    let block = &index.blocks()[position];
    let first = block.starts_block();
    let depth = block.container_path().len();
    let paged = block.leaf.is_page();
    if !metrics.document_layout()
        || !block.starts_line()
        || (first && !map.lines().get(1)?.content_display.is_empty())
    {
        return None;
    }
    let visual_lines = map.lines().len();
    let mut needs_cells = paged;
    let mut rows = Vec::with_capacity(visual_lines);
    let mut widths: Vec<f32> = Vec::new();
    let mut separators = Vec::with_capacity(visual_lines);
    let mut max_tail = 0.0_f32;
    let start = map.block().start;
    let mut edges = None;
    for (row, line) in map.lines().iter().enumerate() {
        let style = if first && row == 0 {
            ShapeStyle::BOLD
        } else {
            ShapeStyle::REGULAR
        };
        let atoms = display_line_atoms(map, map.source(), line, metrics, style);
        needs_cells |= atoms
            .first()
            .is_some_and(|a| a.bidi.flow != crate::bidi::Flow::Plain);
        let mut pipes = Vec::new();
        let mut cell = 0.0;
        for (idx, atom) in atoms.iter().enumerate() {
            needs_cells |= matches!(
                atom.kind,
                AtomKind::Tab | AtomKind::Widget | AtomKind::Math | AtomKind::CellBreak
            );
            cell += crate::layout::atom_advance(atom, cell, metrics);
            if atom.kind != AtomKind::Text
                || &map.source()[atom.source.start - start..atom.source.end - start] != "|"
            {
                continue;
            }
            // Decoration distinguishes actual separators from escaped
            // pipes, code spans and literal text.
            let entry = &map.entries()[map.entry_at_source(atom.source.start)?];
            if !matches!(entry.kind, DisplayKind::Text { styles } if styles.contains(StyleSet::MARKER))
            {
                continue;
            }
            let column = pipes.len();
            if column == widths.len() {
                if !rows.is_empty() || (column >= 64 && !index.options().horizontal_tables) {
                    return None;
                }
                widths.push(0.0);
            }
            widths[column] = widths[column].max(cell);
            pipes.push((idx, cell));
            cell = 0.0;
        }
        if !line.content_display.is_empty() {
            // Do not turn a partial, ragged or revealed table into a grid.
            if (first && row == 1) || pipes.is_empty() || pipes.len() != widths.len() {
                return None;
            }
            let first = &atoms[pipes.first()?.0];
            let last = &atoms[pipes.last()?.0];
            let leading = map.source()
                [line.content_source.start - start..first.source.start - start]
                .trim()
                .is_empty();
            let trailing = map.source()[last.source.end - start..line.content_source.end - start]
                .trim()
                .is_empty();
            // In an open-sided table an empty edge cell looks like
            // an outside pipe. Only the header establishes the convention.
            if let Some((left, right)) = edges {
                if (left && !leading) || (right && !trailing) {
                    return None;
                }
            } else {
                edges = Some((leading, trailing));
            }
        }
        max_tail = max_tail.max(cell);
        separators.push(pipes);
        rows.push(atoms);
    }
    let natural = widths.iter().sum::<f32>() + max_tail;
    if widths.is_empty() {
        return None;
    }
    // Use only spare space. Even a table without spaces around its pipes
    // needs a little separation between adjacent values when room permits.
    let (leading, trailing) = edges?;
    let left = usize::from(leading);
    let right = widths.len().checked_sub(usize::from(trailing))?;
    if right < left {
        return None;
    }
    let rule;
    let divider = if first {
        let range = &map.lines().get(1)?.content_source;
        &map.source()[range.start - start..range.end - start]
    } else {
        let first = index.logical_blocks(position).start;
        let buf = index.text_buffer();
        let header = buf.char_to_line(index.blocks()[first].range.start);
        rule = buf.line(header + 1)?;
        &rule
    };
    let align: Vec<_> = divider
        .trim()
        .trim_matches('|')
        .split('|')
        .map(|c| {
            let c = c.trim();
            if !c.ends_with(':') {
                0.0
            } else if c.starts_with(':') {
                0.5
            } else {
                1.0
            }
        })
        .collect();
    if align.len() != right - left + 1 {
        return None;
    }
    if natural > width || needs_cells {
        return cells::wrapped(
            map,
            metrics,
            width,
            rows,
            &separators,
            ColumnSpec {
                first,
                paged,
                horizontal: index.options().horizontal_tables.then(|| Horizontal {
                    key: index.blocks()[index.logical_blocks(position).start].id,
                    last: block.ends_block(),
                    paged,
                    align: if paged { align.clone() } else { Vec::new() },
                }),
                depth,
                left,
                align: &align,
                formulas,
            },
        );
    }
    let padding = (metrics.line_height() * 0.5).min((width - natural) / widths.len() as f32);
    let mut x = 0.0;
    let mut dividers = Vec::with_capacity(right - left);
    for (i, &cell) in widths.iter().enumerate() {
        x += cell + padding;
        if (left..right).contains(&i) {
            dividers.push(x - (padding + metrics.advance('|').min(cell)) * 0.5);
        }
    }
    let mut widest = 0.0_f32;
    for (atoms, pipes) in rows.iter_mut().zip(separators) {
        // Put alignment padding in the preceding separator's advance.
        // The same geometry feeds paint, mouse hit testing and selection.
        let mut previous: Option<usize> = None;
        for (i, (idx, actual)) in pipes.into_iter().enumerate() {
            let extra = widths[i] - actual;
            let shift = if let Some(prev) = previous {
                let shift = extra * align[i - left];
                atoms[prev].advance += shift;
                shift
            } else {
                0.0
            };
            atoms[idx].advance += extra - shift + padding;
            previous = Some(idx);
        }
        let mut w: f32 = atoms.iter().map(|a| a.advance).sum();
        if let Some(last) = previous.filter(|_| !trailing) {
            let extra = (x + max_tail - w).max(0.0) * align[right - left];
            atoms[last].advance += extra;
            w += extra;
        }
        widest = widest.max(w);
    }
    Some(Table {
        grid: Grid {
            width: widest,
            dividers: dividers.into(),
            wrapped: Vec::new(),
            horizontal: None,
        },
        rows,
    })
}
