//! Hit testing: source offset to caret geometry and back.
//!
//! The geometry helpers are free functions over `(atoms, line box, metrics)`
//! in one coordinate system, so [`LayoutView`] (block-relative maps, rebased
//! lines) reuses exactly the arithmetic [`Layout`] uses at absolute offsets.
//! Atoms are cached per display line (see `AtomCache`), so a caret query does
//! not re-shape the line.

use std::ops::Range;

use kern_core::Affinity;

use crate::geometry::{Point, Rect};
use crate::layout::{AtomCache, Layout, LineBox, CARET_WIDTH};
use crate::metrics::{ShapeStyle, TextMetrics};
use crate::stops::LineStops;

/// Rich document line boxes include paragraph spacing. Keep the caret on
/// the actual text, also when drawing the IME candidate window near it.
pub(crate) fn text_caret<M: TextMetrics>(
    line: &LineBox,
    x: f32,
    metrics: &M,
    style: ShapeStyle,
) -> Rect {
    let (y, height) = if metrics.document_layout() {
        let scale = style.scale();
        let top = (line.baseline - metrics.ascent() * scale).clamp(0.0, line.height);
        (
            line.y + top,
            (metrics.line_height() * scale).min(line.height - top),
        )
    } else {
        (line.y, line.height)
    };
    Rect::new(line.x + x, y, CARET_WIDTH, height)
}

impl<M: TextMetrics> Layout<M> {
    /// Caret rectangle for source `source` (Before affinity).
    ///
    /// `source` is clamped to the document's block span; an offset in a gap
    /// between blocks clamps to the end of the previous block. The rectangle
    /// spans the text height at the caret's x, excluding paragraph spacing.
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
    /// `After` takes the start of the next one. Inside a shaped cluster,
    /// `Before` paints at the cluster start and `After` at its end.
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
        if let Some(rect) = data
            .atoms
            .grid()
            .and_then(|g| g.caret(line, source, display, affinity, &self.metrics))
        {
            return Some(rect);
        }
        let stops = cached_stops(
            &data.atoms,
            &data.map,
            data.map.source(),
            line.source.start,
            line_index,
            line,
            &self.metrics,
            data.base,
        )?;
        let x = stops.x_at_with(display, affinity);
        Some(text_caret(line, x, &self.metrics, data.base))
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
        if let Some(offset) = data
            .atoms
            .grid()
            .and_then(|g| g.hit(line, point, affinity, &data.map))
        {
            return Some(offset);
        }
        // Clamp x to the clicked line before choosing a stop: a point past a
        // wrapped line's end must resolve to that line's end, never to a stop
        // of a later line. The width is sanitized so a malformed metrics
        // cannot make the clamp panic.
        let max_x = if line.width.is_nan() {
            0.0
        } else {
            line.width.max(0.0)
        };
        // Pen positions are line-local and the line starts at `line.x` (the
        // content inset): a click in the margin clamps to the line's
        // start/end, never to a pen x of it.
        let x = if point.x.is_nan() {
            0.0
        } else {
            (point.x - line.x).clamp(0.0, max_x)
        };
        let stops = cached_stops(
            &data.atoms,
            &data.map,
            data.map.source(),
            line.source.start,
            line_index,
            line,
            &self.metrics,
            data.base,
        )?;
        let display = stops.nearest_display(x, affinity)?;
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

/// Cached stops of one visual line, in the map's own (block-relative)
/// coordinates.
///
/// `line_key` must be unique per visual line within the cache owner: the flat
/// line index for [`Layout`], the local line index for a block slot. Atoms and
/// stops come from the same cache, so a caret query neither re-shapes nor
/// re-walks a line it already visited.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cached_stops<M: TextMetrics>(
    cache: &AtomCache,
    map: &kern_core::DisplayMap,
    text: &str,
    source: usize,
    line_key: usize,
    line: &LineBox,
    metrics: &M,
    base: ShapeStyle,
) -> Option<LineStops> {
    let index = map.line_of_source(source)?;
    let atoms = cache.atoms(map, text, index, metrics, base);
    Some(cache.stops(line_key, &atoms, line, metrics, 0, 0))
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
