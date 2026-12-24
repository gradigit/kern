//! Decoration model: turn an [`InlineParse`] into the flat, exactly-tiling
//! piece list a renderer draws.
//!
//! For one block, [`decorate`] walks the inline node tree and partitions the
//! block's byte range into [`DecorationPiece`]s:
//!
//! - [`PieceKind::Text`] - source that renders as text (content with the
//!   styles of every enclosing construct, or Markdown markers when revealed);
//! - [`PieceKind::Hidden`] - Markdown markers that the WYSIWYG view hides;
//! - [`PieceKind::Widget`] - an image atom that renders as a widget.
//!
//! The pieces are ordered, non-empty, and exactly tile the block range: no
//! gap, no overlap. Everything outside an inline construct (plain text,
//! container markers like `> `, the trailing line break, block-level syntax)
//! is a plain [`PieceKind::Text`] with [`StyleSet::EMPTY`].
//!
//! # Text is raw source (v1)
//!
//! A [`PieceKind::Text`] piece is a range of the **original Markdown source**,
//! not the rendered string: entities stay encoded (`&amp;`), code spans keep
//! their raw interior (no CommonMark one-space stripping), and soft/hard
//! breaks are their source bytes. The renderer applies Markdown text
//! normalization when it draws a piece. This is deliberate for v1 - the
//! decoration is a source partition a WYSIWYG editor can map back to the
//! document, and the normalized payload is a renderer concern.
//!
//! # Caret reveal
//!
//! A construct's markers are hidden unless the caret is inside its range,
//! with the closed interval rule `start <= caret <= end` (so the delimiters
//! stay editable at both edges). Revealing is per node: a caret inside a
//! nested construct also reveals every ancestor, because ancestor ranges
//! contain the child's. A revealed marker is [`PieceKind::Text`] with
//! [`StyleSet::MARKER`] (dimmed), not the construct's own style.
//!
//! # Piece merging
//!
//! Adjacent text pieces merge when their styles are equal, except revealed
//! markers ([`StyleSet::MARKER`]), which are never merged. Content merging is
//! caret-independent, and keeping each marker its own piece means the piece
//! ranges are stable while the caret moves: a marker byte is `Hidden` iff its
//! node does not contain the caret, and only the piece *kind* flips. The one
//! exception is an image: outside the caret it is a single [`PieceKind::Widget`],
//! inside it is re-partitioned into revealed source. Hidden pieces merge only
//! with the same `marker_of`.
//!
//! A fenced `mermaid` block that parses as a flowchart is a block-level
//! widget instead: the whole block is one [`PieceKind::Widget`] covering every
//! byte (container prefixes included), and the caret on any of its lines
//! reveals the ordinary code block again (see [`decorate_block`]).
//!
//! The byte-level guarantee is therefore: every marker byte is hidden exactly
//! when no enclosing node contains the caret; content is always text.
//!
//! # Styles
//!
//! [`StyleSet`] is a small bitset. Text inside a construct carries the union
//! of its own kind's style and every ancestor's, so `***x***` gives `x` both
//! [`StyleSet::EMPHASIS`] and [`StyleSet::STRONG`] - the ancestry the flat
//! span view loses.
//!
//! # Math
//!
//! `$...$` and `$$...$$` are Kern extensions (pulldown-cmark's math rules).
//! Their expression content is text with [`StyleSet::MATH`] (plus
//! [`StyleSet::MATH_BLOCK`] for display math), and the `$` delimiters are
//! markers. Unlike every other construct, math reveals by **line**: the raw
//! source is shown while the caret is on any line of the formula (the
//! block-level entry points know the caret's line; the inline primitive falls
//! back to the node-scoped rule). Revealed math is plain source text - the
//! `MATH` style is what tells the display map to normalize, so it is dropped
//! while editing.
//!
//! # Block-level decoration (v2)
//!
//! [`decorate`] is the inline primitive; [`decorate_block`] is the full
//! per-block entry point. It runs the inline decoration and overlays the
//! block's own Markdown syntax - container prefixes (`>` and list markers),
//! heading hashes, setext underlines, task boxes, table pipes and delimiter
//! rows, code fences, thematic breaks and reference definitions - as
//! [`PieceKind::HiddenBlock`] pieces with a [`BlockMarkerRole`].
//!
//! The overlay only splits and relabels the inline partition, so the combined
//! output still tiles the block exactly. Block markers take priority over
//! inline pieces: the `> ` on a continuation line is a quote marker even when
//! an inline construct's range spans it, and a table pipe inside a code span
//! stays code.
//!
//! Block-marker reveal is **line-scoped**: a marker is revealed when the caret
//! is on its line (see [`Reveal`]), so a caret in a 100-line quote reveals one
//! line's `>` markers, not all of them. Reference definitions are never
//! revealed - they are metadata, not editable prose.
//!
//! # Deferred
//!
//! The piece list is not cached: decoration is a linear walk over an already
//! cached parse and changes with the caret. [`decorate_block_cached`] reuses
//! [`InlineCache`] for the inline parse, so repeated decoration of unchanged
//! blocks avoids re-parsing; the walk itself is cheap until measured
//! otherwise.

use std::ops::{BitOr, Range};

use crate::block_index::{
    atx_heading, count_spaces, fence_close, fence_open, is_blank, is_table_delimiter,
    is_task_marker, parse_list_marker, setext_level, skip_spaces, BlockIndex, BlockKind, Container,
    ContainerKind,
};
use crate::buffer::TextBuffer;
use crate::cache::InlineCache;
use crate::inline::{parse_inline_tree_with, InlineKind, InlineNode, InlineParse, LinkTarget};

/// Bit set of inline styles that apply to one text piece.
///
/// One bit per style-producing construct; [`StyleSet::MARKER`] marks revealed
/// Markdown syntax. Compose with [`StyleSet::union`] or `|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StyleSet(u16);

impl StyleSet {
    /// No style.
    pub const EMPTY: StyleSet = StyleSet(0);
    /// `*em*`.
    pub const EMPHASIS: StyleSet = StyleSet(1 << 0);
    /// `**strong**`.
    pub const STRONG: StyleSet = StyleSet(1 << 1);
    /// `~~strike~~`.
    pub const STRIKETHROUGH: StyleSet = StyleSet(1 << 2);
    /// Code span.
    pub const CODE: StyleSet = StyleSet(1 << 3);
    /// Link label.
    pub const LINK: StyleSet = StyleSet(1 << 4);
    /// Autolink URL.
    pub const AUTOLINK: StyleSet = StyleSet(1 << 5);
    /// Revealed Markdown marker (delimiter, destination, escape backslash).
    pub const MARKER: StyleSet = StyleSet(1 << 6);
    /// Math content: drawn as normalized Unicode text, not raw source.
    pub const MATH: StyleSet = StyleSet(1 << 7);
    /// Display (`$$...$$`) math, on top of [`MATH`](Self::MATH).
    pub const MATH_BLOCK: StyleSet = StyleSet(1 << 8);

    /// The style a construct of `kind` contributes to its content.
    pub fn of_kind(kind: InlineKind) -> StyleSet {
        match kind {
            InlineKind::Emphasis => Self::EMPHASIS,
            InlineKind::Strong => Self::STRONG,
            InlineKind::Strikethrough => Self::STRIKETHROUGH,
            InlineKind::Code => Self::CODE,
            InlineKind::Link => Self::LINK,
            InlineKind::Autolink => Self::AUTOLINK,
            InlineKind::Math => Self::MATH,
            InlineKind::MathBlock => Self::MATH.union(Self::MATH_BLOCK),
            // Images render as widgets, escapes as literal text; neither
            // styles its content.
            InlineKind::Image | InlineKind::Escape => Self::EMPTY,
        }
    }

    /// Both sets' styles.
    pub fn union(self, other: StyleSet) -> StyleSet {
        StyleSet(self.0 | other.0)
    }

    /// Whether every style in `other` is in this set.
    pub fn contains(self, other: StyleSet) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether no style is set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Raw bits, for renderers that map styles to their own enum.
    pub fn bits(self) -> u16 {
        self.0
    }
}

impl BitOr for StyleSet {
    type Output = StyleSet;

    fn bitor(self, other: StyleSet) -> StyleSet {
        self.union(other)
    }
}

/// What a widget stands in for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WidgetKind {
    /// `![alt](src "title")` (inline or reference): the image is drawn as a
    /// widget; `alt` is the flattened alt text and the destination is the
    /// resolved one.
    Image {
        destination: String,
        title: Option<String>,
        alt: String,
    },
    /// A fenced `mermaid` code block rendered as a flowchart: the parsed
    /// diagram the layout turns into geometry. The block's source stays the
    /// canonical text: it is shown again while the caret is on one of its
    /// lines and is never rewritten.
    Mermaid {
        /// The parsed flowchart.
        diagram: crate::mermaid::Diagram,
    },
}

/// What one decoration piece is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceKind {
    /// Source that renders as text, with every applicable style.
    Text { styles: StyleSet },
    /// Markdown syntax hidden by the WYSIWYG view; `marker_of` is the node
    /// whose marker this is.
    Hidden { marker_of: usize },
    /// Block-level Markdown syntax hidden by the WYSIWYG view; `role` says
    /// which block marker it is. Unlike [`PieceKind::Hidden`] this is not
    /// owned by an inline node: the block scanner's line structure owns it.
    HiddenBlock { role: BlockMarkerRole },
    /// An atom rendered as a widget instead of its source; `node` indexes
    /// [`InlineParse::nodes`].
    Widget { node: usize, widget: WidgetKind },
}

/// Role of one block-level Markdown marker.
///
/// A [`PieceKind::HiddenBlock`] piece carries the role so a renderer can draw
/// the right chrome (a quote bar, a checkbox, a rule) and diagnostics can say
/// what was hidden. Revealed block markers become [`StyleSet::MARKER`] text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockMarkerRole {
    /// The `#` run (opening, or an optional closing run) of an ATX heading.
    HeadingHash,
    /// The `===` / `---` underline of a setext heading.
    SetextUnderline,
    /// `>` and the space after it, on one block-quote line.
    QuoteMarker,
    /// A list bullet or ordered number and the spaces after it.
    ListMarker,
    /// `[ ]` / `[x]` of a task list item, with its checked state.
    TaskBox { checked: bool },
    /// The table's delimiter row (`|---|:-:|`).
    TableDelimiter,
    /// A code fence: the opening line with its info string, or the closing
    /// run.
    CodeFence,
    /// A link reference definition. Never revealed.
    Definition,
    /// A thematic break line (`---`, `***`, `___`).
    ThematicBreak,
}

/// What the caret reveals in [`decorate_block`].
///
/// Block markers are revealed only on the caret's line, so a caret anywhere
/// in a multi-line quote reveals that line's `>` markers, not the whole
/// quote. A caret at a line break belongs to the line it ends; a caret at the
/// first byte of the next line belongs to that line. Reference-definition
/// bytes are never revealed; a continuation line's quote prefix is container
/// syntax, not definition syntax, so it still reveals on its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reveal {
    /// Absolute byte offset of the caret; `None` reveals nothing.
    pub caret: Option<usize>,
}

impl Reveal {
    /// Nothing revealed.
    pub const NONE: Reveal = Reveal { caret: None };

    /// Reveal the block markers on the caret's line.
    pub fn caret(offset: usize) -> Self {
        Self {
            caret: Some(offset),
        }
    }
}

/// One contiguous piece of a block's decoration.
///
/// `range` is an absolute document byte range; consecutive pieces tile the
/// block range exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecorationPiece {
    pub range: Range<usize>,
    pub kind: PieceKind,
}

/// Decorate `block_range` of the block `parse` was built from.
///
/// `block_range` is the block's absolute byte range (the same coordinate
/// system as [`InlineParse`] ranges). `caret` is an absolute byte offset; with
/// `None` every marker is hidden. The result exactly tiles `block_range`
/// (empty when the range is empty), in order.
pub fn decorate(
    parse: &InlineParse,
    block_range: Range<usize>,
    caret: Option<usize>,
) -> Vec<DecorationPiece> {
    decorate_with_line_reveal(parse, block_range, caret, None)
}

/// Line context for the line-scoped reveal of math (see [`Reveal`]).
struct LineReveal<'a> {
    /// The caret's document line.
    caret_line: usize,
    /// Document line of an absolute byte offset.
    line_of: &'a dyn Fn(usize) -> usize,
}

/// [`decorate`] with an optional caret line: math is revealed when the caret
/// is on one of its lines, every other construct keeps the node-scoped rule.
fn decorate_with_line_reveal(
    parse: &InlineParse,
    block_range: Range<usize>,
    caret: Option<usize>,
    line_reveal: Option<LineReveal<'_>>,
) -> Vec<DecorationPiece> {
    // Typical inline blocks expand to a handful of pieces per node; starting
    // near that size avoids the 4/8/16 growth reallocations.
    let capacity = 2 + parse.nodes.len().saturating_mul(4);
    let mut decorator = Decorator {
        parse,
        pieces: Vec::with_capacity(capacity),
        line_reveal,
    };
    decorator.emit_roots(block_range, caret);
    decorator.pieces
}

/// Decorate block `block_index` of `index`: inline constructs plus the
/// block-level Markdown markers.
///
/// This is the full per-block entry point. It runs [`decorate`] over the
/// block's inline parse and overlays the block syntax - container prefixes,
/// heading hashes, setext underlines, task boxes, table pipes and delimiter
/// rows, code fences, thematic breaks and reference definitions - as
/// [`PieceKind::HiddenBlock`] pieces (see [`BlockMarkerRole`]).
///
/// The result exactly tiles the block's byte range, in order. Block markers
/// are hidden unless [`Reveal`] puts the caret on their line;
/// reference-definition bytes are hidden even then. Returns an empty vector
/// when the index has no such block.
pub fn decorate_block(
    index: &BlockIndex,
    block_index: usize,
    reveal: Reveal,
) -> Vec<DecorationPiece> {
    let Some(block_range) = index.block_byte_range(block_index) else {
        return Vec::new();
    };
    if block_range.is_empty() {
        return Vec::new();
    }
    let definitions = index.definitions();
    let parse = parse_inline_tree_with(index, block_index, definitions);
    decorate_block_with_parse(
        index,
        block_index,
        &parse,
        block_range,
        reveal,
        definitions.spans(),
    )
}

/// [`decorate_block`] reusing an [`InlineCache`] for the block's inline parse.
///
/// The cached parse is keyed by block identity, content, start offset,
/// definitions fingerprint and parser version (see [`InlineCache`]), so
/// decorating unchanged blocks repeatedly - a renderer walking the viewport,
/// or the same block at several carets - parses each block at most once. The
/// output is identical to [`decorate_block`] by construction: both run the
/// same decoration over the same [`InlineParse`].
///
/// Block-level claims are not cached (they are caret-independent but cheap
/// relative to parsing); only the inline parse is reused.
pub fn decorate_block_cached(
    cache: &mut InlineCache,
    index: &BlockIndex,
    block_index: usize,
    reveal: Reveal,
) -> Vec<DecorationPiece> {
    let Some(block_range) = index.block_byte_range(block_index) else {
        return Vec::new();
    };
    if block_range.is_empty() {
        return Vec::new();
    }
    let definitions = index.definitions();
    decorate_block_with_definitions(
        cache,
        index,
        block_index,
        reveal,
        definitions,
        definitions.spans(),
    )
}

/// [`decorate_block_cached`] with an explicit definitions map and span list.
///
/// The inline parse resolves references against `definitions` (see
/// [`InlineCache::parse_tree_with`]) and the block-level reference-definition
/// claims hide `definition_spans`. Both must describe the same document as
/// `index`: `definition_spans` is the position-sorted source spans of
/// `definitions` in the index's current byte coordinates - normally
/// `definitions.spans()`, or that list after a
/// [`DefinitionMap::rebase`](crate::DefinitionMap::rebase) kept it in sync with
/// an edit. A debug build asserts the two agree, so a caller that rebases the
/// map but forgets the list (or keeps a stale `Vec`) fails loudly instead of
/// hiding the wrong ranges.
///
/// This is the entry point for a caller that retains a
/// [`DefinitionMap`](crate::DefinitionMap) across edits: passing the index's
/// own map is output-identical to [`decorate_block_cached`], while passing a
/// rebased map avoids forcing [`BlockIndex::definitions`] to rebuild after
/// every edit.
pub fn decorate_block_with_definitions(
    cache: &mut InlineCache,
    index: &BlockIndex,
    block_index: usize,
    reveal: Reveal,
    definitions: &crate::DefinitionMap,
    definition_spans: &[Range<usize>],
) -> Vec<DecorationPiece> {
    let Some(block_range) = index.block_byte_range(block_index) else {
        return Vec::new();
    };
    if block_range.is_empty() {
        return Vec::new();
    }
    debug_assert_eq!(
        definition_spans,
        definitions.spans(),
        "definition_spans must be the definition map's own span list"
    );
    let parse = cache.parse_tree_with(index, block_index, definitions);
    decorate_block_with_parse(
        index,
        block_index,
        &parse,
        block_range,
        reveal,
        definition_spans,
    )
}

/// [`decorate_block_with_definitions`] over an already extracted block source.
///
/// `block_range` is the block's absolute byte range and `source` its text
/// (`source.len() == block_range.len()`); the caller has both at hand (a
/// layout pass slices the block once) so this avoids re-slicing the rope and
/// the `char_to_byte` lookup that the index-based entry points pay per block.
#[allow(clippy::too_many_arguments)]
pub fn decorate_block_with_source(
    cache: &mut InlineCache,
    index: &BlockIndex,
    block_index: usize,
    block_range: Range<usize>,
    source: &str,
    reveal: Reveal,
    definitions: &crate::DefinitionMap,
    definition_spans: &[Range<usize>],
) -> Vec<DecorationPiece> {
    if block_range.is_empty() {
        return Vec::new();
    }
    debug_assert_eq!(
        definition_spans,
        definitions.spans(),
        "definition_spans must be the definition map's own span list"
    );
    // A valid Mermaid fence is one atomic block widget regardless of its
    // inline parse (there is none inside a code block), so check it before
    // paying for the cache lookup and parse.
    let buffer = index.text_buffer();
    let caret_line = reveal
        .caret
        .map(|caret| buffer.char_to_line(buffer.byte_to_char(caret)));
    if let Some(widget) = mermaid_block_widget(index, block_index, &block_range, source, caret_line)
    {
        return vec![widget];
    }
    let parse =
        cache.parse_tree_with_source(index, block_index, definitions, source, block_range.start);
    decorate_block_with_parse_source_checked(
        index,
        block_index,
        &parse,
        block_range,
        source,
        reveal,
        definition_spans,
        caret_line,
    )
}

/// Shared body of the block decoration entry points: overlay block syntax on
/// the inline decoration of `parse`.
///
/// `definition_spans` is the reference-definition span list of the map `parse`
/// was built with, in current document coordinates.
fn decorate_block_with_parse(
    index: &BlockIndex,
    block_index: usize,
    parse: &InlineParse,
    block_range: Range<usize>,
    reveal: Reveal,
    definition_spans: &[Range<usize>],
) -> Vec<DecorationPiece> {
    let source = index
        .blocks()
        .get(block_index)
        .map(|block| index.text_buffer().slice(block.range.clone()))
        .unwrap_or_default();
    decorate_block_with_parse_source(
        index,
        block_index,
        parse,
        block_range,
        &source,
        reveal,
        definition_spans,
    )
}

/// [`decorate_block_with_parse`] over an already extracted block source.
fn decorate_block_with_parse_source(
    index: &BlockIndex,
    block_index: usize,
    parse: &InlineParse,
    block_range: Range<usize>,
    source: &str,
    reveal: Reveal,
    definition_spans: &[Range<usize>],
) -> Vec<DecorationPiece> {
    let buffer = index.text_buffer();
    let caret_line = reveal
        .caret
        .map(|caret| buffer.char_to_line(buffer.byte_to_char(caret)));
    // A valid Mermaid fence is one atomic block widget: the whole block
    // becomes a single display unit the layout sizes from the diagram. The
    // caret's line reveals the source instead (the code block as before), so
    // the diagram collapses again when the caret leaves.
    if let Some(widget) = mermaid_block_widget(index, block_index, &block_range, source, caret_line)
    {
        return vec![widget];
    }
    decorate_block_with_parse_source_checked(
        index,
        block_index,
        parse,
        block_range,
        source,
        reveal,
        definition_spans,
        caret_line,
    )
}

/// Decoration body once the Mermaid widget check has been done by the caller.
#[allow(clippy::too_many_arguments)]
fn decorate_block_with_parse_source_checked(
    index: &BlockIndex,
    block_index: usize,
    parse: &InlineParse,
    block_range: Range<usize>,
    source: &str,
    reveal: Reveal,
    definition_spans: &[Range<usize>],
    caret_line: Option<usize>,
) -> Vec<DecorationPiece> {
    let buffer = index.text_buffer();
    // Math reveals by line, not by node: the raw `$...$` / `$$...$$` source
    // is shown while the caret is anywhere on one of its lines, so a formula
    // is editable as soon as the caret reaches it.
    let line_of = |offset: usize| buffer.char_to_line(buffer.byte_to_char(offset));
    let line_reveal = caret_line.map(|caret_line| LineReveal {
        caret_line,
        line_of: &line_of,
    });
    let inline = decorate_with_line_reveal(parse, block_range.clone(), reveal.caret, line_reveal);
    let claims = block_claims(
        index,
        block_index,
        &block_range,
        source,
        definition_spans,
        caret_line,
    );
    let claims = subtract_widgets(claims, &inline);
    let mut pieces = Vec::with_capacity(inline.len() + claims.len());
    overlay(&mut pieces, inline, &claims, caret_line);
    pieces
}

/// What a claim marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaimRole {
    /// A block marker that hides, and reveals on its line.
    Marker(BlockMarkerRole),
    /// A `|` between table cells: styled as marker text, never hidden.
    TablePipe,
}

/// One block-syntax range to hide (or reveal), in absolute document bytes.
#[derive(Debug, Clone)]
struct Claim {
    range: Range<usize>,
    role: ClaimRole,
    /// Document line whose caret reveals this claim; `None` never reveals.
    line: Option<usize>,
}

impl Claim {
    fn marker(range: Range<usize>, role: BlockMarkerRole, line: Option<usize>) -> Claim {
        Claim {
            range,
            role: ClaimRole::Marker(role),
            line,
        }
    }

    fn table_pipe(range: Range<usize>, line: usize) -> Claim {
        Claim {
            range,
            role: ClaimRole::TablePipe,
            line: Some(line),
        }
    }

    /// Lower runs first when claims overlap: a container prefix beats a
    /// definition span (the prefix is not definition syntax and stays
    /// editable), which beats a leaf marker, which beats a cosmetic pipe.
    fn priority(&self) -> u8 {
        match self.role {
            ClaimRole::Marker(
                BlockMarkerRole::QuoteMarker
                | BlockMarkerRole::ListMarker
                | BlockMarkerRole::TaskBox { .. },
            ) => 0,
            ClaimRole::Marker(BlockMarkerRole::Definition) => 1,
            ClaimRole::TablePipe => 3,
            ClaimRole::Marker(_) => 2,
        }
    }
}

/// One line of a block, in absolute document bytes.
struct LineInfo<'a> {
    /// Absolute byte offset of the line start.
    start: usize,
    /// Absolute byte offset just past the line's `\n` (or the block end for
    /// the last line).
    end: usize,
    /// Line content without `\n` or a CRLF `\r`.
    content: &'a str,
    /// Document line number.
    number: usize,
}

/// Every block-syntax claim of one block, disjoint and document-ordered.
///
/// `definition_spans` is the reference-definition span list of the map the
/// block's inline parse used, in current document coordinates.
fn block_claims(
    index: &BlockIndex,
    block_index: usize,
    block_range: &Range<usize>,
    source: &str,
    definition_spans: &[Range<usize>],
    caret_line: Option<usize>,
) -> Vec<Claim> {
    let buffer = index.text_buffer();
    let block = &index.blocks()[block_index];
    let containers = block.container_path();
    let mut claims: Vec<Claim> = Vec::new();

    // Reference definitions are document-scoped syntax: hide only the spans
    // pulldown actually recognizes, wherever the definition lives (its own
    // block, a paragraph, a container). The spans are position-sorted, so a
    // binary search skips everything before the block and the loop stops at
    // its end - no rope work for non-intersecting spans.
    let spans = definition_spans;
    let mut span_index = spans
        .partition_point(|span| span.start < block_range.start)
        .saturating_sub(1);
    while let Some(span) = spans.get(span_index) {
        if span.start >= block_range.end {
            break;
        }
        if span.end > block_range.start {
            let span = definition_line_range(buffer, span);
            let range = intersect(&span, block_range);
            if range.start < range.end {
                claims.push(Claim::marker(range, BlockMarkerRole::Definition, None));
            }
        }
        span_index += 1;
    }
    // A block the scanner calls a definition but pulldown does not is ordinary
    // prose: it stays visible (see the `[TODO]` regression test).

    // A paragraph-like leaf has no marker of its own: only container
    // prefixes and definition spans claim bytes. Stream lines without
    // building the line table.
    if matches!(
        block.leaf,
        BlockKind::Paragraph
            | BlockKind::IndentedCode
            | BlockKind::HtmlBlock
            | BlockKind::ReferenceDefinition
    ) {
        let mut local = 0usize;
        while local < source.len() {
            let rest = &source[local..];
            let line_len = rest.find('\n').map_or(rest.len(), |pos| pos + 1);
            let raw = &rest[..line_len];
            let content = raw.strip_suffix('\n').unwrap_or(raw);
            let content = content.strip_suffix('\r').unwrap_or(content);
            let start = block_range.start + local;
            let number = if caret_line.is_some() {
                buffer.char_to_line(buffer.byte_to_char(start))
            } else {
                0
            };
            let _ = container_prefix_claims(content, start, containers, number, &mut claims);
            local += line_len;
        }
        return make_disjoint(claims);
    }

    // Split the block into lines; block ranges always end at a line boundary.
    let mut lines: Vec<LineInfo<'_>> = Vec::new();
    let mut local = 0usize;
    while local < source.len() {
        let rest = &source[local..];
        let line_len = rest.find('\n').map_or(rest.len(), |pos| pos + 1);
        let raw = &rest[..line_len];
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let start = block_range.start + local;
        lines.push(LineInfo {
            start,
            end: start + line_len,
            content,
            // Line numbers only feed the caret-line reveal test; without a
            // caret line no claim is ever revealed, so skip the rope lookup.
            number: if caret_line.is_some() {
                buffer.char_to_line(buffer.byte_to_char(start))
            } else {
                0
            },
        });
        local += line_len;
    }

    // Container prefixes on every line.
    let mut content_starts: Vec<usize> = Vec::with_capacity(lines.len());
    for line in &lines {
        content_starts.push(container_prefix_claims(
            line.content,
            line.start,
            containers,
            line.number,
            &mut claims,
        ));
    }

    // Leaf markers, from the block scanner's line structure. The scanner
    // strips up to three columns of indentation after the container prefix
    // before matching a leaf (four make indented code), so the same strip is
    // applied here (see `leaf_body`).
    match block.leaf {
        BlockKind::AtxHeading(_) => {
            if let Some(line) = lines.first() {
                if let Some((body, body_start)) = leaf_body(line, content_starts[0]) {
                    atx_heading_claims(body, body_start, line.number, &mut claims);
                }
            }
        }
        BlockKind::SetextHeading(_) => {
            if let Some((line, content_start)) = lines.last().zip(content_starts.last()) {
                if let Some((body, body_start)) = leaf_body(line, *content_start) {
                    if setext_level(body).is_some() {
                        claims.push(Claim::marker(
                            body_start..line.end,
                            BlockMarkerRole::SetextUnderline,
                            Some(line.number),
                        ));
                    }
                }
            }
        }
        BlockKind::FencedCode => fence_claims(&lines, &content_starts, &mut claims),
        BlockKind::Table => table_claims(&lines, &content_starts, &mut claims),
        BlockKind::ThematicBreak => {
            if let Some(line) = lines.first() {
                claims.push(Claim::marker(
                    line.start..line.end,
                    BlockMarkerRole::ThematicBreak,
                    Some(line.number),
                ));
            }
        }
        _ => {}
    }

    make_disjoint(claims)
}

/// The leaf content after the scanner's up-to-three-column indent strip, and
/// its absolute byte start.
///
/// Returns `None` when the scanner would not consider this a leaf start (four
/// or more columns) or when the indentation contains a tab. The block scanner
/// counts a tab as one column while CommonMark expands it to the next tab
/// stop, so the two models disagree about tab-indented lines (F-AR-004);
/// claiming no marker there is the safe side, because hiding nothing never
/// hides indented-code text.
fn leaf_body<'a>(line: &LineInfo<'a>, content_start: usize) -> Option<(&'a str, usize)> {
    let rest = line.content.get(content_start..)?;
    let indent = count_spaces(rest.as_bytes(), 0);
    if indent >= 4 || rest.as_bytes()[..indent].contains(&b'\t') {
        return None;
    }
    Some((&rest[indent..], line.start + content_start + indent))
}

/// Extend a definition span over the rest of its last line when only
/// whitespace follows: the line break belongs to the hidden definition too.
///
/// `pulldown-cmark`'s definition span stops at the last syntax byte, so a
/// definition-only line would leave an empty line behind.
fn definition_line_range(buffer: &TextBuffer, span: &Range<usize>) -> Range<usize> {
    let char_end = buffer.byte_to_char(span.end);
    let line = buffer.char_to_line(char_end);
    let Some(line_range) = buffer.line_range(line) else {
        return span.clone();
    };
    if char_end > line_range.end {
        return span.clone();
    }
    let rest = buffer.slice(char_end..line_range.end);
    if !rest.chars().all(|ch| matches!(ch, ' ' | '\t' | '\r')) {
        return span.clone();
    }
    let end = buffer
        .line_to_char(line + 1)
        .unwrap_or_else(|| buffer.len_chars());
    span.start..buffer.char_to_byte(end)
}

/// Claim the open-container prefix of one line; returns where content starts.
///
/// This mirrors the block scanner's container matching (up to three spaces
/// before `>`, one space after it, list markers versus continuation
/// indentation) so decoration and block classification cannot disagree about
/// which bytes are prefix.
///
/// The matching *policy* is duplicated on purpose: the scanner's loop is
/// intertwined with mutable state (lazy continuation, new-item updates,
/// convergence) and extracting it would change the incremental parser's core
/// for a decoration concern. The low-level matchers are shared, and the
/// differential tests in `tests/block_decoration.rs` assert the two agree on
/// which bytes each role owns; this function is the single place
/// decoration-side policy lives.
fn container_prefix_claims(
    content: &str,
    line_start: usize,
    containers: &[Container],
    line: usize,
    claims: &mut Vec<Claim>,
) -> usize {
    let bytes = content.as_bytes();
    let mut pos = 0usize;
    for container in containers {
        match container.kind {
            ContainerKind::BlockQuote => {
                let p = skip_spaces(bytes, pos, 3);
                if bytes.get(p) != Some(&b'>') {
                    break;
                }
                let mut end = p + 1;
                if matches!(bytes.get(end), Some(b' ' | b'\t')) {
                    end += 1;
                }
                claims.push(Claim::marker(
                    (line_start + p)..(line_start + end),
                    BlockMarkerRole::QuoteMarker,
                    Some(line),
                ));
                pos = end;
            }
            ContainerKind::List { .. } => {
                if is_blank(content.get(pos..).unwrap_or("")) {
                    continue;
                }
                let indent = count_spaces(bytes, pos);
                if pos + indent >= container.content_indent {
                    pos = container.content_indent.min(content.len());
                } else {
                    // Mirror the scanner: a marker more than three columns
                    // past the parent content start is not a list item.
                    // Tabs count as one column here (F-AR-004), the same
                    // approximation the scanner makes.
                    let marker = if indent <= 3 {
                        parse_list_marker(content, pos + indent)
                    } else {
                        None
                    };
                    let Some(marker) = marker else {
                        break;
                    };
                    let start = pos + indent;
                    let end = marker.content_start.min(content.len());
                    claims.push(Claim::marker(
                        (line_start + start)..(line_start + end),
                        BlockMarkerRole::ListMarker,
                        Some(line),
                    ));
                    if marker.task {
                        if let Some((task, checked)) = task_box_range(content, marker.content_start)
                        {
                            claims.push(Claim::marker(
                                (line_start + task.start)..(line_start + task.end),
                                BlockMarkerRole::TaskBox { checked },
                                Some(line),
                            ));
                        }
                    }
                    pos = marker.content_start.min(content.len());
                }
            }
        }
    }
    pos
}

/// Range and checked state of a task checkbox at `pos` (`[ ]`, `[x]` or
/// `[X]`, plus one following space).
fn task_box_range(content: &str, pos: usize) -> Option<(Range<usize>, bool)> {
    let rest = content.get(pos..)?;
    if !is_task_marker(rest) {
        return None;
    }
    let checked = !matches!(rest.as_bytes()[1], b' ');
    let mut end = pos + 3;
    if matches!(content.as_bytes().get(end), Some(b' ' | b'\t')) {
        end += 1;
    }
    Some((pos..end, checked))
}

/// Claim an ATX heading's opening hash run and optional closing run.
///
/// `body` starts after the container prefix and the scanner's indent strip
/// (see [`leaf_body`]); `body_start` is its absolute byte offset.
fn atx_heading_claims(body: &str, body_start: usize, line: usize, claims: &mut Vec<Claim>) {
    let Some(level) = atx_heading(body) else {
        return;
    };
    let mut open_end = level as usize;
    while matches!(body.as_bytes().get(open_end), Some(b' ' | b'\t')) {
        open_end += 1;
    }
    claims.push(Claim::marker(
        body_start..(body_start + open_end),
        BlockMarkerRole::HeadingHash,
        Some(line),
    ));

    // Optional closing run: `# title ###` (preceded by whitespace, after
    // real content).
    let trimmed_len = body.trim_end_matches([' ', '\t']).len();
    let hashes = body[..trimmed_len]
        .bytes()
        .rev()
        .take_while(|&byte| byte == b'#')
        .count();
    if hashes == 0 {
        return;
    }
    let close_start = trimmed_len - hashes;
    let before = &body[..close_start];
    if before.trim().is_empty() || !before.ends_with([' ', '\t']) {
        return;
    }
    let mut from = close_start;
    while from > 0 && matches!(body.as_bytes()[from - 1], b' ' | b'\t') {
        from -= 1;
    }
    claims.push(Claim::marker(
        (body_start + from)..(body_start + body.len()),
        BlockMarkerRole::HeadingHash,
        Some(line),
    ));
}

/// Claim a fenced code block's opening and closing fence lines.
fn fence_claims(lines: &[LineInfo<'_>], content_starts: &[usize], claims: &mut Vec<Claim>) {
    let (Some(first), Some(first_start)) = (lines.first(), content_starts.first()) else {
        return;
    };
    let Some((body, body_start)) = leaf_body(first, *first_start) else {
        return;
    };
    let Some((ch, len)) = fence_open(body) else {
        return;
    };
    claims.push(Claim::marker(
        body_start..first.end,
        BlockMarkerRole::CodeFence,
        Some(first.number),
    ));
    if lines.len() < 2 {
        return;
    }
    let last = lines.last().expect("checked len");
    let last_start = content_starts.last().expect("parallel");
    let body = &last.content[*last_start..];
    // The scanner allows up to three spaces (not tabs) before a closing run.
    let p = skip_spaces(body.as_bytes(), 0, 3);
    if fence_close(&body[p..], ch, len) {
        claims.push(Claim::marker(
            (last.start + last_start + p)..last.end,
            BlockMarkerRole::CodeFence,
            Some(last.number),
        ));
    }
}

/// A whole-block Mermaid widget, when `block_index` is a `mermaid` fence, its
/// body parses into a flowchart with at least one node, and the caret is not
/// on one of its lines.
///
/// The returned piece covers the block exactly (container prefixes included),
/// so the display map turns it into one atomic widget entry and the layout
/// reserves the diagram's size on a single tall line. When the caret is on a
/// line of the block - or the body is invalid or unsupported - `None` is
/// returned and the ordinary code-block decoration runs unchanged, which is
/// the fallback guarantee: a Mermaid block that does not render is exactly
/// the code block it was before.
fn mermaid_block_widget(
    index: &BlockIndex,
    block_index: usize,
    block_range: &Range<usize>,
    source: &str,
    caret_line: Option<usize>,
) -> Option<DecorationPiece> {
    let block = index.blocks().get(block_index)?;
    if block.leaf != BlockKind::FencedCode {
        return None;
    }
    if source.is_empty() {
        return None;
    }
    let containers = block.container_path();
    // Check the opening fence and info word first: the overwhelming majority
    // of code fences are not Mermaid, so skip the line table and line-number
    // lookups for them.
    let first_len = source.find('\n').map_or(source.len(), |pos| pos + 1);
    let first_raw = &source[..first_len];
    let first_content_raw = first_raw.strip_suffix('\n').unwrap_or(first_raw);
    let first_content = first_content_raw
        .strip_suffix('\r')
        .unwrap_or(first_content_raw);
    let mut discard_claims = Vec::new();
    let first_content_start = container_prefix_claims(
        first_content,
        block_range.start,
        containers,
        0,
        &mut discard_claims,
    );
    let first_line = LineInfo {
        start: block_range.start,
        end: block_range.start + first_len,
        content: first_content,
        number: 0,
    };
    let (body, body_start) = leaf_body(&first_line, first_content_start)?;
    let (fence, fence_len) = fence_open(body)?;
    // Indentation the fence itself carries: content lines strip up to it.
    let indent = body_start.saturating_sub(first_line.start + first_content_start);
    let info_raw = &body[fence_len..];
    let info = info_raw.trim_start();
    let info_word = info.split_whitespace().next().unwrap_or("");
    if !info_word.eq_ignore_ascii_case("mermaid") {
        return None;
    }
    // The rest of the opening line after the info word (usually empty).
    let first_line_content = &info[info_word.len()..];

    // Split the block into lines, like `block_claims` does. Line numbers only
    // feed the caret-line reveal test, so skip the rope lookups without one.
    let buffer = index.text_buffer();
    let mut lines: Vec<LineInfo<'_>> = Vec::new();
    let mut local = 0usize;
    while local < source.len() {
        let rest = &source[local..];
        let line_len = rest.find('\n').map_or(rest.len(), |pos| pos + 1);
        let raw = &rest[..line_len];
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let start = block_range.start + local;
        lines.push(LineInfo {
            start,
            end: start + line_len,
            content,
            number: if caret_line.is_some() {
                buffer.char_to_line(buffer.byte_to_char(start))
            } else {
                0
            },
        });
        local += line_len;
    }
    if let Some(caret) = caret_line {
        let first_number = lines.first()?.number;
        let last_number = lines.last()?.number;
        if caret >= first_number && caret <= last_number {
            return None;
        }
    }
    // Where each line's content starts after the container prefix.
    let mut content_starts: Vec<usize> = Vec::with_capacity(lines.len());
    let mut scratch_claims = Vec::new();
    for line in &lines {
        scratch_claims.clear();
        content_starts.push(container_prefix_claims(
            line.content,
            line.start,
            containers,
            line.number,
            &mut scratch_claims,
        ));
    }
    // The closing fence is not content.
    let mut content_end = lines.len();
    if lines.len() > 1 {
        let last = lines.last()?;
        let last_content = *content_starts.last()?;
        let tail = &last.content[last_content..];
        let p = skip_spaces(tail.as_bytes(), 0, 3);
        if fence_close(&tail[p..], fence, fence_len) {
            content_end -= 1;
        }
    }
    let mut text = String::new();
    for (i, line) in lines.iter().enumerate().take(content_end) {
        let content = if i == 0 {
            first_line_content
        } else {
            let rest = &line.content[content_starts[i]..];
            let strip = count_spaces(rest.as_bytes(), 0).min(indent);
            &rest[strip..]
        };
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(content.trim_end());
    }
    if text.len() > crate::mermaid::MAX_MERMAID_SOURCE {
        return None;
    }
    let diagram = crate::mermaid::parse(&text).ok()?;
    if diagram.nodes.is_empty() {
        return None;
    }
    Some(DecorationPiece {
        range: block_range.clone(),
        kind: PieceKind::Widget {
            // A block widget is not owned by an inline node; the field is
            // only meaningful for inline widgets (images).
            node: 0,
            widget: WidgetKind::Mermaid { diagram },
        },
    })
}

/// Claim a table's delimiter row and style its cell pipes.
fn table_claims(lines: &[LineInfo<'_>], content_starts: &[usize], claims: &mut Vec<Claim>) {
    for (line_number, (line, content_start)) in lines.iter().zip(content_starts).enumerate() {
        let body = &line.content[*content_start..];
        if line_number == 1 && is_table_delimiter(body) {
            claims.push(Claim::marker(
                (line.start + content_start)..line.end,
                BlockMarkerRole::TableDelimiter,
                Some(line.number),
            ));
            continue;
        }
        // Cell pipes: cosmetic markers, never content. Pipes inside a code
        // span are not cell separators (GFM splits cells around code spans),
        // so track backtick runs and skip them while code is open.
        let mut code: Option<usize> = None;
        let mut i = 0usize;
        while i < body.len() {
            let byte = body.as_bytes()[i];
            if byte == b'`' {
                let run = body[i..].bytes().take_while(|&b| b == b'`').count();
                match code {
                    None => code = Some(run),
                    Some(open) if open == run => code = None,
                    Some(_) => {}
                }
                i += run;
                continue;
            }
            if byte == b'|' && code.is_none() {
                let escaped = body[..i]
                    .bytes()
                    .rev()
                    .take_while(|&prev| prev == b'\\')
                    .count()
                    % 2
                    == 1;
                if !escaped {
                    let at = line.start + content_start + i;
                    claims.push(Claim::table_pipe(at..(at + 1), line.number));
                }
            }
            i += 1;
        }
    }
}

/// Resolve overlapping claims: the highest-priority claim owns each byte.
///
/// One sweep over the sorted start/end events with an active set; segments are
/// emitted whenever the winning claim changes. O(k log k) for k claims, not
/// the O(k²) of clipping every claim against every earlier one.
fn make_disjoint(claims: Vec<Claim>) -> Vec<Claim> {
    if claims.len() <= 1 {
        return claims;
    }
    // Most blocks produce claims that are already sorted and disjoint
    // (markers on different lines, a prefix before a leaf marker): keep them
    // without allocating the event sweep.
    if claims
        .windows(2)
        .all(|pair| pair[0].range.end <= pair[1].range.start)
    {
        return claims;
    }
    // (position, is_end, claim index). Ends sort before starts at the same
    // position: half-open ranges do not overlap at a shared boundary.
    let mut events: Vec<(usize, bool, usize)> = Vec::with_capacity(claims.len() * 2);
    for (idx, claim) in claims.iter().enumerate() {
        events.push((claim.range.start, false, idx));
        events.push((claim.range.end, true, idx));
    }
    events.sort_unstable_by_key(|&(pos, end, idx)| (pos, end, idx));

    // (priority, claim index); the first element is the winner.
    let mut active: std::collections::BTreeSet<(u8, usize)> = std::collections::BTreeSet::new();
    let mut out: Vec<Claim> = Vec::new();
    let mut last = events[0].0;
    let mut winner: Option<usize> = None;
    for (pos, is_end, idx) in events {
        if pos > last {
            if let Some(owner) = winner {
                out.push(Claim {
                    range: last..pos,
                    ..claims[owner].clone()
                });
            }
            last = pos;
        }
        if is_end {
            active.remove(&(claims[idx].priority(), idx));
        } else {
            active.insert((claims[idx].priority(), idx));
        }
        winner = active.iter().next().map(|&(_, idx)| idx);
    }
    out
}

/// Drop the parts of claims that fall inside an atom widget: a widget is
/// never split by a claim.
fn subtract_widgets(claims: Vec<Claim>, pieces: &[DecorationPiece]) -> Vec<Claim> {
    let widgets: Vec<Range<usize>> = pieces
        .iter()
        .filter(|piece| matches!(piece.kind, PieceKind::Widget { .. }))
        .map(|piece| piece.range.clone())
        .collect();
    if widgets.is_empty() {
        return claims;
    }
    let mut out = Vec::new();
    for claim in claims {
        for range in subtract(&claim.range, &widgets) {
            out.push(Claim {
                range,
                ..claim.clone()
            });
        }
    }
    out
}

/// Split `inline` at claim boundaries and emit the combined partition.
fn overlay(
    pieces: &mut Vec<DecorationPiece>,
    inline: Vec<DecorationPiece>,
    claims: &[Claim],
    caret_line: Option<usize>,
) {
    let mut claim_index = 0usize;
    for piece in inline {
        let mut cursor = piece.range.start;
        while cursor < piece.range.end {
            while claim_index < claims.len() && claims[claim_index].range.end <= cursor {
                claim_index += 1;
            }
            match claims.get(claim_index) {
                Some(claim) if claim.range.start < piece.range.end => {
                    let start = claim.range.start.max(cursor);
                    let end = claim.range.end.min(piece.range.end);
                    if cursor < start {
                        emit_original(pieces, &piece.kind, cursor..start);
                    }
                    emit_claim(pieces, claim, start..end, &piece.kind, caret_line);
                    cursor = end;
                    if claim.range.end <= piece.range.end {
                        claim_index += 1;
                    }
                }
                _ => {
                    emit_original(pieces, &piece.kind, cursor..piece.range.end);
                    cursor = piece.range.end;
                }
            }
        }
    }
}

/// Emit a subrange of an inline piece unchanged.
fn emit_original(pieces: &mut Vec<DecorationPiece>, kind: &PieceKind, range: Range<usize>) {
    match kind {
        PieceKind::Text { styles } => push_text(pieces, range, *styles),
        PieceKind::Hidden { marker_of } => push_hidden(pieces, range, *marker_of),
        PieceKind::Widget { node, widget } => push_widget(pieces, range, *node, widget.clone()),
        PieceKind::HiddenBlock { role } => push_hidden_block(pieces, range, *role),
    }
}

/// Emit a claimed subrange: hidden block marker, revealed marker text, or a
/// cosmetic dimming of plain text.
fn emit_claim(
    pieces: &mut Vec<DecorationPiece>,
    claim: &Claim,
    range: Range<usize>,
    underlying: &PieceKind,
    caret_line: Option<usize>,
) {
    let role = match claim.role {
        ClaimRole::TablePipe => {
            match underlying {
                PieceKind::Text { styles } if !styles.contains(StyleSet::CODE) => {
                    push_text(pieces, range, StyleSet::MARKER);
                }
                // Code content, hidden syntax and widgets keep their own kind:
                // a cosmetic pipe claim never hides or unstyles anything.
                _ => emit_original(pieces, underlying, range),
            }
            return;
        }
        ClaimRole::Marker(role) => role,
    };
    if role == BlockMarkerRole::Definition {
        push_hidden_block(pieces, range, role);
        return;
    }
    let revealed = claim.line.is_some() && claim.line == caret_line;
    if revealed {
        push_text(pieces, range, StyleSet::MARKER);
    } else {
        push_hidden_block(pieces, range, role);
    }
}

/// One segment of a node: its Markdown marker, its own text content, or a
/// nested child construct.
enum Segment {
    Marker(Range<usize>),
    Content(Range<usize>),
    Child(usize),
}

struct Decorator<'a, 'r> {
    parse: &'a InlineParse,
    pieces: Vec<DecorationPiece>,
    /// Caret line for the line-scoped math reveal; `None` falls back to the
    /// node-scoped rule.
    line_reveal: Option<LineReveal<'r>>,
}

impl Decorator<'_, '_> {
    /// Emit every root node, filling the gaps with plain text.
    fn emit_roots(&mut self, block_range: Range<usize>, caret: Option<usize>) {
        if block_range.start >= block_range.end {
            return;
        }
        let parse = self.parse;
        let mut cursor = block_range.start;
        for root in 0..parse.nodes.len() {
            if parse.nodes[root].parent.is_some() {
                continue;
            }
            let range = intersect(&parse.nodes[root].range, &block_range);
            let range = range.start.max(cursor)..range.end;
            if range.start >= range.end {
                continue;
            }
            if range.start > cursor {
                self.push_text(cursor..range.start, StyleSet::EMPTY);
            }
            self.emit_node(root, range.clone(), caret, StyleSet::EMPTY);
            cursor = range.end;
        }
        if cursor < block_range.end {
            self.push_text(cursor..block_range.end, StyleSet::EMPTY);
        }
    }

    /// Emit one node clipped to `clip`.
    fn emit_node(
        &mut self,
        idx: usize,
        clip: Range<usize>,
        caret: Option<usize>,
        inherited: StyleSet,
    ) {
        let parse = self.parse;
        let node = &parse.nodes[idx];
        let styles = inherited.union(StyleSet::of_kind(node.kind));
        let math = matches!(node.kind, InlineKind::Math | InlineKind::MathBlock);
        // Closed interval: the delimiters stay revealed at both edges.
        // Math uses the line-scoped rule instead (see [`LineReveal`]).
        let revealed = if math {
            self.math_revealed(idx, caret)
        } else {
            caret.is_some_and(|caret| node.range.start <= caret && caret <= node.range.end)
        };

        if node.kind == InlineKind::Image && !revealed {
            if let Some(widget) = image_widget(parse, idx) {
                self.push_widget(clip, idx, widget);
                return;
            }
        }

        visit_segments(node, &parse.nodes, &clip, |segment| match segment {
            Segment::Marker(range) => {
                if revealed {
                    self.push_text(range, StyleSet::MARKER);
                } else {
                    self.push_hidden(range, idx);
                }
            }
            Segment::Content(range) => {
                if math && revealed {
                    // Raw source while editing: no math style, so the
                    // display map does not normalize it.
                    self.push_text(range, inherited);
                } else {
                    self.push_text(range, styles);
                }
            }
            Segment::Child(child) => {
                let range = intersect(&parse.nodes[child].range, &clip);
                if range.start < range.end {
                    // Inside a revealed formula a child is plain source
                    // too, so it never inherits the math style.
                    let child_styles = if math && revealed { inherited } else { styles };
                    self.emit_node(child, range, caret, child_styles);
                }
            }
        });
    }

    /// Whether math node `idx` is revealed.
    ///
    /// With a caret line: any line of the node (the closed line interval)
    /// contains the caret's line. Without one (the inline primitive): the
    /// caret is inside the node range, the closed-interval rule every other
    /// construct uses.
    fn math_revealed(&self, idx: usize, caret: Option<usize>) -> bool {
        let node = &self.parse.nodes[idx];
        match &self.line_reveal {
            Some(reveal) => {
                let start = (reveal.line_of)(node.range.start);
                let last = node.range.end.saturating_sub(1).max(node.range.start);
                let end = (reveal.line_of)(last);
                reveal.caret_line >= start && reveal.caret_line <= end
            }
            None => caret.is_some_and(|caret| node.range.start <= caret && caret <= node.range.end),
        }
    }

    fn push_text(&mut self, range: Range<usize>, styles: StyleSet) {
        push_text(&mut self.pieces, range, styles);
    }

    fn push_hidden(&mut self, range: Range<usize>, marker_of: usize) {
        push_hidden(&mut self.pieces, range, marker_of);
    }

    fn push_widget(&mut self, range: Range<usize>, node: usize, widget: WidgetKind) {
        push_widget(&mut self.pieces, range, node, widget);
    }
}

/// Push a text piece, merging adjacent equal-style runs.
///
/// Revealed markers never merge: one piece per marker region keeps the piece
/// ranges identical whether the marker is hidden or revealed, so a caret move
/// only flips kinds (see the module docs).
fn push_text(pieces: &mut Vec<DecorationPiece>, range: Range<usize>, styles: StyleSet) {
    if range.start >= range.end {
        return;
    }
    if !styles.contains(StyleSet::MARKER) {
        if let Some(last) = pieces.last_mut() {
            if last.range.end == range.start {
                if let PieceKind::Text {
                    styles: last_styles,
                } = &mut last.kind
                {
                    if *last_styles == styles {
                        last.range.end = range.end;
                        return;
                    }
                }
            }
        }
    }
    pieces.push(DecorationPiece {
        range,
        kind: PieceKind::Text { styles },
    });
}

/// Push a hidden inline-marker piece, merging only with the same owner.
fn push_hidden(pieces: &mut Vec<DecorationPiece>, range: Range<usize>, marker_of: usize) {
    if range.start >= range.end {
        return;
    }
    if let Some(last) = pieces.last_mut() {
        if last.range.end == range.start {
            if let PieceKind::Hidden {
                marker_of: last_marker,
            } = &mut last.kind
            {
                if *last_marker == marker_of {
                    last.range.end = range.end;
                    return;
                }
            }
        }
    }
    pieces.push(DecorationPiece {
        range,
        kind: PieceKind::Hidden { marker_of },
    });
}

/// Push a hidden block-marker piece.
///
/// Definitions merge across adjacent chunks (they are never revealed, so the
/// merged range is stable). Every other role stays one piece per claim: a
/// caret move flips a piece between hidden and revealed marker text, and
/// merging would make the piece ranges move with the caret.
fn push_hidden_block(
    pieces: &mut Vec<DecorationPiece>,
    range: Range<usize>,
    role: BlockMarkerRole,
) {
    if range.start >= range.end {
        return;
    }
    if role == BlockMarkerRole::Definition {
        if let Some(last) = pieces.last_mut() {
            if last.range.end == range.start {
                if let PieceKind::HiddenBlock { role: last_role } = &last.kind {
                    if *last_role == role {
                        last.range.end = range.end;
                        return;
                    }
                }
            }
        }
    }
    pieces.push(DecorationPiece {
        range,
        kind: PieceKind::HiddenBlock { role },
    });
}

fn push_widget(
    pieces: &mut Vec<DecorationPiece>,
    range: Range<usize>,
    node: usize,
    widget: WidgetKind,
) {
    if range.start >= range.end {
        return;
    }
    pieces.push(DecorationPiece {
        range,
        kind: PieceKind::Widget { node, widget },
    });
}

/// Widget payload for image node `idx`, from its [`LinkInfo`].
fn image_widget(parse: &InlineParse, idx: usize) -> Option<WidgetKind> {
    let info = parse
        .links
        .iter()
        .find(|info| info.range == parse.nodes[idx].range)?;
    let (destination, title) = match &info.target {
        LinkTarget::Inline { destination, title }
        | LinkTarget::Reference {
            destination, title, ..
        } => (destination, title),
    };
    Some(WidgetKind::Image {
        destination: destination.clone(),
        title: title.clone(),
        alt: info.text.clone(),
    })
}

/// Visit `node`'s segments clipped to `clip`: ordered markers, content and
/// children.
///
/// Children take precedence over content: an escaped character is text of
/// both its escape node and the enclosing construct, and the escape is the
/// node that owns it.
///
/// The leaf case (no active children) streams markers and content without
/// allocating; only a node with nested constructs builds temporary child and
/// content lists.
fn visit_segments(
    node: &InlineNode,
    nodes: &[InlineNode],
    clip: &Range<usize>,
    mut visit: impl FnMut(Segment),
) {
    let start = node.range.start.max(clip.start);
    let end = node.range.end.min(clip.end);
    if start >= end {
        return;
    }
    let effective = start..end;

    let mut children: Vec<(Range<usize>, usize)> = Vec::new();
    for &child in &node.children {
        let child_node = &nodes[child];
        // An escape with no content of its own is pure syntax of the
        // enclosing marker (F-TR-001): let the parent own its bytes so it
        // hides and reveals with the marker around it, never half-hidden.
        if child_node.kind == InlineKind::Escape && child_node.content.is_empty() {
            continue;
        }
        let range = intersect(&child_node.range, &effective);
        if range.start < range.end {
            children.push((range, child));
        }
    }

    if children.is_empty() {
        let mut cursor = start;
        for content in &node.content {
            let range = intersect(content, &effective);
            if range.start < cursor {
                // Node content is merged on construction; keep the clip
                // monotone defensively.
                continue;
            }
            if range.start >= range.end {
                continue;
            }
            if range.start > cursor {
                visit(Segment::Marker(cursor..range.start));
            }
            visit(Segment::Content(range.clone()));
            cursor = range.end;
        }
        if cursor < end {
            visit(Segment::Marker(cursor..end));
        }
        return;
    }

    children.sort_by_key(|(range, _)| (range.start, range.end));
    let mut child_union: Vec<Range<usize>> = Vec::with_capacity(children.len());
    for (range, _) in &children {
        match child_union.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => child_union.push(range.clone()),
        }
    }

    let mut content: Vec<Range<usize>> = Vec::new();
    for range in &node.content {
        let range = intersect(range, &effective);
        if range.start < range.end {
            subtract_into(&range, &child_union, &mut content);
        }
    }
    // Merge adjacent/overlapping portions in place (subtraction from sorted
    // blockers is already ordered).
    let mut write = 0usize;
    for read in 0..content.len() {
        let next = content[read].clone();
        if write > 0 && next.start <= content[write - 1].end {
            if next.end > content[write - 1].end {
                content[write - 1].end = next.end;
            }
        } else {
            content[write] = next;
            write += 1;
        }
    }
    content.truncate(write);

    let mut cursor = start;
    let mut child_idx = 0;
    let mut content_idx = 0;
    while child_idx < children.len() || content_idx < content.len() {
        let next_child = children.get(child_idx).map(|(range, _)| range.start);
        let next_content = content.get(content_idx).map(|range| range.start);
        if next_child.is_some() && (next_content.is_none() || next_child <= next_content) {
            let (range, child) = &children[child_idx];
            if range.start > cursor {
                visit(Segment::Marker(cursor..range.start));
            }
            visit(Segment::Child(*child));
            cursor = cursor.max(range.end);
            child_idx += 1;
        } else {
            let range = &content[content_idx];
            if range.start > cursor {
                visit(Segment::Marker(cursor..range.start));
            }
            visit(Segment::Content(range.clone()));
            cursor = cursor.max(range.end);
            content_idx += 1;
        }
    }
    if cursor < end {
        visit(Segment::Marker(cursor..end));
    }
}

/// Append the parts of `range` not covered by sorted `blockers` to `out`.
fn subtract_into(range: &Range<usize>, blockers: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    let mut cursor = range.start;
    for blocker in blockers {
        if blocker.end <= cursor {
            continue;
        }
        if blocker.start >= range.end {
            break;
        }
        if blocker.start > cursor {
            out.push(cursor..blocker.start.min(range.end));
        }
        cursor = cursor.max(blocker.end);
        if cursor >= range.end {
            return;
        }
    }
    if cursor < range.end {
        out.push(cursor..range.end);
    }
}

/// Intersection of two ranges (may be empty or inverted; callers check).
fn intersect(range: &Range<usize>, other: &Range<usize>) -> Range<usize> {
    range.start.max(other.start)..range.end.min(other.end)
}

/// `range` minus every `blocker`, in order.
fn subtract(range: &Range<usize>, blockers: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut cursor = range.start;
    for blocker in blockers {
        if blocker.end <= cursor {
            continue;
        }
        if blocker.start >= range.end {
            break;
        }
        if blocker.start > cursor {
            parts.push(cursor..blocker.start.min(range.end));
        }
        cursor = cursor.max(blocker.end);
        if cursor >= range.end {
            break;
        }
    }
    if cursor < range.end {
        parts.push(cursor..range.end);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definitions::DefinitionMap;
    use crate::inline::{
        parse_inline_tree, parse_inline_tree_in_block, parse_inline_tree_in_block_with,
    };

    fn pieces(source: &str, caret: Option<usize>) -> Vec<DecorationPiece> {
        let parse = parse_inline_tree_in_block(source, 0);
        decorate(&parse, 0..source.len(), caret)
    }

    fn text_ranges(pieces: &[DecorationPiece]) -> Vec<(Range<usize>, StyleSet)> {
        pieces
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Text { styles } => Some((piece.range.clone(), *styles)),
                _ => None,
            })
            .collect()
    }

    fn hidden_ranges(pieces: &[DecorationPiece]) -> Vec<(Range<usize>, usize)> {
        pieces
            .iter()
            .filter_map(|piece| match &piece.kind {
                PieceKind::Hidden { marker_of } => Some((piece.range.clone(), *marker_of)),
                _ => None,
            })
            .collect()
    }

    /// Pieces are ordered, non-empty, on char boundaries and exactly tile
    /// `block_range`.
    fn assert_tiling(source: &str, block_range: Range<usize>, pieces: &[DecorationPiece]) {
        let mut cursor = block_range.start;
        for piece in pieces {
            assert_eq!(
                piece.range.start, cursor,
                "gap/overlap at {:?} in {source:?}: {pieces:?}",
                piece.range
            );
            assert!(
                piece.range.start < piece.range.end,
                "empty piece in {source:?}"
            );
            assert!(
                piece.range.end <= block_range.end,
                "piece {:?} outside block {block_range:?} of {source:?}",
                piece.range
            );
            assert!(
                source.is_char_boundary(piece.range.start)
                    && source.is_char_boundary(piece.range.end),
                "piece {:?} splits a char in {source:?}",
                piece.range
            );
            cursor = piece.range.end;
        }
        assert_eq!(
            cursor, block_range.end,
            "tiling stops at {cursor} in {source:?}: {pieces:?}"
        );
    }

    #[test]
    fn subtract_widgets_keeps_the_subtracted_range() {
        let claim = Claim::marker(0..10, BlockMarkerRole::TableDelimiter, Some(0));
        let widget = DecorationPiece {
            range: 3..7,
            kind: PieceKind::Widget {
                node: 0,
                widget: WidgetKind::Image {
                    destination: "x.png".into(),
                    title: None,
                    alt: "a".into(),
                },
            },
        };
        let pieces = subtract_widgets(vec![claim], std::slice::from_ref(&widget));
        let ranges: Vec<Range<usize>> = pieces.iter().map(|claim| claim.range.clone()).collect();
        assert_eq!(ranges, vec![0..3, 7..10], "a claim never covers a widget");
    }

    #[test]
    fn plain_text_is_one_piece() {
        let pieces = pieces("hello", None);
        assert_eq!(
            pieces,
            vec![DecorationPiece {
                range: 0..5,
                kind: PieceKind::Text {
                    styles: StyleSet::EMPTY
                },
            }]
        );
    }

    #[test]
    fn empty_block_has_no_pieces() {
        let parse = parse_inline_tree_in_block("", 0);
        assert!(decorate(&parse, 0..0, None).is_empty());
        let parse = parse_inline_tree_in_block("plain", 0);
        assert_eq!(decorate(&parse, 0..0, Some(0)).len(), 0);
    }

    #[test]
    fn emphasis_hides_its_markers_without_a_caret() {
        let pieces = pieces("*em*", None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (3..4, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..3, StyleSet::EMPHASIS)]);
        assert_tiling("*em*", 0..4, &pieces);
    }

    #[test]
    fn caret_reveals_markers_as_marker_text() {
        let pieces = pieces("*em*", Some(2));
        assert!(hidden_ranges(&pieces).is_empty());
        assert_eq!(
            text_ranges(&pieces),
            vec![
                (0..1, StyleSet::MARKER),
                (1..3, StyleSet::EMPHASIS),
                (3..4, StyleSet::MARKER),
            ]
        );
        assert_tiling("*em*", 0..4, &pieces);
    }

    #[test]
    fn caret_boundaries_are_closed() {
        // The emphasis is 0..4; the caret reveals it at both edges.
        for caret in [0, 4] {
            let pieces = pieces("*em* x", Some(caret));
            assert!(hidden_ranges(&pieces).is_empty(), "caret {caret}");
        }
        for caret in [5, 6] {
            let pieces = pieces("*em* x", Some(caret));
            assert_eq!(
                hidden_ranges(&pieces),
                vec![(0..1, 0), (3..4, 0)],
                "caret {caret}"
            );
        }
    }

    #[test]
    fn moving_the_caret_flips_exactly_the_marker_pieces() {
        let outside = pieces("**a *b* c**", None);
        let inside = pieces("**a *b* c**", Some(5));
        assert_eq!(outside.len(), inside.len());
        let mut flipped = Vec::new();
        for (before, after) in outside.iter().zip(&inside) {
            assert_eq!(before.range, after.range, "piece ranges must not move");
            match (&before.kind, &after.kind) {
                (
                    PieceKind::Hidden { marker_of },
                    PieceKind::Text {
                        styles: StyleSet::MARKER,
                    },
                ) => flipped.push(*marker_of),
                (PieceKind::Text { .. }, PieceKind::Text { .. }) => {}
                (before, after) => panic!("unexpected flip {before:?} -> {after:?}"),
            }
        }
        // Strong markers (0..2, 10..11) and emphasis markers (4..5, 6..7).
        assert_eq!(flipped.len(), 4, "{flipped:?}");
        assert_eq!(flipped.iter().filter(|&&marker| marker == 0).count(), 2);
        assert_eq!(flipped.iter().filter(|&&marker| marker == 1).count(), 2);
    }

    #[test]
    fn styles_compose_from_the_whole_ancestry() {
        // `***x***`: x is both emphasized and strong.
        let pieces = pieces("***x***", None);
        let x = pieces
            .iter()
            .find(|piece| piece.range == (3..4))
            .expect("x piece");
        assert_eq!(
            x.kind,
            PieceKind::Text {
                styles: StyleSet::EMPHASIS | StyleSet::STRONG,
            }
        );
        assert_tiling("***x***", 0..7, &pieces);
    }

    #[test]
    fn nested_styles_apply_only_where_the_construct_is() {
        let pieces = pieces("**a *b* c**", None);
        let style_at = |range: Range<usize>| {
            pieces
                .iter()
                .find(|piece| piece.range == range)
                .map(|piece| match piece.kind {
                    PieceKind::Text { styles } => styles,
                    _ => panic!("not text"),
                })
                .unwrap_or_else(|| panic!("no piece at {range:?}: {pieces:?}"))
        };
        assert_eq!(style_at(2..4), StyleSet::STRONG);
        assert_eq!(style_at(5..6), StyleSet::STRONG | StyleSet::EMPHASIS);
        assert_eq!(style_at(7..9), StyleSet::STRONG);
    }

    #[test]
    fn link_style_composes_with_nested_strong() {
        let pieces = pieces("[**a**](u)", None);
        let a = pieces
            .iter()
            .find(|piece| piece.range == (3..4))
            .expect("a piece");
        assert_eq!(
            a.kind,
            PieceKind::Text {
                styles: StyleSet::LINK | StyleSet::STRONG,
            }
        );
        // The destination is hidden with the link's markers.
        let hidden: Vec<Range<usize>> = hidden_ranges(&pieces)
            .into_iter()
            .map(|(range, _)| range)
            .collect();
        assert!(hidden.contains(&(6..10)), "{hidden:?}");
    }

    #[test]
    fn image_is_a_widget_without_the_caret() {
        let source = "![alt *em*](src \"t\")";
        let pieces = pieces(source, None);
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert_eq!(pieces[0].range, 0..source.len());
        assert_eq!(
            pieces[0].kind,
            PieceKind::Widget {
                node: 0,
                widget: WidgetKind::Image {
                    destination: "src".to_string(),
                    title: Some("t".to_string()),
                    alt: "alt em".to_string(),
                },
            }
        );
        assert_tiling(source, 0..source.len(), &pieces);
    }

    #[test]
    fn image_with_caret_reveals_its_source() {
        let source = "![alt](src)";
        let pieces = pieces(source, Some(4));
        assert!(
            pieces
                .iter()
                .all(|piece| !matches!(piece.kind, PieceKind::Widget { .. })),
            "{pieces:?}"
        );
        assert_tiling(source, 0..source.len(), &pieces);
        assert!(hidden_ranges(&pieces).is_empty());
        let text: String = text_ranges(&pieces)
            .iter()
            .map(|(range, _)| &source[range.clone()])
            .collect();
        assert_eq!(text, source);
    }

    /// Pieces of block 0 of `source` with the block-level (line-scoped) reveal.
    fn block_pieces(source: &str, caret: Option<usize>) -> Vec<DecorationPiece> {
        let index = BlockIndex::new(source);
        let reveal = caret.map_or(Reveal::NONE, Reveal::caret);
        decorate_block(&index, 0, reveal)
    }

    #[test]
    fn inline_math_hides_delimiters_and_styles_the_expression() {
        let source = "a $x^2$ b";
        let pieces = pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        // The `$` delimiters are markers; the expression is math text.
        assert_eq!(hidden_ranges(&pieces), vec![(2..3, 0), (6..7, 0)]);
        assert_eq!(
            text_ranges(&pieces),
            vec![
                (0..2, StyleSet::EMPTY),
                (3..6, StyleSet::MATH),
                (7..9, StyleSet::EMPTY),
            ]
        );
    }

    #[test]
    fn inline_math_reveals_its_source_at_the_caret() {
        let source = "a $x^2$ b";
        let pieces = pieces(source, Some(4));
        assert_tiling(source, 0..source.len(), &pieces);
        assert!(hidden_ranges(&pieces).is_empty(), "{pieces:?}");
        // Every byte of the construct is visible source: no math style on the
        // revealed text, the delimiters are markers.
        let math_styled = pieces.iter().any(|piece| {
            matches!(piece.kind, PieceKind::Text { styles } if styles.contains(StyleSet::MATH))
        });
        assert!(!math_styled, "{pieces:?}");
        let text: String = text_ranges(&pieces)
            .iter()
            .map(|(range, _)| &source[range.clone()])
            .collect();
        assert_eq!(text, source);
    }

    #[test]
    fn math_reveal_is_line_scoped() {
        // Two formulas on two lines of one paragraph: the caret's line
        // reveals only its own formula, unlike the node-scoped inline rule.
        let source = "a $x$ b\nc $y$ d\n";
        let x = source.find("$x$").expect("first formula");
        let y = source.find("$y$").expect("second formula");
        let pieces = block_pieces(source, Some(y + 1));
        assert_tiling(source, 0..source.len(), &pieces);
        let math_text: Vec<Range<usize>> = text_ranges(&pieces)
            .into_iter()
            .filter(|(_, styles)| styles.contains(StyleSet::MATH))
            .map(|(range, _)| range)
            .collect();
        // Only the first formula renders as math; the caret's line is source.
        assert_eq!(math_text, vec![x + 1..x + 2]);
        // The caret's formula has no hidden bytes left.
        assert!(
            !pieces.iter().any(|piece| {
                matches!(piece.kind, PieceKind::Hidden { .. })
                    && piece.range.start >= y
                    && piece.range.end <= y + 3
            }),
            "{pieces:?}"
        );
    }

    #[test]
    fn block_math_hides_its_fences_and_normalizes_its_lines() {
        let source = "$$\n\\frac{a}{b}\n$$\n";
        let pieces = block_pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        // Both `$$` runs (with their newlines) are hidden.
        let hidden: Vec<Range<usize>> = hidden_ranges(&pieces)
            .into_iter()
            .map(|(range, _)| range)
            .collect();
        let closing = source.rfind("$$").expect("closing fence");
        assert!(hidden.iter().any(|range| range.start == 0), "{hidden:?}");
        assert!(
            hidden.iter().any(|range| range.start >= closing),
            "{hidden:?}"
        );
        // The expression line carries the display-math style.
        let expression = source.find("\\frac").unwrap();
        let piece = pieces
            .iter()
            .find(|piece| piece.range.start <= expression && expression < piece.range.end)
            .expect("expression piece");
        assert!(
            matches!(
                piece.kind,
                PieceKind::Text { styles } if styles.contains(StyleSet::MATH | StyleSet::MATH_BLOCK)
            ),
            "{piece:?}"
        );
    }

    #[test]
    fn block_math_reveals_when_the_caret_is_on_any_of_its_lines() {
        let source = "$$\n\\frac{a}{b}\n$$\n";
        let frac = source.find("\\frac").unwrap();
        let pieces = block_pieces(source, Some(frac + 2));
        assert_tiling(source, 0..source.len(), &pieces);
        let math_styled = pieces.iter().any(|piece| {
            matches!(piece.kind, PieceKind::Text { styles } if styles.contains(StyleSet::MATH))
        });
        assert!(
            !math_styled,
            "the caret on the expression line reveals all of it"
        );
        // Every byte is visible: hidden markers are gone.
        assert!(hidden_ranges(&pieces).is_empty(), "{pieces:?}");
        // A caret on a far line of another block reveals nothing here.
        let far_source = "$$\na\n$$\n\nfar\n";
        let far = block_pieces(far_source, Some(far_source.len() - 1));
        assert!(far
            .iter()
            .any(|piece| matches!(piece.kind, PieceKind::Hidden { .. })));
    }

    #[test]
    fn math_export_is_unchanged_by_rendering() {
        let source = "text $\\frac{a}{b}$ and\n\n$$\n\\sqrt{x}\n$$\n";
        let index = BlockIndex::new(source);
        // Decoration and display never touch the document: the buffer is the
        // canonical source, byte for byte.
        for block in 0..index.blocks().len() {
            for caret in [None, Some(0), Some(index.text_buffer().len_chars())] {
                let reveal = caret.map_or(Reveal::NONE, Reveal::caret);
                let _ = decorate_block(&index, block, reveal);
            }
        }
        let text: String = index
            .text_buffer()
            .slice(0..index.text_buffer().len_chars());
        assert_eq!(text, source);
    }

    #[test]
    fn seeded_random_math_documents_tile_and_never_panic() {
        use crate::rng::SplitMix64;

        let atoms = [
            "a",
            "$",
            "$$",
            "\\frac",
            "{",
            "}",
            "^",
            "_",
            "\\",
            "\n",
            "\\sqrt{2}",
            "é",
            "🙂",
        ];
        let mut rng = SplitMix64::new(0x0045_0045);
        for _ in 0..300 {
            let len = rng.below(40);
            let source: String = (0..len).map(|_| atoms[rng.below(atoms.len())]).collect();
            if source.is_empty() {
                continue;
            }
            let index = BlockIndex::new(&source);
            for block in 0..index.blocks().len() {
                let range = index.block_byte_range(block).expect("block range");
                for caret in [
                    Reveal::NONE,
                    Reveal::caret(range.start),
                    Reveal::caret(range.end.min(source.len())),
                    Reveal::caret(range.start + (range.end - range.start) / 2),
                ] {
                    let pieces = decorate_block(&index, block, caret);
                    assert_tiling(&source, range.clone(), &pieces);
                    // Math pieces are always source ranges; nothing is
                    // invented or dropped.
                    for piece in &pieces {
                        if let PieceKind::Text { styles } = piece.kind {
                            if styles.contains(StyleSet::MATH) {
                                assert!(source.is_char_boundary(piece.range.start));
                                assert!(source.is_char_boundary(piece.range.end));
                            }
                        }
                    }
                }
            }
        }
    }

    // -- Mermaid ---------------------------------------------------------

    /// A Mermaid fixture with `info` as the fence info word.
    fn mermaid_source(info: &str) -> String {
        format!("```{info}\nflowchart TD\n  A[Open] --> B{{Decide?}}\n  B -->|yes| C(Done)\n```\n")
    }

    /// The widget pieces of a decoration.
    fn widgets(pieces: &[DecorationPiece]) -> Vec<&DecorationPiece> {
        pieces
            .iter()
            .filter(|piece| matches!(piece.kind, PieceKind::Widget { .. }))
            .collect()
    }

    /// The parsed diagram of a Mermaid widget piece.
    fn mermaid_diagram(piece: &DecorationPiece) -> &crate::mermaid::Diagram {
        match &piece.kind {
            PieceKind::Widget {
                widget: WidgetKind::Mermaid { diagram },
                ..
            } => diagram,
            other => panic!("not a mermaid widget: {other:?}"),
        }
    }

    #[test]
    fn mermaid_fence_becomes_one_block_widget() {
        let source = mermaid_source("mermaid");
        let pieces = block_pieces(&source, None);
        assert_tiling(&source, 0..source.len(), &pieces);
        let widgets = widgets(&pieces);
        assert_eq!(widgets.len(), 1, "{pieces:?}");
        assert_eq!(widgets[0].range, 0..source.len());
        let diagram = mermaid_diagram(widgets[0]);
        assert_eq!(diagram.nodes.len(), 3);
        assert_eq!(diagram.edges.len(), 2);
        assert_eq!(diagram.nodes[0].label, "Open");
        assert_eq!(diagram.nodes[1].shape, crate::mermaid::NodeShape::Diamond);
        assert_eq!(diagram.nodes[2].shape, crate::mermaid::NodeShape::Rounded);
    }

    #[test]
    fn mermaid_widget_is_one_atomic_display_entry() {
        use crate::display::{DisplayKind, DisplayMap};

        let source = mermaid_source("mermaid");
        let index = BlockIndex::new(&source);
        let pieces = decorate_block(&index, 0, Reveal::NONE);
        let map = DisplayMap::from_pieces(&source, 0..source.len(), &pieces, 0);
        let widget_entries: Vec<_> = map
            .entries()
            .iter()
            .filter(|entry| matches!(entry.kind, DisplayKind::Widget { .. }))
            .collect();
        assert_eq!(widget_entries.len(), 1, "{:?}", map.entries());
        assert_eq!(widget_entries[0].source, 0..source.len());
        // The widget owns every line break of the block: one display line.
        assert_eq!(map.lines().len(), 1, "{:?}", map.lines());
    }

    #[test]
    fn mermaid_widget_reveals_the_source_on_its_lines() {
        let source = mermaid_source("mermaid");
        let inside = source.find("A[Open]").expect("node text");
        let pieces = block_pieces(&source, Some(inside));
        assert_tiling(&source, 0..source.len(), &pieces);
        assert!(widgets(&pieces).is_empty(), "the source is revealed");
        // Every byte of the block is text or a marker: nothing is dropped.
        let text: String = text_ranges(&pieces)
            .iter()
            .map(|(range, _)| &source[range.clone()])
            .collect();
        assert!(text.contains("flowchart TD"));
        assert!(text.contains("A[Open]"));
        assert!(text.contains("B{Decide?}"));
        // A caret on a far line collapses it back to the widget: the block is
        // followed by a paragraph and the caret sits in it.
        let document = format!("{source}\nafter\n");
        let far_start = source.len() + 2;
        let index = BlockIndex::new(&document);
        let pieces = decorate_block(&index, 0, Reveal::caret(far_start));
        assert_eq!(widgets(&pieces).len(), 1);
    }

    #[test]
    fn invalid_mermaid_falls_back_to_exactly_the_code_block() {
        // Same bytes except the 7-char info word: an unsupported statement
        // must paint exactly like a plain fence.
        let invalid = "```mermaid\nflowchart TD\n  subgraph one\n  A --> B\n```\n";
        let plain = "```plainxx\nflowchart TD\n  subgraph one\n  A --> B\n```\n";
        assert_eq!(invalid.len(), plain.len());
        for caret in [None, Some(invalid.find("A -->").expect("edge"))] {
            let rendered = block_pieces(invalid, caret);
            let code = block_pieces(plain, caret);
            assert_eq!(rendered, code, "caret {caret:?}");
            assert!(widgets(&rendered).is_empty());
        }
    }

    #[test]
    fn unparsable_mermaid_falls_back_too() {
        let source = mermaid_source("mermaid").replace("A[Open]", "A[unclosed");
        let pieces = block_pieces(&source, None);
        assert_tiling(&source, 0..source.len(), &pieces);
        assert!(widgets(&pieces).is_empty());
    }

    #[test]
    fn mermaid_export_is_unchanged_by_rendering() {
        let source = mermaid_source("mermaid");
        let index = BlockIndex::new(&source);
        for caret in [None, Some(0), Some(source.find("B -->").expect("edge"))] {
            let reveal = caret.map_or(Reveal::NONE, Reveal::caret);
            let _ = decorate_block(&index, 0, reveal);
        }
        // The buffer is the canonical source, byte for byte.
        let text = index
            .text_buffer()
            .slice(0..index.text_buffer().len_chars());
        assert_eq!(text, source);
    }

    #[test]
    fn mermaid_in_a_quote_is_still_one_widget() {
        let source = "> ```mermaid\n> graph TD\n> A --> B\n> ```\n";
        let pieces = block_pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        assert_eq!(widgets(&pieces).len(), 1, "{pieces:?}");
    }

    #[test]
    fn an_unclosed_mermaid_fence_still_renders() {
        // A fence runs to the end of the document, so the body is complete.
        let source = "```mermaid\ngraph TD\n A --> B\n";
        let pieces = block_pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        assert_eq!(widgets(&pieces).len(), 1);
    }

    #[test]
    fn a_mermaid_header_without_nodes_is_not_a_widget() {
        let source = "```mermaid\ngraph TD\n```\n";
        let pieces = block_pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        assert!(widgets(&pieces).is_empty(), "nothing to draw");
    }

    #[test]
    fn seeded_random_mermaid_documents_tile_and_never_panic() {
        use crate::rng::SplitMix64;

        let atoms = [
            "```mermaid\n",
            "```\n",
            "graph TD\n",
            "flowchart LR\n",
            "A --> B\n",
            "B{?} -->|x| C\n",
            "D(round)\n",
            "%% comment\n",
            "subgraph x\n",
            "end\n",
            "A[unclosed\n",
            "é🙂 --> Z\n",
            "\n",
        ];
        let mut rng = SplitMix64::new(0x0046_0046);
        for _ in 0..300 {
            let len = rng.below(12);
            let source: String = (0..len).map(|_| atoms[rng.below(atoms.len())]).collect();
            let index = BlockIndex::new(&source);
            for block in 0..index.blocks().len() {
                let range = index.block_byte_range(block).expect("block range");
                for caret in [
                    Reveal::NONE,
                    Reveal::caret(range.start),
                    Reveal::caret(range.end.min(source.len())),
                ] {
                    let pieces = decorate_block(&index, block, caret);
                    assert_tiling(&source, range.clone(), &pieces);
                }
            }
        }
    }

    #[test]
    fn escape_hides_only_the_backslash() {
        let hidden = pieces(r"\*", None);
        assert_eq!(hidden_ranges(&hidden), vec![(0..1, 0)]);
        assert_eq!(text_ranges(&hidden), vec![(1..2, StyleSet::EMPTY)]);
        assert_tiling(r"\*", 0..2, &hidden);

        let revealed = pieces(r"\*", Some(1));
        assert_eq!(
            text_ranges(&revealed),
            vec![(0..1, StyleSet::MARKER), (1..2, StyleSet::EMPTY)]
        );
    }

    #[test]
    fn code_hides_the_backtick_runs() {
        let pieces = pieces("a `co` b", None);
        assert_eq!(hidden_ranges(&pieces), vec![(2..3, 0), (5..6, 0)]);
        assert_eq!(text_ranges(&pieces)[1], (3..5, StyleSet::CODE));
        assert_tiling("a `co` b", 0..8, &pieces);
    }

    #[test]
    fn autolink_hides_angle_brackets_and_styles_the_url() {
        let pieces = pieces("<https://x>", None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (10..11, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..10, StyleSet::AUTOLINK)]);
        assert_tiling("<https://x>", 0..11, &pieces);
    }

    #[test]
    fn reference_link_target_text_is_hidden() {
        let source = "[x][ref]";
        let definitions = DefinitionMap::from_text("[ref]: /url\n");
        let parse = parse_inline_tree_in_block_with(source, 0, &definitions);
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_eq!(hidden_ranges(&pieces), vec![(0..1, 0), (2..8, 0)]);
        assert_eq!(text_ranges(&pieces), vec![(1..2, StyleSet::LINK)]);
        assert_tiling(source, 0..source.len(), &pieces);
    }

    #[test]
    fn multibyte_content_stays_on_char_boundaries() {
        let source = "*é中🙂*";
        let pieces = pieces(source, Some(2));
        assert_tiling(source, 0..source.len(), &pieces);
        let content = text_ranges(&pieces)
            .into_iter()
            .filter(|(_, styles)| styles.contains(StyleSet::EMPHASIS))
            .map(|(range, _)| &source[range])
            .collect::<String>();
        assert_eq!(content, "é中🙂");
    }

    #[test]
    fn tab_and_newline_content_is_visible() {
        let source = "*a\tb\nc*";
        let pieces = pieces(source, None);
        assert_tiling(source, 0..source.len(), &pieces);
        let content = text_ranges(&pieces)
            .into_iter()
            .filter(|(_, styles)| styles.contains(StyleSet::EMPHASIS))
            .map(|(range, _)| &source[range])
            .collect::<String>();
        assert_eq!(content, "a\tb\nc");
    }

    #[test]
    fn style_set_operations() {
        assert!(StyleSet::EMPTY.is_empty());
        assert!(!StyleSet::MARKER.is_empty());
        let both = StyleSet::EMPHASIS | StyleSet::STRONG;
        assert!(both.contains(StyleSet::EMPHASIS));
        assert!(both.contains(StyleSet::STRONG));
        assert!(!both.contains(StyleSet::CODE));
        assert_eq!(both.union(StyleSet::CODE).bits(), 0b1011);
        assert_eq!(StyleSet::of_kind(InlineKind::Image), StyleSet::EMPTY);
        assert_eq!(StyleSet::of_kind(InlineKind::Autolink), StyleSet::AUTOLINK);
    }

    /// F-TR-001 / F-AR-001: the Wikipedia repro. The escaped parens belong to
    /// the hidden destination, so they must not render and must not join the
    /// link text.
    #[test]
    fn escape_in_hidden_destination_does_not_leak() {
        let source = "[wiki](https://en.wikipedia.org/wiki/Foo_\\(bar\\))";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links.len(), 1);
        assert_eq!(parse.links[0].text, "wiki");
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_tiling(source, 0..source.len(), &pieces);
        let visible: String = pieces
            .iter()
            .filter_map(|piece| match piece.kind {
                PieceKind::Text { .. } => Some(&source[piece.range.clone()]),
                _ => None,
            })
            .collect();
        assert_eq!(visible, "wiki");
    }

    /// F-TR-001: an escape in an image destination is not alt text.
    #[test]
    fn image_alt_ignores_escapes_in_the_destination() {
        let source = "![alt](a\\*b)";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links[0].text, "alt");
        let pieces = decorate(&parse, 0..source.len(), None);
        assert_eq!(
            pieces,
            vec![DecorationPiece {
                range: 0..source.len(),
                kind: PieceKind::Widget {
                    node: 0,
                    widget: WidgetKind::Image {
                        destination: "a*b".to_string(),
                        title: None,
                        alt: "alt".to_string(),
                    },
                },
            }]
        );

        // An escape in the alt itself is still text.
        let source = "![a\\*b](src)";
        let parse = parse_inline_tree_in_block(source, 0);
        assert_eq!(parse.links[0].text, "a*b");
    }

    #[test]
    fn escape_in_title_and_reference_label_stays_hidden() {
        for source in ["[x](u \"a\\*b\")", "[x][a\\*b]"] {
            let definitions = DefinitionMap::from_text("[a\\*b]: /url\n");
            let parse = parse_inline_tree_in_block_with(source, 0, &definitions);
            assert_eq!(parse.links.len(), 1, "{source:?}");
            assert_eq!(parse.links[0].text, "x", "{source:?}");
            let pieces = decorate(&parse, 0..source.len(), None);
            assert!(
                !pieces
                    .iter()
                    .any(|piece| matches!(piece.kind, PieceKind::Text { .. })
                        && &source[piece.range.clone()] == "*"),
                "{source:?}: escaped marker leaked: {pieces:?}"
            );
            // With the caret inside the link, the whole marker (escape
            // included) is revealed as MARKER text - never half-hidden.
            let link = parse
                .nodes
                .iter()
                .position(|node| node.kind == InlineKind::Link)
                .expect("link node");
            let link_range = parse.nodes[link].range.clone();
            let pieces = decorate(&parse, 0..source.len(), Some(link_range.start));
            for piece in &pieces {
                if link_range.start <= piece.range.start && piece.range.end <= link_range.end {
                    assert!(
                        !matches!(piece.kind, PieceKind::Hidden { .. }),
                        "{source:?}: marker stayed hidden inside a revealed link: {pieces:?}"
                    );
                }
            }
            assert!(
                pieces
                    .iter()
                    .any(|piece| matches!(piece.kind, PieceKind::Text { styles }
                    if styles.contains(StyleSet::MARKER))),
                "{source:?}: no revealed marker text: {pieces:?}"
            );
        }
    }

    /// F-AR-002: marker text is never merged, so a caret move only flips the
    /// kind of a piece, never its range (images are the documented exception).
    #[test]
    fn piece_ranges_are_stable_across_caret_moves() {
        for source in ["[*a*](u)", "**_x_**", "~~*a*~~", "**a *b* c**"] {
            let outside = pieces(source, None);
            for caret in 0..=source.len() {
                let inside = pieces(source, Some(caret));
                assert_eq!(outside.len(), inside.len(), "{source:?} caret {caret}");
                for (before, after) in outside.iter().zip(&inside) {
                    assert_eq!(
                        before.range, after.range,
                        "{source:?} caret {caret}: {outside:?} vs {inside:?}"
                    );
                }
            }
        }
    }

    /// F-AR-004: reference-definition blocks have no inline nodes, so the
    /// inline primitive decorates them as plain text. Block-level hiding is
    /// `decorate_block`'s job (see `tests/block_decoration.rs`); pinned here so
    /// the division stays a decision, not an accident.
    #[test]
    fn reference_definition_blocks_have_no_inline_nodes() {
        let index = crate::BlockIndex::new("[a]: /u \"t\"\n\npara\n");
        let block = &index.blocks()[0];
        let start = index.text_buffer().char_to_byte(block.range.start);
        let end = start + index.text_buffer().slice(block.range.clone()).len();
        let parse = parse_inline_tree(&index, 0);
        assert!(parse.nodes.is_empty());
        let pieces = decorate(&parse, start..end, None);
        assert_eq!(pieces.len(), 1);
        assert!(matches!(pieces[0].kind, PieceKind::Text { styles } if styles.is_empty()));
    }

    /// The definitions seam is output-identical: passing the index's own map
    /// and span list to `decorate_block_with_definitions` equals both the
    /// cached and the uncached entry point, for every block and reveal.
    #[test]
    fn decorate_with_definitions_is_output_identical() {
        let text = "# heading [a]\n\n[a]: /url\n\n> quote [a] *em*\n\n\
                    - item [a]\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\ncode\n```\n\n\
                    plain [a] paragraph\n";
        let index = crate::BlockIndex::new(text);
        let definitions = index.definitions();
        let spans = definitions.spans();
        for block in 0..index.blocks().len() {
            let byte_range = index.block_byte_range(block).unwrap();
            let carets = [
                None,
                Some(byte_range.start),
                Some(byte_range.start + (byte_range.end - byte_range.start) / 2),
                Some(byte_range.end),
                Some(text.len()),
            ];
            for caret in carets {
                let reveal = Reveal { caret };
                let mut cache = InlineCache::with_capacity(8);
                let with = decorate_block_with_definitions(
                    &mut cache,
                    &index,
                    block,
                    reveal,
                    definitions,
                    spans,
                );
                let cached = decorate_block_cached(
                    &mut InlineCache::with_capacity(8),
                    &index,
                    block,
                    reveal,
                );
                let uncached = decorate_block(&index, block, reveal);
                assert_eq!(with, cached, "block {block} caret {caret:?}");
                assert_eq!(with, uncached, "block {block} caret {caret:?}");
            }
        }
    }
}
