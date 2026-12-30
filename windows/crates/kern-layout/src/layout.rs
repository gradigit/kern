//! Line layout: wrapping display lines into [`LineBox`]es.

use std::ops::Range;

use kern_core::{
    Affinity, BlockIndex, DecorationPiece, DisplayKind, DisplayLine, DisplayMap, InlineCache,
    Reveal, WidgetKind,
};

use crate::metrics::{Cluster, MockMetrics, ShapeStyle, TextMetrics, WidgetSize};
use crate::summary::HeightSummary;

/// Caret thickness of [`crate::Rect`] results, in pixels.
pub(crate) const CARET_WIDTH: f32 = 1.0;

/// A quote card has space above its title and under its final wrapped line.
pub(crate) fn card_spacing(
    em: f32,
    height: f32,
    baseline: f32,
    first: bool,
    last: bool,
) -> (f32, f32) {
    let top = if first { em * 0.78 } else { 0.0 };
    let bottom = if last { em * 0.48 } else { 0.0 };
    (height + top + bottom, baseline + top)
}

/// One visual line: a display line (or a wrapped piece of one) with its
/// source, display and pixel geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct LineBox {
    /// Index of the block this line belongs to.
    pub block: usize,
    /// Visual line index within the block (0-based over wrapped lines).
    pub line: usize,
    /// Full source byte range, the line break included.
    pub source: Range<usize>,
    /// Full display range (UTF-16 units), the line break included.
    pub display: Range<usize>,
    /// Drawable source range: `source` without the line break.
    pub content_source: Range<usize>,
    /// Drawable display range: `display` without the line break.
    pub content_display: Range<usize>,
    /// Left edge: the layout's content inset (0 without one).
    pub x: f32,
    /// Top edge, assigned from the height summary.
    pub y: f32,
    /// Advance width of the drawable content.
    pub width: f32,
    /// Height in pixels: the metrics line height, grown when the line holds a
    /// widget taller than a line (an image).
    pub height: f32,
    /// Baseline offset from `y`.
    pub baseline: f32,
}

impl LineBox {
    /// Bottom edge (`y + height`).
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

/// One block's slice of the layout.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockLayout {
    pub block: usize,
    /// The block's absolute source range.
    pub source: Range<usize>,
    /// The block's absolute display range.
    pub display: Range<usize>,
    /// Flat line indices owned by this block.
    pub lines: Range<usize>,
    /// Sum of the block's line heights.
    pub height: f32,
}

/// The lines and blocks visible at one scroll offset.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewport {
    /// The clamped scroll offset the range was computed from.
    pub top: f32,
    /// Requested viewport height (negative clamps to zero).
    pub height: f32,
    /// Visible lines, half-open.
    pub lines: Range<usize>,
    /// Blocks spanned by the visible lines, half-open.
    pub blocks: Range<usize>,
}

/// Per-block inputs retained for hit testing.
pub(crate) struct BlockData {
    pub(crate) map: DisplayMap,
    /// Base style of the block (headings bold, code monospace), applied under
    /// the inline styles of every text entry.
    pub(crate) base: ShapeStyle,
    pub(crate) atoms: AtomCache,
}

/// A headless layout of a whole document at one width.
///
/// Build it with [`Layout::build`] (deterministic mock metrics) or
/// [`Layout::build_with_metrics`]. The layout owns the display maps it
/// measured, so hit testing needs no index and no reparse.
pub struct Layout<M: TextMetrics = MockMetrics> {
    pub(crate) width: f32,
    /// Horizontal inset of the content column: every line starts at `x =
    /// inset` and wraps at `content_width(width, inset)`.
    pub(crate) inset: f32,
    pub(crate) metrics: M,
    pub(crate) blocks: Vec<BlockLayout>,
    pub(crate) lines: Vec<LineBox>,
    pub(crate) summary: HeightSummary,
    pub(crate) display: Range<usize>,
    pub(crate) data: Vec<BlockData>,
}

impl<M: TextMetrics> std::fmt::Debug for Layout<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Layout")
            .field("width", &self.width)
            .field("blocks", &self.blocks.len())
            .field("lines", &self.lines.len())
            .field("display", &self.display)
            .field("total_height", &self.total_height())
            .finish()
    }
}

impl Layout<MockMetrics> {
    /// Lay out `index` at `width` with deterministic monospace mock metrics.
    ///
    /// Convenience for tests and headless tools; a renderer uses
    /// [`Layout::build_with_metrics`] with its real metrics.
    pub fn build(index: &BlockIndex, width: f32) -> Self {
        Self::build_with_metrics(index, width, MockMetrics::monospace())
    }

    /// [`build`](Self::build) with the Markdown markers selected by `reveal`
    /// shown as text.
    ///
    /// The editor view uses this to reveal the markers on the caret's line:
    /// revealed markers are visible text, so they can change wrapping and
    /// therefore line heights.
    pub fn build_with_reveal(index: &BlockIndex, width: f32, reveal: Reveal) -> Self {
        Self::build_with_metrics_and_reveal(index, width, MockMetrics::monospace(), reveal)
    }
}

/// The width text wraps at inside a symmetric `inset` content column:
/// `width - 2*inset`, clamped at zero.
///
/// `inset == 0` returns `width` unchanged - the pre-inset path, exact for
/// every width, negative and infinite ones included. A non-finite inset is
/// no inset (see [`sanitized_inset`]).
pub fn content_width(width: f32, inset: f32) -> f32 {
    let inset = sanitized_inset(inset);
    if inset == 0.0 {
        width
    } else {
        (width - 2.0 * inset).max(0.0)
    }
}

/// The horizontal inset that centers a readable column of `readable` pixels
/// in `width`: `(width - readable) / 2`, or zero when there is no column, it
/// does not fit, or the width is not a usable length.
///
/// Never negative and never non-finite: a window narrower than the readable
/// width gets no margin (the text uses the full width).
pub fn centered_inset(width: f32, readable: Option<f32>) -> f32 {
    let Some(readable) = readable else {
        return 0.0;
    };
    if !width.is_finite() || width <= 0.0 || !readable.is_finite() || readable <= 0.0 {
        return 0.0;
    }
    ((width - readable) / 2.0).max(0.0)
}

/// Clamp an inset to a finite, non-negative margin: `NaN` and infinities are
/// no inset.
pub(crate) fn sanitized_inset(inset: f32) -> f32 {
    if inset.is_finite() {
        inset.max(0.0)
    } else {
        0.0
    }
}

impl<M: TextMetrics> Layout<M> {
    /// Lay out `index` at `width` with `metrics`.
    ///
    /// Every block is decorated with no markers revealed, wrapped to `width`,
    /// and indexed by [`HeightSummary`]. [`build_with_metrics_and_reveal`] is
    /// the same build with markers shown.
    ///
    /// Width handling: `+inf` disables wrapping (nothing overflows); `NaN` is
    /// treated as `0`; `width <= 0` (including `-inf`) forces one atom per
    /// line, since no atom can fit after the first. A negative or NaN width
    /// never panics.
    ///
    /// [`build_with_metrics_and_reveal`]: Self::build_with_metrics_and_reveal
    pub fn build_with_metrics(index: &BlockIndex, width: f32, metrics: M) -> Self {
        Self::build_with_metrics_and_reveal(index, width, metrics, Reveal::NONE)
    }

    /// [`build_with_metrics`](Self::build_with_metrics) with `reveal`.
    ///
    /// `reveal` selects which Markdown markers are decorated as visible text
    /// (see [`Reveal`]): the editor passes the caret so the marker on its line
    /// is editable, and everything else stays hidden. It is passed to every
    /// block; a block outside the caret's line or construct sees no change.
    ///
    /// Width handling is [`build_with_metrics`](Self::build_with_metrics)'s.
    pub fn build_with_metrics_and_reveal(
        index: &BlockIndex,
        width: f32,
        metrics: M,
        reveal: Reveal,
    ) -> Self {
        Self::build_with_inset(index, width, metrics, reveal, 0.0)
    }

    /// Lay out `index` in a content column inset by `inset` pixels on both
    /// sides, with `metrics` and `reveal`.
    ///
    /// Every line box starts at `x = inset` and text wraps at
    /// [`content_width(width, inset)`](content_width): the full `width` stays
    /// the layout's (and the caller's) coordinate space, the column is just
    /// narrower. `inset` is clamped to a finite non-negative margin; a
    /// non-finite one is no inset.
    ///
    /// `inset == 0` is exactly the uninset layout: the wrapping width is
    /// passed through unchanged.
    pub fn build_with_inset(
        index: &BlockIndex,
        width: f32,
        metrics: M,
        reveal: Reveal,
        inset: f32,
    ) -> Self {
        let width = if width.is_nan() { 0.0 } else { width };
        let inset = sanitized_inset(inset);
        let wrap_width = content_width(width, inset);
        let line_height = metrics.line_height();
        let ascent = metrics.ascent();
        let block_count = index.blocks().len();
        let mut cache = InlineCache::default();
        let mut blocks = Vec::with_capacity(block_count);
        let mut lines: Vec<LineBox> = Vec::new();
        let mut data = Vec::with_capacity(block_count);
        let mut display_base = 0usize;
        let mut wrap_scratch = WrapScratch::default();

        for block_index in 0..block_count {
            let map = DisplayMap::build_cached_with_tasks(
                &mut cache,
                index,
                block_index,
                reveal,
                display_base,
                metrics.document_layout(),
            );
            let block_range = map.block();
            let block_display = map.display();
            // The block base style has no display-map carrier: headings and
            // code blocks get theirs from the block kind.
            let base = metrics.block_style(index.blocks()[block_index].layout_leaf());
            let depth = index.blocks()[block_index].container_path().len();
            let indent = metrics.block_indent(depth, wrap_width);
            let first_line = lines.len();
            let atoms = AtomCache::default();
            let table = (index.blocks()[block_index].semantic_leaf()
                == kern_core::BlockKind::Table)
                .then(|| atoms.table_lines(&map, &metrics, wrap_width - indent, index, block_index))
                .flatten();
            if let Some(rows) = table {
                lines.extend(rows.into_iter().map(|mut row| {
                    row.block = block_index;
                    row.x = inset + indent;
                    row
                }));
            } else if map.lines().is_empty() {
                // Empty block: still one line box, so every block occupies
                // vertical space and the summary has an entry per block.
                lines.push(LineBox {
                    block: block_index,
                    line: 0,
                    source: block_range.clone(),
                    display: block_display.clone(),
                    content_source: block_range.clone(),
                    content_display: block_display.clone(),
                    x: inset + indent,
                    y: 0.0,
                    width: 0.0,
                    height: line_height,
                    baseline: ascent,
                });
            } else {
                let mut builder = LineBuilder {
                    map: &map,
                    cache: &atoms,
                    source: map.source(),
                    metrics: &metrics,
                    width: wrap_width - indent,
                    inset: inset + indent,
                    block: block_index,
                    base,
                    ascent,
                    out: &mut lines,
                    scratch: &mut wrap_scratch,
                };
                for display_line in map.lines() {
                    builder.push_display_line(display_line);
                }
                for (line_number, line) in lines[first_line..].iter_mut().enumerate() {
                    line.line = line_number;
                }
            }

            let callout = depth != 0 && map.callout_kind().is_some();
            for line in &mut lines[first_line..] {
                if atoms.grid().is_some() {
                    break;
                }
                let paragraph_start = line.line == 0
                    && !index.is_source()
                    && index.blocks()[block_index].starts_block();
                (line.height, line.baseline) = if index.blocks()[block_index].leaf
                    == kern_core::BlockKind::Table
                    && metrics.document_layout()
                    && line.content_display.is_empty()
                {
                    crate::table::divider_geometry(&metrics)
                } else {
                    metrics.block_line_geometry(
                        line.height,
                        index.blocks()[block_index].layout_leaf(),
                        base,
                        paragraph_start,
                        depth,
                    )
                };
                if callout {
                    (line.height, line.baseline) = card_spacing(
                        metrics.line_height(),
                        line.height,
                        line.baseline,
                        paragraph_start,
                        line.source.end == map.block().end,
                    );
                }
            }
            let height: f32 = lines[first_line..].iter().map(|line| line.height).sum();
            blocks.push(BlockLayout {
                block: block_index,
                source: block_range,
                display: block_display.clone(),
                lines: first_line..lines.len(),
                height,
            });
            display_base = block_display.end;
            data.push(BlockData { map, base, atoms });
        }

        // One numeric model for heights: exact f64 prefixes, exposed as f32
        // tops. A line's height is the difference of consecutive tops, so
        // `y + height` is exactly the next `y`, the f32 running sum is exactly
        // `total_height`, and the summary (rebuilt from those heights) agrees
        // with the line boxes at any fractional metrics.
        let mut tops = Vec::with_capacity(lines.len() + 1);
        let mut prefix = 0.0f64;
        tops.push(0.0f32);
        for line in &lines {
            prefix += f64::from(line.height);
            tops.push(prefix as f32);
        }
        for (line_index, line) in lines.iter_mut().enumerate() {
            line.y = tops[line_index];
            line.height = tops[line_index + 1] - tops[line_index];
        }
        let heights: Vec<f32> = lines.iter().map(|line| line.height).collect();
        let mut summary = HeightSummary::new();
        summary.rebuild(&heights);
        for block in &mut blocks {
            block.height = lines[block.lines.clone()]
                .iter()
                .map(|line| line.height)
                .sum();
        }

        Self {
            width,
            inset,
            metrics,
            blocks,
            lines,
            summary,
            display: 0..display_base,
            data,
        }
    }

    /// The full layout width in pixels (the coordinate space lines live in,
    /// inset included).
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The horizontal content inset in pixels (0 without one).
    pub fn inset(&self) -> f32 {
        self.inset
    }

    /// The width text wraps at: `width - 2*inset`, clamped at zero (see
    /// [`content_width`]).
    pub fn content_width(&self) -> f32 {
        content_width(self.width, self.inset)
    }

    /// The metrics the layout was measured with.
    pub fn metrics(&self) -> &M {
        &self.metrics
    }

    /// Per-block geometry, in document order.
    pub fn blocks(&self) -> &[BlockLayout] {
        &self.blocks
    }

    /// Every visual line, in document order.
    pub fn lines(&self) -> &[LineBox] {
        &self.lines
    }

    /// One visual line by flat index.
    pub fn line(&self, line: usize) -> Option<&LineBox> {
        self.lines.get(line)
    }

    /// Number of blocks.
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Number of visual lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The document's absolute display range (UTF-16 units).
    pub fn display(&self) -> Range<usize> {
        self.display.clone()
    }

    /// Total height in pixels.
    pub fn total_height(&self) -> f32 {
        self.summary.total()
    }

    /// The height summary over every visual line.
    pub fn summary(&self) -> &HeightSummary {
        &self.summary
    }

    /// The display map of one block, as laid out.
    pub fn display_map(&self, block: usize) -> Option<&DisplayMap> {
        self.data.get(block).map(|data| &data.map)
    }

    /// Wrapped cell fragments of this row in source order.
    pub fn cell_lines(&self, line: usize) -> Option<impl Iterator<Item = crate::CellLine> + '_> {
        let row = self.line(line)?;
        let cells = self.data.get(row.block)?.atoms.grid()?.cells(row.line)?;
        Some(cells.iter().map(move |cell| cell.absolute(row, 0, 0)))
    }

    /// The caret stops of visual line `line`, in document coordinates.
    ///
    /// One walk of the line's shaped atoms: cluster boundaries, widget edges,
    /// the content end and the display end, with the exact pen x the layout
    /// measured. Hit testing and the shell's paint plan both consume it, so no
    /// consumer re-derives per-char geometry.
    ///
    /// The walk is cached per line (a `Layout` is immutable), so repeated
    /// queries hand out the same shared stops without re-measuring.
    /// Independently wrapped cells have separate stops in [`Self::cell_lines`].
    pub fn line_stops(&self, line: usize) -> Option<crate::LineStops> {
        let line_box = self.line(line)?;
        let data = self.data.get(line_box.block)?;
        if data
            .atoms
            .grid()
            .and_then(|g| g.cells(line_box.line))
            .is_some()
        {
            return None;
        }
        // A block whose map has no lines still has one synthetic line box:
        // it has no atoms, but its single stop is real.
        let atoms = match data.map.line_of_source(line_box.source.start) {
            Some(display_line) => data.atoms.atoms(
                &data.map,
                data.map.source(),
                display_line,
                &self.metrics,
                data.base,
            ),
            None => std::rc::Rc::new(Vec::new()),
        };
        // A `Layout` is immutable: the walk is cached per flat line index.
        Some(
            data.atoms
                .stops(line, &atoms, line_box, &self.metrics, 0, 0),
        )
    }

    /// The source text of one block.
    pub fn block_source(&self, block: usize) -> Option<&str> {
        self.data.get(block).map(|data| data.map.source())
    }

    /// The block's base shaping style: the style of its block kind, which the
    /// layout applies under every inline style when it shapes the block's text
    /// (headings are bold, code blocks monospace).
    ///
    /// A paint consumer unions this with an entry's inline style to get the
    /// exact style the run was measured with.
    pub fn block_base_style(&self, block: usize) -> Option<ShapeStyle> {
        self.data.get(block).map(|data| data.base)
    }

    /// Block containing vertical position `y` (clamped to the document).
    pub fn block_at_y(&self, y: f32) -> Option<usize> {
        let line = self.summary.line_at_y(y)?;
        self.lines.get(line).map(|line| line.block)
    }

    /// Flat index of the line containing display offset `display`, with the
    /// later line winning at a shared boundary.
    ///
    /// An offset at a line start belongs to the later line (the ropey rule
    /// the display map uses too); offsets past the document clamp to the last
    /// line. This is [`line_at_display_with`](Self::line_at_display_with) with
    /// [`Affinity::After`].
    pub fn line_at_display(&self, display: usize) -> Option<usize> {
        self.line_at_display_with(display, Affinity::After)
    }

    /// [`line_at_display`](Self::line_at_display) with an explicit affinity.
    ///
    /// A display offset shared by several lines is the end of some and the
    /// start of others (hidden runs, empty-display lines, soft-wrap
    /// boundaries). `After` takes the later line - the plain lookup and
    /// `DisplayMap::line_of_display` - while `Before` takes the earliest line
    /// ending at `display`, so a selection end or an upstream caret can be
    /// painted at the end of the previous visual line.
    pub fn line_at_display_with(&self, display: usize, affinity: Affinity) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let mut index = self
            .lines
            .partition_point(|line| line.display.start <= display)
            .saturating_sub(1)
            .min(self.lines.len() - 1);
        if affinity == Affinity::Before {
            while index > 0 && self.lines[index - 1].display.end == display {
                index -= 1;
            }
        }
        Some(index)
    }

    /// Flat index of the line containing source `source`.
    ///
    /// The line is found by source containment (an offset at a line start
    /// belongs to the later line), so empty-display lines are reachable even
    /// when many lines share one display offset.
    pub fn line_at_source(&self, source: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let (block, source) = self.block_for_source(source)?;
        let block_layout = &self.blocks[block];
        let candidates = &self.lines[block_layout.lines.clone()];
        let position = candidates
            .iter()
            .rposition(|line| line.source.start <= source)?;
        Some(block_layout.lines.start + position)
    }

    /// Display offset (UTF-16 units) of source `source`, Before affinity.
    ///
    /// Clamped like [`block_for_source`](Self::block_for_source): offsets in a
    /// gap between blocks map to the previous block's display end.
    pub fn display_at_source(&self, source: usize) -> Option<usize> {
        let (block, source) = self.block_for_source(source)?;
        Some(
            self.data[block]
                .map
                .source_to_display(source, kern_core::Affinity::Before),
        )
    }

    /// Lines and blocks visible at scroll offset `scroll_y` with viewport
    /// `height`.
    ///
    /// The scroll offset is clamped to `[0, total - height]` (zero when the
    /// document is shorter than the viewport), so scrolling past the end
    /// shows the last page instead of nothing. A line is visible when it
    /// intersects `[top, top + height)`: first is the number of lines that end
    /// at or before `top`, last is the number of lines that start before
    /// `top + height`. Zero-height lines at the top boundary are therefore
    /// skipped, and zero-height lines between visible lines are included.
    pub fn viewport(&self, scroll_y: f32, height: f32) -> Viewport {
        let height = if height.is_nan() {
            0.0
        } else {
            height.max(0.0)
        };
        let total = self.total_height();
        let max_top = (total - height).max(0.0);
        let top = if scroll_y.is_nan() {
            0.0
        } else {
            scroll_y.clamp(0.0, max_top)
        };
        let bottom = top + height;
        let first = self.summary.lines_before(top);
        let last = self.summary.lines_starting_before(bottom).max(first);
        let lines = first..last.min(self.lines.len());
        let blocks = if lines.is_empty() {
            let at = self.blocks.len();
            at..at
        } else {
            let first_block = self.lines[lines.start].block;
            let last_block = self.lines[lines.end - 1].block + 1;
            first_block..last_block
        };
        Viewport {
            top,
            height,
            lines,
            blocks,
        }
    }

    /// Block containing `source`, with the offset clamped into that block.
    ///
    /// Gaps between blocks (blank lines are not part of any block) clamp to
    /// the end of the previous block; offsets before the first block clamp to
    /// its start and offsets after the last block to its end. `None` when the
    /// document has no blocks.
    pub fn block_at_source(&self, source: usize) -> Option<usize> {
        self.block_for_source(source).map(|(block, _)| block)
    }

    /// Block containing `source`, with the offset clamped into that block.
    ///
    /// Gaps between blocks (blank lines are not part of any block) clamp to
    /// the end of the previous block; offsets before the first block clamp to
    /// its start and offsets after the last block to its end.
    pub(crate) fn block_for_source(&self, source: usize) -> Option<(usize, usize)> {
        if self.blocks.is_empty() {
            return None;
        }
        let index = self
            .blocks
            .partition_point(|block| block.source.start <= source)
            .saturating_sub(1)
            .min(self.blocks.len() - 1);
        let block = &self.blocks[index];
        Some((index, source.clamp(block.source.start, block.source.end)))
    }
}

/// Accumulates line boxes for one block.
struct LineBuilder<'a, M: TextMetrics> {
    cache: &'a AtomCache,
    map: &'a DisplayMap,
    source: &'a str,
    metrics: &'a M,
    width: f32,
    inset: f32,
    block: usize,
    /// Base style of the block, under every inline style.
    base: ShapeStyle,
    ascent: f32,
    out: &'a mut Vec<LineBox>,
    scratch: &'a mut WrapScratch,
}

impl<M: TextMetrics> LineBuilder<'_, M> {
    /// Wrap one display line and push its visual lines.
    fn push_display_line(&mut self, display_line: &DisplayLine) {
        wrap_display_line_into(
            self.map,
            self.source,
            display_line,
            self.metrics,
            self.width,
            self.base,
            self.cache,
            self.scratch,
        );
        for wrapped in &self.scratch.wrapped {
            self.out.push(LineBox {
                block: self.block,
                line: 0,
                source: wrapped.source.clone(),
                display: wrapped.display.clone(),
                content_source: wrapped.content_source.clone(),
                content_display: wrapped.content_display.clone(),
                x: self.inset + wrapped.flow.offset(self.width, wrapped.width),
                y: 0.0,
                width: wrapped.width,
                height: wrapped.height,
                baseline: self.ascent,
            });
        }
    }
}

/// One visual line of a display line, in the display map's own coordinate
/// system (source ranges absolute to the document, display ranges as built).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WrappedLine {
    pub(crate) flow: crate::bidi::Flow,
    pub(crate) source: Range<usize>,
    pub(crate) display: Range<usize>,
    pub(crate) content_source: Range<usize>,
    pub(crate) content_display: Range<usize>,
    pub(crate) width: f32,
    /// Vertical extent: the metrics line height, grown by the tallest widget
    /// on this visual line.
    pub(crate) height: f32,
}

/// Reusable buffers for wrapping display lines.
///
/// One instance lives for a whole layout or sync pass: every display line
/// reuses the same cluster, break-opportunity, atom, wrap-range and
/// wrapped-line vectors, so wrapping a document performs no per-line
/// allocation after the buffers reach their high-water mark.
#[derive(Default)]
pub(crate) struct WrapScratch {
    clusters: Vec<Cluster>,
    breaks: Vec<usize>,
    atoms: Vec<Atom>,
    ranges: Vec<Range<usize>>,
    pub(crate) wrapped: Vec<WrappedLine>,
    /// Reusable decoration output buffer of one block, filled by the engine's
    /// block map builder and dropped once the display map consumes it.
    pub(crate) pieces: Vec<DecorationPiece>,
}

/// Wrap one display line of `map` into `scratch.wrapped` at `width`.
///
/// This is the single wrapping implementation shared by [`Layout`] and the
/// incremental engine: the returned ranges are relative to whatever display
/// base the map was built at, so a map at base 0 yields block-relative
/// display ranges. The caller reads the visual lines from `scratch.wrapped`
/// until the next call.
#[allow(clippy::too_many_arguments)]
pub(crate) fn wrap_display_line_into<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    display_line: &DisplayLine,
    metrics: &M,
    width: f32,
    base: ShapeStyle,
    cache: &AtomCache,
    scratch: &mut WrapScratch,
) {
    let WrapScratch {
        clusters,
        breaks,
        atoms,
        ranges,
        wrapped,
        pieces: _,
    } = scratch;
    display_line_atoms_into(
        map,
        source,
        display_line,
        metrics,
        base,
        atoms,
        clusters,
        breaks,
        Some((cache, width)),
    );
    wrap_atoms_into(atoms, width, metrics, ranges);
    wrapped.clear();
    let last_range = ranges.len() - 1;
    wrapped.reserve(ranges.len());
    for (range_index, range) in ranges.iter().enumerate() {
        let mut line_width = 0.0;
        for atom in &atoms[range.clone()] {
            line_width += atom_advance(atom, line_width, metrics);
        }
        let height = range_height(atoms, range.clone(), metrics);
        let (source_range, display_range) = if range.is_empty() {
            let start = display_line.content_source.start;
            let display_start = display_line.content_display.start;
            (start..start, display_start..display_start)
        } else {
            (
                atoms[range.start].source.start..atoms[range.end - 1].source.end,
                atoms[range.start].display.start..atoms[range.end - 1].display.end,
            )
        };
        let content_source = source_range.clone();
        let content_display = display_range.clone();
        // Only the last visual line owns the line break.
        let (source_range, display_range) = if range_index == last_range {
            (
                source_range.start..display_line.source.end,
                display_range.start..display_line.display.end,
            )
        } else {
            (source_range, display_range)
        };
        wrapped.push(WrappedLine {
            flow: atoms
                .first()
                .map_or(crate::bidi::Flow::Plain, |a| a.bidi.flow),
            source: source_range,
            display: display_range,
            content_source,
            content_display,
            width: line_width,
            height,
        });
    }
}

/// One unbreakable piece of display content: a shaped cluster (one or more
/// chars, one or more UTF-16 units), a widget (one unit) or a hidden run (zero
/// units).
#[derive(Debug, Clone)]
pub(crate) struct Atom {
    pub(crate) bidi: crate::bidi::Embedding,
    pub(crate) source: Range<usize>,
    pub(crate) display: Range<usize>,
    /// Advance of the whole atom: the shaped cluster advance (the last cluster
    /// of a run also carries the run's kerning residual), 0 for a tab (its
    /// advance depends on the pen position) and for hidden runs.
    pub(crate) advance: f32,
    /// Vertical extent of a widget atom (0 for text, tabs and hidden runs):
    /// the line holding it is at least this tall.
    pub(crate) widget_height: f32,
    pub(crate) kind: AtomKind,
    /// Whether a line may break after this atom: a break opportunity of the
    /// run's metrics, not necessarily whitespace.
    pub(crate) break_after: bool,
}

/// What an [`Atom`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtomKind {
    Text,
    Tab,
    /// Hard break within a single table cell. No marker glyph is drawn.
    CellBreak,
    Widget,
    Hidden,
    /// A normalized math formula: one atom with a shaped advance.
    Math,
}

/// Per-display-line atom cache and per-visual-line stop cache for hit testing.
///
/// Atoms and stops are pure in `(display map, source, metrics, line ranges)`
/// and a cache owner's metrics never change while its entries are valid - a
/// [`Layout`] is immutable, and a `BlockSlot` clears the cache whenever it is
/// re-wrapped - so entries are keyed by display line index (atoms) and by a
/// caller-unique visual line key (stops).
#[derive(Debug, Default)]
pub(crate) struct AtomCache {
    pub(crate) directional: std::cell::Cell<bool>,
    lines: std::cell::RefCell<std::collections::HashMap<usize, std::rc::Rc<Vec<Atom>>>>,
    stops: std::cell::RefCell<std::collections::HashMap<usize, crate::LineStops>>,
    pub(crate) formulas: crate::math::Formulas,
    /// Widest aligned row, in the same coordinates as the caret stops.
    grid: std::cell::OnceCell<std::rc::Rc<crate::table::Grid>>,
}

impl AtomCache {
    /// Build all cell positions before publishing any table geometry.
    pub(crate) fn table_lines<M: TextMetrics>(
        &self,
        map: &DisplayMap,
        metrics: &M,
        width: f32,
        index: &BlockIndex,
        position: usize,
    ) -> Option<Vec<LineBox>> {
        let table =
            crate::table::aligned_rows(map, metrics, width, index, position, &self.formulas)?;
        let depth = index.blocks()[position].container_path().len();
        let mut cache = self.lines.borrow_mut();
        let mut rows = table.rows.into_iter();
        let mut lines = Vec::with_capacity(map.lines().len());
        for (i, row) in map.lines().iter().enumerate() {
            let (width, height, baseline) = if let Some(cells) = table.grid.cells(i) {
                if cells.iter().any(|c| c.stops.is_bidirectional()) {
                    self.directional.set(true);
                }
                let height = cells.iter().map(|c| c.line.bottom()).fold(0.0, f32::max);
                (table.grid.width, height, cells[0].line.baseline)
            } else {
                let atoms = rows.next().unwrap_or_default();
                let w = atoms.iter().map(|a| a.advance).sum();
                cache.insert(i, std::rc::Rc::new(atoms));
                let (h, baseline) = if i == 1 {
                    crate::table::divider_geometry(metrics)
                } else {
                    metrics.line_geometry(metrics.line_height(), ShapeStyle::REGULAR, i == 0, depth)
                };
                (w, h, baseline)
            };
            lines.push(LineBox {
                block: 0,
                line: i,
                source: row.source.clone(),
                display: row.display.clone(),
                content_source: row.content_source.clone(),
                content_display: row.content_display.clone(),
                x: 0.,
                y: 0.,
                width,
                height,
                baseline,
            });
        }
        if table
            .grid
            .horizontal
            .as_ref()
            .is_some_and(|h| h.last && (h.paged || table.grid.width > width))
        {
            lines.last_mut()?.height += crate::table::overflow::bar_height(metrics);
        }
        self.grid.get_or_init(|| std::rc::Rc::new(table.grid));
        Some(lines)
    }

    pub(crate) fn grid(&self) -> Option<&crate::table::Grid> {
        self.grid.get().map(AsRef::as_ref)
    }

    pub(crate) fn grid_mut(&mut self) -> Option<&mut crate::table::Grid> {
        self.grid.get_mut().and_then(std::rc::Rc::get_mut)
    }

    pub(crate) fn table_width(&self) -> Option<f32> {
        self.grid.get().map(|g| g.width)
    }

    pub(crate) fn dividers(&self) -> Option<std::rc::Rc<[f32]>> {
        self.grid.get().map(|g| g.dividers.clone())
    }

    /// Atoms of display line `index`, computed once.
    pub(crate) fn atoms<M: TextMetrics>(
        &self,
        map: &DisplayMap,
        source: &str,
        index: usize,
        metrics: &M,
        base: ShapeStyle,
    ) -> std::rc::Rc<Vec<Atom>> {
        if let Some(atoms) = self.lines.borrow().get(&index) {
            return std::rc::Rc::clone(atoms);
        }
        let atoms = std::rc::Rc::new(display_line_atoms(
            map,
            source,
            &map.lines()[index],
            metrics,
            base,
        ));
        self.lines
            .borrow_mut()
            .insert(index, std::rc::Rc::clone(&atoms));
        atoms
    }

    /// Caret stops of one visual line, computed once per `key`.
    ///
    /// `key` must be unique per visual line within the owner: a flat line index
    /// for [`Layout`], the local line index for a block slot. The stops are
    /// stored in the coordinate system the caller passes (`source_base` /
    /// `display_base`); a slot that moves must not reuse them, so only
    /// block-relative walks (bases 0) go through a slot's cache.
    pub(crate) fn stops<M: TextMetrics>(
        &self,
        key: usize,
        atoms: &[Atom],
        line: &LineBox,
        metrics: &M,
        source_base: usize,
        display_base: usize,
    ) -> crate::LineStops {
        if let Some(stops) = self.stops.borrow().get(&key) {
            return stops.clone();
        }
        let stops = crate::LineStops::from_atoms(atoms, line, metrics, source_base, display_base);
        self.stops.borrow_mut().insert(key, stops.clone());
        stops
    }

    /// Drop every entry; the owner's lines are being re-wrapped or rebuilt.
    pub(crate) fn clear(&mut self) {
        self.directional.set(false);
        self.lines.borrow_mut().clear();
        self.stops.borrow_mut().clear();
        self.grid.take();
        self.formulas.clear();
    }

    /// Diagnostic heap usage of the cached atoms and stops.
    ///
    /// Counts each cached `Rc` payload's capacity at every holder: a payload
    /// shared with a live consumer is attributed to this cache as well, so
    /// the number is an upper bound on the cache's own retained bytes.
    pub(crate) fn heap_bytes(&self) -> usize {
        let lines = self.lines.borrow();
        let mut bytes = lines.capacity()
            * (std::mem::size_of::<usize>() + std::mem::size_of::<std::rc::Rc<Vec<Atom>>>());
        if let Some(grid) = self.grid.get() {
            bytes += grid.heap_bytes();
        }
        bytes += self.formulas.heap_bytes();
        for atoms in lines.values() {
            bytes += atoms.capacity() * std::mem::size_of::<Atom>();
        }
        let stops = self.stops.borrow();
        bytes += stops.capacity()
            * (std::mem::size_of::<usize>() + std::mem::size_of::<crate::LineStops>());
        for stop in stops.values() {
            bytes += stop.heap_bytes();
        }
        bytes
    }
}

/// Advance of `atom` at pen position `x` (tabs depend on the position).
pub(crate) fn atom_advance<M: TextMetrics>(atom: &Atom, x: f32, metrics: &M) -> f32 {
    match atom.kind {
        AtomKind::Tab => metrics.tab_advance(x),
        _ => atom.advance,
    }
}

/// Sanitized size of `widget`: finite and non-negative on both axes.
///
/// A malformed hook value must not poison wrapping or the height summary: a
/// non-finite advance becomes 0, a non-finite height one line.
fn widget_size<M: TextMetrics>(metrics: &M, widget: &WidgetKind) -> WidgetSize {
    let size = metrics.widget_size(widget);
    let width = if size.width.is_finite() {
        size.width.max(0.0)
    } else {
        0.0
    };
    let height = if size.height.is_finite() {
        size.height.max(0.0)
    } else {
        metrics.line_height()
    };
    WidgetSize::new(width, height)
}

/// Height of one visual line: the metrics line height grown by the tallest
/// widget atom in `range`.
fn range_height<M: TextMetrics>(atoms: &[Atom], range: Range<usize>, metrics: &M) -> f32 {
    atoms[range]
        .iter()
        .fold(metrics.line_height(), |height, atom| {
            height.max(atom.widget_height)
        })
}

/// Advance of `text` drawn as one run whose left edge is at pen position
/// `start_x`.
///
/// Applies exactly the rules wrapping applies: one atom per shaped cluster,
/// tabs measured at the pen position, and the run's kerning residual on the
/// last cluster. An overlay that is not part of the document (the IME
/// composition) is measured with it so its width agrees with the line it is
/// painted on under any shaped metrics. The run is measured in the regular
/// style: an overlay carries no Markdown style.
pub fn text_advance<M: TextMetrics>(metrics: &M, text: &str, start_x: f32) -> f32 {
    let mut atoms = Vec::new();
    let mut clusters = Vec::new();
    push_text_atoms(
        &mut atoms,
        text,
        0,
        0,
        metrics,
        ShapeStyle::REGULAR,
        &mut clusters,
    );
    let mut pen = start_x;
    for atom in &atoms {
        pen += atom_advance(atom, pen, metrics);
    }
    pen - start_x
}

/// Split a display line's content into atoms.
///
/// Text entries contribute one atom per shaped cluster (a two-unit char stays
/// one atom, a base and its marks one atom), widgets one atom of their own
/// advance, hidden runs one zero-width atom each. Atoms tile the line's
/// content in source and display order.
///
/// Clusters, their advances and the run total come from
/// [`TextMetrics::shape_styled`] with the entry's style: `base` (the block
/// kind's style) unioned with [`ShapeStyle::from_set`] of the entry's inline
/// [`StyleSet`]. A text atom's end is a line-break opportunity when the
/// metrics reports one for its run (see
/// [`TextMetrics::break_opportunities`]). With the default hooks every char is
/// its own cluster, only whitespace may break, and the result is exactly the
/// pre-shaping atom stream.
pub(crate) fn display_line_atoms<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    display_line: &DisplayLine,
    metrics: &M,
    base: ShapeStyle,
) -> Vec<Atom> {
    let mut atoms = Vec::new();
    let mut clusters = Vec::new();
    let mut breaks = Vec::new();
    display_line_atoms_into(
        map,
        source,
        display_line,
        metrics,
        base,
        &mut atoms,
        &mut clusters,
        &mut breaks,
        None,
    );
    atoms
}

#[allow(clippy::too_many_arguments)]
fn display_line_atoms_into<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    display_line: &DisplayLine,
    metrics: &M,
    base: ShapeStyle,
    atoms: &mut Vec<Atom>,
    clusters: &mut Vec<Cluster>,
    breaks: &mut Vec<usize>,
    fit: Option<(&AtomCache, f32)>,
) {
    let mut flowed = false;
    let mut directional = false;
    atoms.clear();
    let content_source = &display_line.content_source;
    if content_source.is_empty() {
        return;
    }
    let block_start = map.block().start;
    let Some(first) = map.entry_at_source(content_source.start) else {
        return;
    };
    for entry in &map.entries()[first..] {
        if entry.source.start >= content_source.end {
            break;
        }
        let start = entry.source.start.max(content_source.start);
        let end = entry.source.end.min(content_source.end);
        if start >= end {
            continue;
        }
        match &entry.kind {
            DisplayKind::Text { styles } => {
                let prefix = &source[entry.source.start - block_start..start - block_start];
                let display = entry.display.start + utf16_len(prefix);
                let text = &source[start - block_start..end - block_start];
                let style = base.union(ShapeStyle::from_set(*styles));
                let atom_start = atoms.len();
                push_text_atoms(atoms, text, start, display, metrics, style, clusters);
                if metrics.document_layout() && !text.is_ascii() {
                    directional = directional || crate::bidi::needs_resolution(text);
                    merge_graphemes(text, start, atoms, atom_start);
                }
                let atom_end = atoms.len();
                // Apply this run's break opportunities now: its atoms are
                // contiguous and later entries only append past `atom_end`.
                // An opportunity at a cluster boundary marks the atom ending
                // there; one inside a cluster snaps to the cluster's end (a
                // line never breaks inside a cluster).
                metrics.break_opportunities_into(text, breaks);
                for &offset in breaks.iter() {
                    if offset == 0 || offset > text.len() {
                        continue;
                    }
                    let position = atoms[atom_start..atom_end]
                        .partition_point(|atom| atom.source.end - start < offset);
                    if let Some(atom) = atoms[atom_start..atom_end].get_mut(position) {
                        atom.break_after = true;
                    }
                }
            }
            DisplayKind::Widget { widget, .. } => {
                let size = widget_size(metrics, widget);
                atoms.push(Atom {
                    source: start..end,
                    display: entry.display.clone(),
                    advance: size.width,
                    widget_height: size.height,
                    kind: AtomKind::Widget,
                    bidi: crate::bidi::Embedding::default(),
                    break_after: false,
                });
            }
            DisplayKind::Math { styles, text } => {
                let style = base.union(ShapeStyle::from_set(*styles));
                let document = metrics.document_layout();
                // Large formulas are measured in bounded runs during fit.
                let advance =
                    if document && (text.len() > crate::math::BATCH || text.contains('\n')) {
                        metrics.line_height()
                    } else {
                        let shaped = metrics.shape_styled_into(text, style, clusters);
                        if crate::metrics::shaped_is_valid(text, clusters, shaped) {
                            shaped
                        } else {
                            text.chars()
                                .fold(0.0f32, |x, ch| x + metrics.advance_styled(ch, style))
                        }
                    };
                let mut atom = Atom {
                    source: start..end,
                    display: entry.display.clone(),
                    advance,
                    widget_height: 0.0,
                    kind: AtomKind::Math,
                    bidi: crate::bidi::Embedding::default(),
                    break_after: false,
                };
                if let Some((cache, width)) = fit.filter(|_| document) {
                    flowed |= cache.formulas.fit(&mut atom, text, style, width, metrics);
                }
                atoms.push(atom);
            }
            DisplayKind::Hidden(_) => {
                atoms.push(Atom {
                    source: start..end,
                    display: entry.display.clone(),
                    advance: 0.0,
                    widget_height: 0.0,
                    kind: AtomKind::Hidden,
                    bidi: crate::bidi::Embedding::default(),
                    break_after: false,
                });
            }
            DisplayKind::MarkdownBreak { cell: true } => atoms.push(Atom {
                source: start..end,
                display: entry.display.clone(),
                advance: 0.,
                widget_height: 0.,
                kind: AtomKind::CellBreak,
                bidi: crate::bidi::Embedding::default(),
                break_after: true,
            }),
            DisplayKind::LineBreak | DisplayKind::MarkdownBreak { cell: false } => {}
        }
    }
    // Retain the exact atom sizes for caret and selection walks. Measuring
    // this line again without the available width would lose the wraps.
    if directional {
        crate::bidi::resolve(atoms, source, block_start);
        if let Some((cache, _)) = fit {
            cache.directional.set(true);
        }
    }
    if let Some((cache, _)) = fit.filter(|_| flowed) {
        if let Some(index) = map.line_of_source(display_line.source.start) {
            cache
                .lines
                .borrow_mut()
                .insert(index, std::rc::Rc::new(atoms.clone()));
        }
    }
}

/// Intersect the font's cluster boundaries with Unicode grapheme
/// boundaries. Some font runs split one emoji or combining sequence into
/// several glyphs. Wrapping and pointer hit testing must keep them together.
pub(crate) fn merge_graphemes(text: &str, start: usize, atoms: &mut Vec<Atom>, first: usize) {
    let mut bounds = kern_core::buffer::grapheme_starts(text).peekable();
    let mut out = first;
    for i in first..atoms.len() {
        let offset = atoms[i].source.start - start;
        while bounds.peek().is_some_and(|&b| b < offset) {
            bounds.next();
        }
        if out == first || bounds.peek() == Some(&offset) {
            if out != i {
                atoms.swap(out, i);
            }
            out += 1;
        } else {
            atoms[out - 1].source.end = atoms[i].source.end;
            atoms[out - 1].display.end = atoms[i].display.end;
            atoms[out - 1].advance += atoms[i].advance;
        }
    }
    atoms.truncate(out);
}

/// Push one atom per shaped cluster of `text` in `style`.
///
/// [`TextMetrics::shape_styled`] measures the whole run once: cluster advances
/// become atom advances, and a total that differs from their sum (cross-cluster
/// kerning or ligatures) is added to the last cluster's atom, so the end of the
/// run is exactly as wide as the shaper says while caret x inside it is the
/// cluster prefix. Tabs stay single atoms measured at the pen position: a
/// shaped cluster spanning one is split back into per-char clusters, and a run
/// containing a tab does not apply the shaped total (its geometry is
/// position-dependent and comes from [`TextMetrics::tab_advance`]).
pub(crate) fn push_text_atoms<M: TextMetrics>(
    atoms: &mut Vec<Atom>,
    text: &str,
    source_start: usize,
    display_start: usize,
    metrics: &M,
    style: ShapeStyle,
    clusters: &mut Vec<Cluster>,
) {
    let mut total = metrics.shape_styled_into(text, style, clusters);
    if !crate::metrics::shaped_is_valid(text, clusters, total) {
        debug_assert!(false, "malformed shape for {text:?}: total {total:?}");
        clusters.clear();
        total = 0.0;
        for (offset, ch) in text.char_indices() {
            let advance = metrics.advance_styled(ch, style);
            total += advance;
            clusters.push(Cluster {
                range: offset..offset + ch.len_utf8(),
                advance,
            });
        }
    }
    let has_tab = text.contains('\t');
    if has_tab {
        let mut split = Vec::new();
        for cluster in clusters.drain(..) {
            let piece = &text[cluster.range.clone()];
            if piece.contains('\t') {
                for (offset, ch) in piece.char_indices() {
                    split.push(Cluster {
                        range: cluster.range.start + offset
                            ..cluster.range.start + offset + ch.len_utf8(),
                        advance: metrics.advance_styled(ch, style),
                    });
                }
            } else {
                split.push(cluster);
            }
        }
        *clusters = split;
    }
    let sum = clusters
        .iter()
        .fold(0.0f32, |x, cluster| x + cluster.advance);
    let residual = if has_tab { 0.0 } else { total - sum };
    let last = clusters.len().saturating_sub(1);
    let mut display = display_start;
    for (position, cluster) in clusters.iter().enumerate() {
        let piece = &text[cluster.range.clone()];
        let units = if piece.is_ascii() {
            piece.len()
        } else {
            piece.chars().map(char::len_utf16).sum()
        };
        let tab = piece == "\t";
        let advance = if tab {
            0.0
        } else if position == last {
            cluster.advance + residual
        } else {
            cluster.advance
        };
        atoms.push(Atom {
            source: source_start + cluster.range.start..source_start + cluster.range.end,
            display: display..display + units,
            advance,
            widget_height: 0.0,
            kind: if tab { AtomKind::Tab } else { AtomKind::Text },
            bidi: crate::bidi::Embedding::default(),
            break_after: false,
        });
        display += units;
    }
}

/// Greedy wrap of one display line's atoms, returning atom ranges per visual
/// line.
///
/// A line breaks at the last atom with a break opportunity that fits. A word
/// with no break opportunity is hard-broken before the atom that overflows,
/// and a single atom wider than the width overflows alone (an atom - a
/// cluster or a widget - is never split). An atom with a break opportunity
/// never triggers the overflow check, so a trailing breakable run may hang
/// past the width.
fn wrap_atoms_into<M: TextMetrics>(
    atoms: &[Atom],
    width: f32,
    metrics: &M,
    ranges: &mut Vec<Range<usize>>,
) {
    ranges.clear();
    let mut start = 0usize;
    let mut x = 0.0f32;
    let mut last_break: Option<usize> = None;
    let mut i = 0usize;
    while i < atoms.len() {
        let atom = &atoms[i];
        let advance = atom_advance(atom, x, metrics);
        let overflows = advance > 0.0 && x + advance > width && i > start;
        if overflows && !atom.break_after {
            let split = match last_break {
                Some(at) if at > start && at <= i => at,
                _ => i,
            };
            ranges.push(start..split);
            start = split;
            x = 0.0;
            last_break = None;
            // Re-measure the atoms that moved to the new line: a tab's
            // advance depends on the pen position it starts at.
            for (offset, moved) in atoms[start..i].iter().enumerate() {
                x += atom_advance(moved, x, metrics);
                if moved.break_after {
                    last_break = Some(start + offset + 1);
                }
            }
            continue;
        }
        x += advance;
        if atom.break_after {
            last_break = Some(i + 1);
        }
        i += 1;
    }
    ranges.push(start..atoms.len());
}

/// UTF-16 length of `text`.
fn utf16_len(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.chars().map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::MockMetrics;
    use kern_core::{BlockIndex, Reveal};

    /// One `WrapScratch` reused across every display line of several
    /// documents must yield exactly the wrapped lines of a fresh scratch per
    /// line: the reusable cluster/break/atom/range buffers carry no state
    /// between calls.
    #[test]
    fn reused_wrap_scratch_matches_a_fresh_scratch_per_line() {
        let documents = [
            "plain text that wraps across several lines with spaces and a\ttab\n",
            "styled **bold** and *em* and `code` and π中🙂 with long words abcdefghijklmnopqrstuvwxyz\n",
            "tabs\tbetween\twords and trailing spaces   \n",
        ];
        let metrics = MockMetrics::proportional();
        let mut shared = WrapScratch::default();
        let mut compared = 0usize;
        for document in documents {
            let index = BlockIndex::new(document);
            for block_index in 0..index.blocks().len() {
                let map = DisplayMap::build(&index, block_index, Reveal::NONE);
                let source = index
                    .text_buffer()
                    .slice(index.blocks()[block_index].range.clone());
                for width in [20.0, 60.0, 200.0] {
                    for display_line in map.lines() {
                        wrap_display_line_into(
                            &map,
                            &source,
                            display_line,
                            &metrics,
                            width,
                            ShapeStyle::default(),
                            &AtomCache::default(),
                            &mut shared,
                        );
                        let shared_lines = shared.wrapped.clone();
                        let mut fresh = WrapScratch::default();
                        wrap_display_line_into(
                            &map,
                            &source,
                            display_line,
                            &metrics,
                            width,
                            ShapeStyle::default(),
                            &AtomCache::default(),
                            &mut fresh,
                        );
                        assert_eq!(shared_lines, fresh.wrapped, "width {width}");
                        compared += 1;
                    }
                }
            }
        }
        assert!(compared >= 9, "too few lines compared ({compared})");
    }
}
