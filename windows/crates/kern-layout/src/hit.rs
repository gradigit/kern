//! Hit testing: source offset to caret geometry and back.
//!
//! The geometry helpers are free functions over `(display map, source text,
//! metrics, line box)` in one coordinate system, so [`LayoutView`] (block-
//! relative maps, rebased lines) reuses exactly the arithmetic [`Layout`]
//! uses at absolute offsets.

use std::ops::Range;

use kern_core::Affinity;

use crate::geometry::{Point, Rect};
use crate::layout::{atom_advance, display_line_atoms, Layout, LineBox, CARET_WIDTH};
use crate::metrics::TextMetrics;

impl<M: TextMetrics> Layout<M> {
    /// Caret rectangle for source `source` (Before affinity).
    ///
    /// `source` is clamped to the document's block span; an offset in a gap
    /// between blocks clamps to the end of the previous block. The rectangle
    /// is one caret width wide at the caret's x, on the owning line's top with
    /// that line's height.
    pub fn caret_rect(&self, source: usize) -> Option<Rect> {
        self.caret_rect_with(source, Affinity::Before)
    }

    /// [`caret_rect`](Self::caret_rect) with an explicit affinity.
    ///
    /// The affinity matters where several source positions share one display
    /// offset (hidden runs) or a source position has none of its own (inside a
    /// widget): `Before` takes the smallest preimage, `After` the largest -
    /// the display map's contract. It also picks the side of a shared line
    /// boundary: `Before` can stay at the end of the previous visual line,
    /// `After` takes the start of the next one.
    pub fn caret_rect_with(&self, source: usize, affinity: Affinity) -> Option<Rect> {
        if self.lines.is_empty() {
            return None;
        }
        let (block, source) = self.block_for_source(source)?;
        let data = &self.data[block];
        let display = data.map.source_to_display(source, affinity);
        // A source offset inside a CRLF break has a display offset that is not
        // a caret position; snap it to the break start.
        let display = data.map.normalize_caret_position(display);
        let line_index = self.caret_line(block, source, affinity)?;
        let line = &self.lines[line_index];
        let x = x_at_display(&data.map, &data.source, &self.metrics, line, display);
        Some(Rect::new(line.x + x, line.y, CARET_WIDTH, line.height))
    }

    /// Source offset of the caret nearest to `point` (Before affinity).
    ///
    /// `y` is clamped to the document, `x` to the clicked line
    /// (`[0, line.width]`), and the nearest caret boundary of that line wins;
    /// ties go left for `Before` and right for `After`. The result is clamped
    /// into the clicked line's source range and is always a caret position for
    /// the display map: char boundary, never strictly inside a widget or a
    /// surrogate pair.
    pub fn offset_at_point(&self, point: Point) -> Option<usize> {
        self.offset_at_point_with(point, Affinity::Before)
    }

    /// [`offset_at_point`](Self::offset_at_point) with an explicit affinity
    /// for resolving collapsed (zero-width) positions.
    pub fn offset_at_point_with(&self, point: Point, affinity: Affinity) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let line_index = self.summary.line_at_y(point.y)?;
        let line = &self.lines[line_index];
        let data = &self.data[line.block];
        // Clamp x to the clicked line before choosing a stop: a point past a
        // wrapped line's end must resolve to that line's end, never to a stop
        // of a later line.
        let x = if point.x.is_nan() {
            0.0
        } else {
            point.x.clamp(0.0, line.width)
        };
        let display = nearest_display(&data.map, &data.source, &self.metrics, line, x, affinity)?;
        let source = data.map.display_to_source_with(display, affinity);
        Some(source.clamp(line.source.start, line.source.end))
    }

    /// Visual line owning `source` inside `block`.
    fn caret_line(&self, block: usize, source: usize, affinity: Affinity) -> Option<usize> {
        let block_layout = &self.blocks[block];
        let candidates = &self.lines[block_layout.lines.clone()];
        caret_line_among(candidates, source, affinity).map(|line| block_layout.lines.start + line)
    }
}

/// One visual line's ranges, the fields line-boundary logic needs.
pub(crate) trait LineGeometry {
    fn source(&self) -> &Range<usize>;
    fn display(&self) -> &Range<usize>;
    fn content_display(&self) -> &Range<usize>;
}

impl LineGeometry for LineBox {
    fn source(&self) -> &Range<usize> {
        &self.source
    }

    fn display(&self) -> &Range<usize> {
        &self.display
    }

    fn content_display(&self) -> &Range<usize> {
        &self.content_display
    }
}

/// Visual line owning `source` among `lines`, with the shared-boundary rule
/// of [`Layout::caret_rect_with`].
///
/// The line is found by source containment first, so an empty-display line is
/// reachable even when every later line shares its display offset. At a shared
/// boundary `Before` keeps the caret at the end of the previous line when that
/// line has drawable content and the two display ranges touch (a soft wrap or
/// hidden break, not a visible break); `After` takes the later line.
pub(crate) fn caret_line_among(
    lines: &[impl LineGeometry],
    source: usize,
    affinity: Affinity,
) -> Option<usize> {
    let mut position = lines
        .iter()
        .rposition(|line| line.source().start <= source)?;
    if affinity == Affinity::Before
        && position > 0
        && lines[position].source().start == source
        && lines[position - 1].source().end == source
        // Only a soft boundary (no visible break on the previous line)
        // keeps the caret upstream; a hard break belongs to the next line.
        && lines[position - 1].content_display().end == lines[position - 1].display().end
        && !lines[position - 1].content_display().is_empty()
    {
        position -= 1;
    }
    Some(position)
}

/// Pen x within `line` at display offset `target`.
pub(crate) fn x_at_display<M: TextMetrics>(
    map: &kern_core::DisplayMap,
    source: &str,
    metrics: &M,
    line: &LineBox,
    target: usize,
) -> f32 {
    let mut x = 0.0;
    walk_line_stops(map, source, metrics, line, |display, stop_x| {
        if display <= target {
            x = stop_x;
        }
    });
    x
}

/// Visit every caret stop of `line` in display order as `(display, x)`.
///
/// Stops are bounded to the line: atom boundaries inside
/// `[line.display.start, line.display.end]`, the line's content end (when it
/// owns a break) and the line's display end. A hidden run contributes two
/// stops at one x, an astral char never contributes a stop inside its
/// surrogate pair, and no stop of a later line is ever visited.
pub(crate) fn walk_line_stops<M: TextMetrics>(
    map: &kern_core::DisplayMap,
    source: &str,
    metrics: &M,
    line: &LineBox,
    mut visit: impl FnMut(usize, f32),
) {
    let Some(display_line_index) = map.line_of_source(line.source.start) else {
        return;
    };
    let display_line = &map.lines()[display_line_index];
    let atoms = display_line_atoms(map, source, display_line, metrics);
    let mut x = 0.0f32;
    let mut started = false;
    for atom in &atoms {
        if !started {
            if atom.display.start >= line.display.start {
                started = true;
                // The visual line starts here: pen positions are line-local
                // (tab stops restart at every visual line).
                x = 0.0;
            } else {
                continue;
            }
        }
        if atom.display.start >= line.display.end {
            break;
        }
        visit(atom.display.start, x);
        x += atom_advance(atom, x, metrics);
        visit(atom.display.end, x);
    }
    // The content end is a caret stop of its own: for an empty display line
    // (a bare break) it is the only position before the break, and without it
    // the break end would own the line's single x.
    if display_line.content_display.end >= line.display.start
        && display_line.content_display.end < line.display.end
    {
        visit(display_line.content_display.end, x);
    }
    visit(line.display.end, x);
}

/// Display offset of the stop nearest to `x`.
pub(crate) fn nearest_display<M: TextMetrics>(
    map: &kern_core::DisplayMap,
    source: &str,
    metrics: &M,
    line: &LineBox,
    x: f32,
    affinity: Affinity,
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    walk_line_stops(map, source, metrics, line, |display, stop_x| {
        let distance = (stop_x - x).abs();
        let better = match best {
            None => true,
            Some((_, best_distance)) => match affinity {
                Affinity::Before => distance < best_distance,
                Affinity::After => distance <= best_distance,
            },
        };
        if better {
            best = Some((display, distance));
        }
    });
    best.map(|(display, _)| display)
}
