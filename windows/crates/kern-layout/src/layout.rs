//! Line layout: wrapping display lines into [`LineBox`]es.

use std::ops::Range;

use kern_core::{Affinity, BlockIndex, DisplayKind, DisplayLine, DisplayMap, InlineCache, Reveal};

use crate::metrics::{MockMetrics, TextMetrics};
use crate::summary::HeightSummary;

/// Caret thickness of [`crate::Rect`] results, in pixels.
pub(crate) const CARET_WIDTH: f32 = 1.0;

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
    /// Left edge (0 until block indentation is modelled).
    pub x: f32,
    /// Top edge, assigned from the height summary.
    pub y: f32,
    /// Advance width of the drawable content.
    pub width: f32,
    /// Line height (uniform in M0).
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
    pub(crate) source: String,
    pub(crate) map: DisplayMap,
}

/// A headless layout of a whole document at one width.
///
/// Build it with [`Layout::build`] (deterministic mock metrics) or
/// [`Layout::build_with_metrics`]. The layout owns the display maps it
/// measured, so hit testing needs no index and no reparse.
pub struct Layout<M: TextMetrics = MockMetrics> {
    pub(crate) width: f32,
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
        let width = if width.is_nan() { 0.0 } else { width };
        let line_height = metrics.line_height();
        let ascent = metrics.ascent();
        let block_count = index.blocks().len();
        let mut cache = InlineCache::default();
        let mut blocks = Vec::with_capacity(block_count);
        let mut lines: Vec<LineBox> = Vec::new();
        let mut data = Vec::with_capacity(block_count);
        let mut display_base = 0usize;

        for block_index in 0..block_count {
            let map =
                DisplayMap::build_cached(&mut cache, index, block_index, reveal, display_base);
            let source = index
                .text_buffer()
                .slice(index.blocks()[block_index].range.clone());
            debug_assert_eq!(source.len(), map.block().len());
            let block_range = map.block();
            let block_display = map.display();
            let first_line = lines.len();

            if map.lines().is_empty() {
                // Empty block: still one line box, so every block occupies
                // vertical space and the summary has an entry per block.
                lines.push(LineBox {
                    block: block_index,
                    line: 0,
                    source: block_range.clone(),
                    display: block_display.clone(),
                    content_source: block_range.clone(),
                    content_display: block_display.clone(),
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: line_height,
                    baseline: ascent,
                });
            } else {
                let mut builder = LineBuilder {
                    map: &map,
                    source: &source,
                    metrics: &metrics,
                    width,
                    block: block_index,
                    line_height,
                    ascent,
                    out: &mut lines,
                };
                for display_line in map.lines() {
                    builder.push_display_line(display_line);
                }
                for (line_number, line) in lines[first_line..].iter_mut().enumerate() {
                    line.line = line_number;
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
            data.push(BlockData { source, map });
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
            metrics,
            blocks,
            lines,
            summary,
            display: 0..display_base,
            data,
        }
    }

    /// The wrap width in pixels.
    pub fn width(&self) -> f32 {
        self.width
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

    /// The source text of one block.
    pub fn block_source(&self, block: usize) -> Option<&str> {
        self.data.get(block).map(|data| data.source.as_str())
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
    map: &'a DisplayMap,
    source: &'a str,
    metrics: &'a M,
    width: f32,
    block: usize,
    line_height: f32,
    ascent: f32,
    out: &'a mut Vec<LineBox>,
}

impl<M: TextMetrics> LineBuilder<'_, M> {
    /// Wrap one display line and push its visual lines.
    fn push_display_line(&mut self, display_line: &DisplayLine) {
        for wrapped in wrap_display_line(
            self.map,
            self.source,
            display_line,
            self.metrics,
            self.width,
        ) {
            self.out.push(LineBox {
                block: self.block,
                line: 0,
                source: wrapped.source,
                display: wrapped.display,
                content_source: wrapped.content_source,
                content_display: wrapped.content_display,
                x: 0.0,
                y: 0.0,
                width: wrapped.width,
                height: self.line_height,
                baseline: self.ascent,
            });
        }
    }
}

/// One visual line of a display line, in the display map's own coordinate
/// system (source ranges absolute to the document, display ranges as built).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WrappedLine {
    pub(crate) source: Range<usize>,
    pub(crate) display: Range<usize>,
    pub(crate) content_source: Range<usize>,
    pub(crate) content_display: Range<usize>,
    pub(crate) width: f32,
}

/// Wrap one display line of `map` into visual lines at `width`.
///
/// This is the single wrapping implementation shared by [`Layout`] and the
/// incremental engine: the returned ranges are relative to whatever display
/// base the map was built at, so a map at base 0 yields block-relative
/// display ranges.
pub(crate) fn wrap_display_line<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    display_line: &DisplayLine,
    metrics: &M,
    width: f32,
) -> Vec<WrappedLine> {
    let atoms = display_line_atoms(map, source, display_line, metrics);
    let ranges = wrap_atoms(&atoms, width, metrics);
    let last_range = ranges.len() - 1;
    let mut out = Vec::with_capacity(ranges.len());
    for (range_index, range) in ranges.iter().enumerate() {
        let mut line_width = 0.0;
        for atom in &atoms[range.clone()] {
            line_width += atom_advance(atom, line_width, metrics);
        }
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
        out.push(WrappedLine {
            source: source_range,
            display: display_range,
            content_source,
            content_display,
            width: line_width,
        });
    }
    out
}

/// One unbreakable piece of display content: a char (one or two UTF-16
/// units), a widget (one unit) or a hidden run (zero units).
#[derive(Debug, Clone)]
pub(crate) struct Atom {
    pub(crate) source: Range<usize>,
    pub(crate) display: Range<usize>,
    /// Advance of the last UTF-16 unit of the atom (0 for hidden runs).
    pub(crate) advance: f32,
    pub(crate) kind: AtomKind,
    /// Whether a line may break after this atom (it is whitespace).
    pub(crate) break_after: bool,
}

/// What an [`Atom`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AtomKind {
    Text,
    Tab,
    Widget,
    Hidden,
}

/// Advance of `atom` at pen position `x` (tabs depend on the position).
pub(crate) fn atom_advance<M: TextMetrics>(atom: &Atom, x: f32, metrics: &M) -> f32 {
    match atom.kind {
        AtomKind::Tab => metrics.tab_advance(x),
        _ => atom.advance,
    }
}

/// Split a display line's content into atoms.
///
/// Text entries contribute one atom per char (a two-unit char stays one
/// atom), widgets one atom of their own advance, hidden runs one zero-width
/// atom each. Atoms tile the line's content in source and display order.
pub(crate) fn display_line_atoms<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    display_line: &DisplayLine,
    metrics: &M,
) -> Vec<Atom> {
    let content_source = &display_line.content_source;
    let mut atoms = Vec::new();
    if content_source.is_empty() {
        return atoms;
    }
    let block_start = map.block().start;
    let Some(first) = map.entry_at_source(content_source.start) else {
        return atoms;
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
            DisplayKind::Text { .. } => {
                let prefix = &source[entry.source.start - block_start..start - block_start];
                let mut display = entry.display.start + utf16_len(prefix);
                let mut position = start;
                for ch in source[start - block_start..end - block_start].chars() {
                    let next = position + ch.len_utf8();
                    let units = ch.len_utf16();
                    let tab = ch == '\t';
                    atoms.push(Atom {
                        source: position..next,
                        display: display..display + units,
                        advance: if tab { 0.0 } else { metrics.advance(ch) },
                        kind: if tab { AtomKind::Tab } else { AtomKind::Text },
                        break_after: ch.is_whitespace(),
                    });
                    position = next;
                    display += units;
                }
            }
            DisplayKind::Widget { widget, .. } => {
                atoms.push(Atom {
                    source: start..end,
                    display: entry.display.clone(),
                    advance: metrics.widget_advance(widget),
                    kind: AtomKind::Widget,
                    break_after: false,
                });
            }
            DisplayKind::Hidden => {
                atoms.push(Atom {
                    source: start..end,
                    display: entry.display.clone(),
                    advance: 0.0,
                    kind: AtomKind::Hidden,
                    break_after: false,
                });
            }
            DisplayKind::LineBreak => {}
        }
    }
    atoms
}

/// Greedy wrap of one display line's atoms, returning atom ranges per visual
/// line.
///
/// A line breaks at the last whitespace atom that fits. A word with no break
/// opportunity is hard-broken before the atom that overflows, and a single
/// atom wider than the width overflows alone (an atom - a char or a widget -
/// is never split). Whitespace never triggers the overflow check, so a
/// trailing whitespace run may hang past the width.
fn wrap_atoms<M: TextMetrics>(atoms: &[Atom], width: f32, metrics: &M) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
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
    ranges
}

/// UTF-16 length of `text`.
fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}
