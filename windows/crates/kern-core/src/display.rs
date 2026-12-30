//! Display map: the bidirectional mapping between a block's source bytes and
//! the display units a text layout consumes.
//!
//! # Coordinates
//!
//! **Source is absolute UTF-8 bytes** - the same coordinate system as
//! [`InlineSpan`](crate::InlineSpan), [`InlineParse`](crate::InlineParse) and
//! [`DecorationPiece`]. **Display is absolute UTF-16 code units**, with
//! `display_base` as the absolute offset of the block start: a block-local map
//! uses `0`, a viewport passes the accumulated display length of the blocks
//! before it. One [`DisplayMap`] never mixes a local and a global display
//! offset.
//!
//! A display unit is what layout advances by:
//!
//! - visible text contributes one unit per UTF-16 code unit (an astral char is
//!   two; `é` and `中` are one each);
//! - a [`DisplayKind::Widget`] contributes exactly one placeholder unit
//!   (`U+FFFC`), however long its source is;
//! - a [`DisplayKind::LineBreak`] contributes the UTF-16 length of its source
//!   when visible (`1` for `\n`, `2` for `\r\n`) and zero when hidden;
//! - a [`DisplayKind::Hidden`] entry contributes zero.
//!
//! # Entries
//!
//! Entries refine the decoration: every decoration piece keeps its source
//! range, but a `Text` or `Hidden` piece is split at its `\n` bytes so line
//! breaks become their own [`DisplayKind::LineBreak`] entries (the `\r` of a
//! CRLF stays with the break when it is in the same piece). A `Widget` is one
//! atomic entry and is never split, even when its source contains a newline.
//! A `Text` piece carrying [`StyleSet::MATH`](crate::StyleSet::MATH) becomes
//! [`DisplayKind::Math`]: it keeps its source range but displays the
//! normalized Unicode text of [`normalize_latex`], still split at `\n` so the
//! line table stays exact. Entries are ordered and tile the block source
//! range; their display ranges are contiguous from `display_base`.
//!
//! # Affinity
//!
//! The forward map is single-valued for every source position except inside a
//! widget: there the position is not a caret position at all, so
//! [`Affinity::Before`] snaps to the widget's display start and
//! [`Affinity::After`] to its end. Everywhere else the affinity does not
//! change the display offset; it only disambiguates the inverse, where a hidden
//! run makes many source positions share one display offset:
//! [`Affinity::Before`] is the smallest preimage, [`Affinity::After`] the
//! largest. [`DisplayMap::display_to_source`] is `Before`;
//! [`DisplayMap::display_to_source_with`] takes the affinity explicitly.
//!
//! # Lines
//!
//! Every `\n` outside a widget ends a line, hidden or not; a hidden break ends
//! the line but advances no display unit. `\r\n` is one break and the `\r` is
//! never content. A widget containing a newline belongs to exactly one line,
//! so [`DisplayLine::source`] may contain several `\n`s (the deliberate
//! exception to "every `\n` splits"). A block ending in a line break has no
//! phantom trailing line, and an empty block has no entries and no lines.
//!
//! A widget is atomic even when it owns the `\r` of what looks like a CRLF: if
//! a widget's source ends in `\r` and the next entry is a `\n` break, the
//! widget's bytes (including that `\r`) are content and the break is
//! [`LineBreak::Lf`]. [`decorate_block`] never produces such a widget - image
//! ranges end at `)` or `]` - but [`DisplayMap::from_pieces`] accepts any
//! tiling and the line table stays consistent with widget atomicity instead of
//! splitting the widget.
//!
//! # Complexity
//!
//! Construction is O(block bytes + entries). [`DisplayMap::entry_at_source`],
//! [`DisplayMap::line_of_source`] and [`DisplayMap::line_of_display`] are
//! O(log n). [`DisplayMap::source_to_display`] and the
//! [`DisplayMap::display_to_source_with`] family are O(log n + k): a binary
//! search locates the entry, then a UTF-16 prefix walk covers k chars of that
//! entry. A block that parses as one long text entry therefore costs
//! O(offset) for a lookup; per-entry checkpoints would be the fix if
//! hit-testing ever measures hot.

use std::ops::Range;

use crate::block_index::BlockIndex;
use crate::cache::InlineCache;
use crate::decoration::{
    decorate_block, decorate_block_with_source, BlockMarkerRole, DecorationPiece, PieceKind,
    Reveal, StyleSet, WidgetKind,
};
use crate::math::normalize_latex;

/// Which side of an ambiguous source position a caret belongs to.
///
/// Used only where several source positions share one display offset (hidden
/// runs) or where a source position has no display offset of its own (inside a
/// widget).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Affinity {
    /// The position before the ambiguous region (smallest source preimage).
    #[default]
    Before,
    /// The position after the ambiguous region (largest source preimage).
    After,
}

/// What one display entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayKind {
    /// One projected separator. Cell breaks wrap inside the physical row.
    MarkdownBreak { cell: bool },
    /// Visible source text, with every style that applies to it.
    Text { styles: StyleSet },
    /// Zero-width syntax. The block role lets the host paint a replacement
    /// (e.g. a checkbox) without adding caret stops or enlarging text entries.
    Hidden(Option<BlockMarkerRole>),
    /// Atomic object: exactly one display unit (the `U+FFFC` placeholder).
    ///
    /// The widget payload is boxed: it carries owned strings, while the
    /// overwhelming majority of entries are text or hidden runs. Inlining it
    /// would size every entry for the rare widget (measured: most of the
    /// engine's retained memory).
    Widget {
        node: usize,
        widget: Box<WidgetKind>,
    },
    /// One source line break (`\n` or `\r\n`). Its display width is the UTF-16
    /// length of its source when the break is visible and zero when hidden.
    LineBreak,
    /// Math content: the source bytes render as the normalized Unicode text in
    /// `text`, not as themselves (see [`normalize_latex`]). The entry is
    /// atomic for caret mapping, like a widget: a source offset inside it maps
    /// to its display start (`Before`) or end (`After`), and a display offset
    /// inside it maps back to its source start or end. When the caret reaches
    /// the formula the decoration reveals the raw source, so the atomic view
    /// only exists while the caret is elsewhere.
    Math { styles: StyleSet, text: Box<str> },
}

/// One contiguous entry of the display map.
///
/// `source` is an absolute UTF-8 byte range, `display` an absolute UTF-16
/// range. Entries tile their block in both coordinate systems, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayEntry {
    /// Absolute source byte range (never empty).
    pub source: Range<usize>,
    /// Absolute display range in UTF-16 code units (empty for hidden source).
    pub display: Range<usize>,
    pub kind: DisplayKind,
}

impl DisplayKind {
    /// Marker to paint for a hidden block decoration.
    pub fn block_marker(&self) -> Option<BlockMarkerRole> {
        match self {
            Self::Hidden(role) => *role,
            _ => None,
        }
    }
}

/// The source line break a [`DisplayLine`] ends with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineBreak {
    /// A hard break or HTML separator rendered as one line feed.
    Markdown,
    /// The last line of a block that does not end in a break.
    None,
    /// `\n`.
    Lf,
    /// `\r\n`.
    CrLf,
}

/// One line of a block in both coordinate systems.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayLine {
    /// Whole line, line break included.
    pub source: Range<usize>,
    /// Whole line, line break included.
    pub display: Range<usize>,
    /// What layout draws: the line without its break (and without the `\r` of
    /// a CRLF). Hidden markers inside the line are still in this range; they
    /// are represented by zero-width entries, not by holes.
    pub content_source: Range<usize>,
    /// Same as `content_source`, in display units.
    pub content_display: Range<usize>,
    pub break_kind: LineBreak,
}

/// Memory accounting of one [`DisplayMap`], in bytes of heap storage.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayMapMemory {
    /// The block source text kept by the map.
    pub source: usize,
    /// Entry vector capacity (the `DisplayEntry` structs themselves).
    pub entries: usize,
    /// Line vector capacity.
    pub lines: usize,
    /// Heap of the boxed entry payloads: each widget entry's `WidgetKind`
    /// plus its owned strings, and each math entry's normalized text (the
    /// `Box` pointer lives in `entries`).
    pub widget_payload: usize,
}

impl DisplayMapMemory {
    /// Total bytes.
    pub fn total(&self) -> usize {
        self.source + self.entries + self.lines + self.widget_payload
    }
}

/// A block's source <-> display map.
///
/// Built from the block's decoration ([`DisplayMap::build`]) or from any
/// exactly-tiling piece list ([`DisplayMap::from_pieces`]). See the module
/// docs for the coordinate systems and the affinity rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayMap {
    /// The block's source text; entries index into it by absolute offset.
    source: String,
    block: Range<usize>,
    display: Range<usize>,
    entries: Vec<DisplayEntry>,
    lines: Vec<DisplayLine>,
}

impl DisplayMap {
    /// Build the display map of block `block_index` of `index`.
    ///
    /// `reveal` selects which Markdown markers are shown as text. The block's
    /// display starts at `0`; use [`build_at`](Self::build_at) to place it in a
    /// viewport. An out-of-range block yields an empty map (`block` and
    /// `display` both empty).
    pub fn build(index: &BlockIndex, block_index: usize, reveal: Reveal) -> Self {
        Self::build_at(index, block_index, reveal, 0)
    }

    /// [`build`](Self::build) with the block's display starting at
    /// `display_base`.
    ///
    /// A viewport walks its blocks in order and passes the previous map's
    /// [`display`](Self::display) end as the next base.
    pub fn build_at(
        index: &BlockIndex,
        block_index: usize,
        reveal: Reveal,
        display_base: usize,
    ) -> Self {
        let Some(block) = index.blocks().get(block_index) else {
            return Self {
                source: String::new(),
                block: 0..0,
                display: display_base..display_base,
                entries: Vec::new(),
                lines: Vec::new(),
            };
        };
        let block_range = index
            .block_byte_range(block_index)
            .expect("a block that exists has a byte range");
        let source = index.text_buffer().slice(block.range.clone());
        let pieces = decorate_block(index, block_index, reveal);
        Self::from_fragment_owned(
            source,
            block_range,
            &pieces,
            display_base,
            block.ends_block(),
        )
    }

    /// [`build_at`](Self::build_at) reusing an [`InlineCache`] for the block's
    /// inline parse.
    ///
    /// Identical to the uncached path by construction
    /// ([`decorate_block_cached`](crate::decorate_block_cached) equals
    /// [`decorate_block`]), but a warmed cache turns a per-frame
    /// rebuild into a cache hit plus the display walk. The cache is keyed by
    /// block identity, content, start byte, definitions identity and parser
    /// version (see [`InlineCache`]); the display map itself is not cached.
    pub fn build_cached(
        cache: &mut InlineCache,
        index: &BlockIndex,
        block_index: usize,
        reveal: Reveal,
        display_base: usize,
    ) -> Self {
        Self::build_cached_with_tasks(cache, index, block_index, reveal, display_base, false)
    }

    /// A cached map with optional Kern task presentation. The ordinary
    /// constructor keeps the strict block and inline decoration.
    pub fn build_cached_with_tasks(
        cache: &mut InlineCache,
        index: &BlockIndex,
        block_index: usize,
        reveal: Reveal,
        display_base: usize,
        document_tasks: bool,
    ) -> Self {
        Self::build_with_definitions(
            cache,
            index,
            block_index,
            reveal,
            display_base,
            document_tasks,
            None,
        )
    }

    /// Use a retained definition map for this revision, or resolve through
    /// the index when the caller doesn't have a current map. This lets
    /// navigation and layout share resolution across ordinary typing.
    pub fn build_with_definitions(
        cache: &mut InlineCache,
        index: &BlockIndex,
        block_index: usize,
        reveal: Reveal,
        display_base: usize,
        document_tasks: bool,
        definitions: Option<&crate::DefinitionMap>,
    ) -> Self {
        let Some(block) = index.blocks().get(block_index) else {
            return Self {
                source: String::new(),
                block: 0..0,
                display: display_base..display_base,
                entries: Vec::new(),
                lines: Vec::new(),
            };
        };
        let block_range = index
            .block_byte_range(block_index)
            .expect("a block that exists has a byte range");
        let source = index.text_buffer().slice(block.range.clone());
        let definitions = definitions.unwrap_or_else(|| index.definitions());
        let mut pieces = decorate_block_with_source(
            cache,
            index,
            block_index,
            block_range.clone(),
            &source,
            reveal,
            definitions,
            definitions.spans(),
        );
        if document_tasks {
            crate::decoration::apply_document_extensions(
                index,
                block_index,
                &source,
                block_range.start,
                definitions,
                reveal,
                &mut pieces,
            );
        }
        Self::from_fragment_owned(
            source,
            block_range,
            &pieces,
            display_base,
            block.ends_block(),
        )
    }

    /// Build the map from an exactly-tiling decoration piece list.
    ///
    /// `source` is the block's own source slice and `block_range` is its
    /// absolute byte range in the document (`source.len() ==
    /// block_range.len()`); `display_base` is the absolute display offset of
    /// the block start. The pieces must be ordered, non-empty, on char
    /// boundaries and tile `block_range` exactly - [`decorate_block`]'s output
    /// always does.
    ///
    /// # Panics
    ///
    /// Panics when the pieces do not exactly tile `block_range` or split a
    /// char, when `source` is not the block's slice (only its length is
    /// validated), or when `display_base` plus the block's display width
    /// exceeds `usize::MAX`. These are decoration or caller bugs, not user
    /// input, and a silently wrong map would corrupt every caret and hit test
    /// that consumes it.
    pub fn from_pieces(
        source: &str,
        block_range: Range<usize>,
        pieces: &[DecorationPiece],
        display_base: usize,
    ) -> Self {
        Self::from_pieces_owned(source.to_string(), block_range, pieces, display_base)
    }

    /// [`from_pieces`](Self::from_pieces) taking ownership of the block source.
    ///
    /// A caller that already holds the block's source `String` (layout slices
    /// it once per block) hands it over instead of copying it again.
    pub fn from_pieces_owned(
        source: String,
        block_range: Range<usize>,
        pieces: &[DecorationPiece],
        display_base: usize,
    ) -> Self {
        Self::from_fragment_owned(source, block_range, pieces, display_base, true)
    }

    /// Like [`Self::from_pieces_owned`] for a layout page. Only the last
    /// page owns the empty line after a terminal HTML break.
    pub fn from_fragment_owned(
        source: String,
        block_range: Range<usize>,
        pieces: &[DecorationPiece],
        display_base: usize,
        ends_block: bool,
    ) -> Self {
        let text = source.as_str();
        assert_eq!(
            text.len(),
            block_range.len(),
            "source must be the block slice for {block_range:?}"
        );
        // Every `\n` in a text/hidden/math piece can split it into one extra
        // entry; pre-sizing to the source's newline count avoids the growth
        // reallocation on ordinary inline-heavy paragraphs (widget source
        // newlines merely over-reserve by a slot).
        let newlines = text.bytes().filter(|&byte| byte == b'\n').count();
        let mut entries: Vec<DisplayEntry> =
            Vec::with_capacity(pieces.len().saturating_add(newlines));
        let mut display = display_base;
        let mut cursor = block_range.start;
        for piece in pieces {
            assert_eq!(
                piece.range.start, cursor,
                "decoration pieces must tile the block: gap/overlap at {:?}",
                piece.range
            );
            assert!(
                piece.range.start < piece.range.end,
                "empty decoration piece {:?}",
                piece.range
            );
            assert!(
                piece.range.end <= block_range.end,
                "decoration piece {:?} outside block {block_range:?}",
                piece.range
            );
            let local =
                (piece.range.start - block_range.start)..(piece.range.end - block_range.start);
            assert!(
                text.is_char_boundary(local.start) && text.is_char_boundary(local.end),
                "decoration piece {:?} splits a char",
                piece.range
            );
            match &piece.kind {
                PieceKind::MarkdownBreak { cell } => {
                    let end = checked_end(display, 1);
                    entries.push(DisplayEntry {
                        source: piece.range.clone(),
                        display: display..end,
                        kind: DisplayKind::MarkdownBreak { cell: *cell },
                    });
                    display = end;
                }
                PieceKind::Text { styles } if styles.contains(StyleSet::MATH) => push_split(
                    &mut entries,
                    &mut display,
                    text,
                    block_range.start,
                    local,
                    SplitKind::Math(*styles),
                ),
                PieceKind::Text { styles } => push_split(
                    &mut entries,
                    &mut display,
                    text,
                    block_range.start,
                    local,
                    SplitKind::Text(*styles),
                ),
                PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. } => push_split(
                    &mut entries,
                    &mut display,
                    text,
                    block_range.start,
                    local,
                    SplitKind::Hidden(match &piece.kind {
                        PieceKind::HiddenBlock { role } => Some(*role),
                        _ => None,
                    }),
                ),
                PieceKind::Widget { node, widget } => {
                    let end = checked_end(display, 1);
                    entries.push(DisplayEntry {
                        source: piece.range.clone(),
                        display: display..end,
                        kind: DisplayKind::Widget {
                            node: *node,
                            widget: widget.clone(),
                        },
                    });
                    display = end;
                }
            }
            cursor = piece.range.end;
        }
        assert_eq!(
            cursor, block_range.end,
            "decoration pieces must tile the block: stop at {cursor}"
        );
        let lines = build_lines(text, &block_range, display_base, &entries, ends_block);
        Self {
            source,
            block: block_range,
            display: display_base..display,
            entries,
            lines,
        }
    }

    /// The block's source text.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The block's source byte range.
    pub fn block(&self) -> Range<usize> {
        self.block.clone()
    }

    /// The block's absolute display range (UTF-16 code units).
    pub fn display(&self) -> Range<usize> {
        self.display.clone()
    }

    /// Number of display units the block occupies.
    pub fn display_len(&self) -> usize {
        self.display.end - self.display.start
    }

    /// Diagnostic heap accounting of the map's retained storage.
    ///
    /// Counts capacities, not lengths, and includes the boxed widget payloads
    /// (their `WidgetKind` and owned strings) behind the entries.
    pub fn memory_stats(&self) -> DisplayMapMemory {
        // Boxed payloads: widget strings and normalized math text.
        let widget_payload = self
            .entries
            .iter()
            .map(|entry| match &entry.kind {
                DisplayKind::Widget { widget, .. } => match widget.as_ref() {
                    WidgetKind::Image {
                        destination,
                        title,
                        alt,
                    } => {
                        std::mem::size_of::<WidgetKind>()
                            + destination.capacity()
                            + title.as_ref().map_or(0, |title| title.capacity())
                            + alt.capacity()
                    }
                    WidgetKind::Mermaid { diagram } => {
                        std::mem::size_of::<WidgetKind>()
                            + diagram.source.len()
                            + diagram
                                .nodes
                                .iter()
                                .map(|node| node.id.capacity() + node.label.capacity())
                                .sum::<usize>()
                            + diagram
                                .edges
                                .iter()
                                .map(|edge| edge.label.as_ref().map_or(0, |label| label.capacity()))
                                .sum::<usize>()
                    }
                },
                DisplayKind::Math { text, .. } => text.len(),
                _ => 0,
            })
            .sum();
        DisplayMapMemory {
            source: self.source.capacity(),
            entries: self.entries.capacity() * std::mem::size_of::<DisplayEntry>(),
            lines: self.lines.capacity() * std::mem::size_of::<DisplayLine>(),
            widget_payload,
        }
    }

    /// A callout title can follow any number of hidden quote markers.
    /// Keep indentation between markers, stopping at the first word.
    pub fn callout_kind(&self) -> Option<crate::CalloutKind> {
        self.entries
            .iter()
            .take_while(|entry| {
                entry.display.is_empty()
                    || self.source
                        [entry.source.start - self.block.start..entry.source.end - self.block.start]
                        .bytes()
                        .all(|b| matches!(b, b' ' | b'\t'))
            })
            .find_map(|entry| match entry.kind.block_marker() {
                Some(crate::BlockMarkerRole::Callout(kind)) => Some(kind),
                _ => None,
            })
    }

    /// The entries, in source and display order.
    pub fn entries(&self) -> &[DisplayEntry] {
        &self.entries
    }

    /// The lines, in source and display order.
    pub fn lines(&self) -> &[DisplayLine] {
        &self.lines
    }

    /// Display starts of every line, in order.
    ///
    /// A hidden line break gives two lines the same start; an offset at a line
    /// start belongs to the later line (the ropey rule).
    pub fn line_starts(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines.iter().map(|line| line.display.start)
    }

    /// Index of the entry containing source `offset` (the last entry for the
    /// block end), or `None` for an empty block.
    pub fn entry_at_source(&self, offset: usize) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let offset = offset.clamp(self.block.start, self.block.end);
        let idx = self
            .entries
            .partition_point(|entry| entry.source.start <= offset)
            .saturating_sub(1);
        Some(idx.min(self.entries.len() - 1))
    }

    /// Display offset of source `offset`.
    ///
    /// `affinity` only matters for a source position strictly inside a widget
    /// (which is not a caret position): `Before` snaps to the widget's display
    /// start, `After` to its end. Hidden source is zero width, so both
    /// affinities agree there. Offsets are clamped to the block; a byte that
    /// splits a char snaps down to the char start.
    pub fn source_to_display(&self, offset: usize, affinity: Affinity) -> usize {
        let offset = offset.clamp(self.block.start, self.block.end);
        if offset == self.block.end {
            return self.display.end;
        }
        let Some(idx) = self.entry_at_source(offset) else {
            return self.display.start;
        };
        let entry = &self.entries[idx];
        match &entry.kind {
            DisplayKind::Hidden(_) => entry.display.start,
            DisplayKind::Text { .. } | DisplayKind::LineBreak => {
                entry.display.start + self.utf16_prefix(entry, offset)
            }
            DisplayKind::MarkdownBreak { .. }
            | DisplayKind::Widget { .. }
            | DisplayKind::Math { .. } => {
                if offset <= entry.source.start {
                    entry.display.start
                } else if offset >= entry.source.end {
                    entry.display.end
                } else {
                    match affinity {
                        Affinity::Before => entry.display.start,
                        Affinity::After => entry.display.end,
                    }
                }
            }
        }
    }

    /// Source offset of display `offset`, taking the smallest preimage
    /// ([`Affinity::Before`]).
    ///
    /// Short for [`display_to_source_with`](Self::display_to_source_with).
    pub fn display_to_source(&self, offset: usize) -> usize {
        self.display_to_source_with(offset, Affinity::Before)
    }

    /// Source offset of display `offset` with an explicit affinity.
    ///
    /// A display offset inside a surrogate pair maps to the pair's start (the
    /// same rule as `TextBuffer::utf16_to_char`); a hidden run at `offset`
    /// gives its start for [`Affinity::Before`] and its end for
    /// [`Affinity::After`]; a widget boundary is unambiguous. Offsets are
    /// clamped to the block.
    pub fn display_to_source_with(&self, offset: usize, affinity: Affinity) -> usize {
        let offset = offset.clamp(self.display.start, self.display.end);
        if self.entries.is_empty() {
            return self.block.start;
        }
        // Strictly inside one entry: a text char prefix (or a CRLF half).
        let next = self
            .entries
            .partition_point(|entry| entry.display.end <= offset);
        if let Some(entry) = self.entries.get(next) {
            if entry.display.start < offset && offset < entry.display.end {
                // Math is atomic like a widget: an interior display offset
                // answers the entry's source start or end by affinity.
                if matches!(entry.kind, DisplayKind::Math { .. }) {
                    return match affinity {
                        Affinity::Before => entry.source.start,
                        Affinity::After => entry.source.end,
                    };
                }
                return self.source_at_prefix(entry, offset - entry.display.start);
            }
        }
        let first_start = self
            .entries
            .partition_point(|entry| entry.display.start < offset);
        let last_end = self
            .entries
            .partition_point(|entry| entry.display.end <= offset);
        let min = match self.entries.get(first_start) {
            Some(entry) if entry.display.start == offset => entry.source.start,
            // Nothing starts here: `offset` is the block display end.
            _ => self.entries.last().map_or(self.block.end, |e| e.source.end),
        };
        let max = match last_end
            .checked_sub(1)
            .and_then(|idx| self.entries.get(idx))
        {
            Some(entry) if entry.display.end == offset => entry.source.end,
            // Nothing ends here: `offset` is the block display start.
            _ => self
                .entries
                .first()
                .map_or(self.block.start, |e| e.source.start),
        };
        match affinity {
            Affinity::Before => min,
            Affinity::After => max,
        }
    }

    /// Display range of source `range`.
    ///
    /// The start takes the smallest preimage ([`Affinity::Before`]) and the
    /// end takes `end_affinity`: a selection end wants [`Affinity::After`] so
    /// hidden markers ending at the same display offset are included. The
    /// range must be ordered; its offsets are clamped to the block.
    pub fn source_range_to_display(
        &self,
        range: Range<usize>,
        end_affinity: Affinity,
    ) -> Range<usize> {
        self.source_to_display(range.start, Affinity::Before)
            ..self.source_to_display(range.end, end_affinity)
    }

    /// Source range of display `range`, with `end_affinity` for its end.
    ///
    /// The start takes the smallest preimage and the end `end_affinity`; use
    /// [`Affinity::After`] to include everything a display selection covers.
    /// The range must be ordered; its offsets are clamped to the block.
    pub fn display_range_to_source(
        &self,
        range: Range<usize>,
        end_affinity: Affinity,
    ) -> Range<usize> {
        self.display_to_source_with(range.start, Affinity::Before)
            ..self.display_to_source_with(range.end, end_affinity)
    }

    /// Whether display `offset` is a legal caret boundary.
    ///
    /// False inside a surrogate pair and between the `\r` and `\n` of a
    /// visible CRLF break; true everywhere else (including hidden runs, where
    /// the affinity, not the offset, decides which side the caret is on).
    /// Offsets are clamped to the block first.
    pub fn is_caret_position(&self, offset: usize) -> bool {
        let offset = offset.clamp(self.display.start, self.display.end);
        self.normalize_caret_position(offset) == offset
    }

    /// The nearest legal caret boundary at or before display `offset`.
    ///
    /// A mid-surrogate offset snaps to its pair start and a CRLF half to the
    /// break start; everything else is returned unchanged (see
    /// [`is_caret_position`]). Note that [`display_to_source_with`] is the raw
    /// mapping and can return a source position inside a break; normalize the
    /// display offset first when placing a caret.
    ///
    /// [`display_to_source_with`]: Self::display_to_source_with
    pub fn normalize_caret_position(&self, offset: usize) -> usize {
        let offset = offset.clamp(self.display.start, self.display.end);
        let pos = self
            .entries
            .partition_point(|entry| entry.display.end <= offset);
        let Some(entry) = self
            .entries
            .get(pos)
            .filter(|entry| entry.display.start < offset)
        else {
            return offset;
        };
        match &entry.kind {
            DisplayKind::Text { .. } => {
                if entry.display.len() == entry.source.len() {
                    return offset;
                }
                let target = offset - entry.display.start;
                let mut accumulated = 0usize;
                let mut pos = entry.source.start;
                while pos < entry.source.end {
                    let ch = self.char_at(pos).expect("entry ranges are in the block");
                    if accumulated + ch.len_utf16() > target {
                        return entry.display.start + accumulated;
                    }
                    accumulated += ch.len_utf16();
                    pos += ch.len_utf8();
                    if accumulated == target {
                        return offset;
                    }
                }
                offset
            }
            // A visible CRLF is two units; the unit between `\r` and `\n` is
            // not a caret position.
            DisplayKind::LineBreak if entry.display.end - entry.display.start > 1 => {
                entry.display.start
            }
            _ => offset,
        }
    }

    /// The display string a text layout consumes: visible source in order,
    /// one `U+FFFC` placeholder per widget, visible line breaks as their
    /// source bytes, and nothing for hidden source.
    ///
    /// Its UTF-16 length equals [`display_len`](Self::display_len), so layout
    /// offsets into it are display offsets.
    pub fn display_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            match &entry.kind {
                DisplayKind::Text { .. } => out.push_str(self.source_slice(&entry.source)),
                DisplayKind::Math { text, .. } => out.push_str(text),
                DisplayKind::Widget { .. } => out.push('\u{FFFC}'),
                DisplayKind::MarkdownBreak { .. } => out.push('\n'),
                DisplayKind::LineBreak => {
                    if !entry.display.is_empty() {
                        out.push_str(self.source_slice(&entry.source));
                    }
                }
                DisplayKind::Hidden(_) => {}
            }
        }
        out
    }

    /// Index of the line containing source `offset` (the last line starting at
    /// or before it), or `None` for an empty block.
    ///
    /// An offset at a line start belongs to the new line; a hidden break gives
    /// two lines one display start but distinct source starts, so source
    /// lookups stay unambiguous.
    pub fn line_of_source(&self, offset: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let offset = offset.clamp(self.block.start, self.block.end);
        Some(
            self.lines
                .partition_point(|line| line.source.start <= offset)
                .saturating_sub(1),
        )
    }

    /// Index of the line containing display `offset` (the last line starting
    /// at or before it), or `None` for an empty block.
    ///
    /// An offset at a line start belongs to the **last** line starting there,
    /// so when a hidden break makes two lines share a display start, the
    /// earlier (empty) line is only reachable through
    /// [`line_of_source`](Self::line_of_source), never through this lookup. A
    /// renderer doing caret up/down must know which side it wants.
    pub fn line_of_display(&self, offset: usize) -> Option<usize> {
        if self.lines.is_empty() {
            return None;
        }
        let offset = offset.clamp(self.display.start, self.display.end);
        Some(
            self.lines
                .partition_point(|line| line.display.start <= offset)
                .saturating_sub(1),
        )
    }

    /// UTF-16 length of the source prefix of `entry` up to `offset`, stopping
    /// at a char that `offset` splits.
    fn utf16_prefix(&self, entry: &DisplayEntry, offset: usize) -> usize {
        let target = offset.min(entry.source.end);
        if entry.display.len() == entry.source.len() {
            return target - entry.source.start;
        }
        let mut units = 0usize;
        let mut pos = entry.source.start;
        while pos < target {
            let ch = self.char_at(pos).expect("entry ranges are in the block");
            let len = ch.len_utf8();
            if pos + len > target {
                break;
            }
            units += ch.len_utf16();
            pos += len;
        }
        units.min(entry.display.end - entry.display.start)
    }

    /// Source byte offset of the char prefix that spans `units` UTF-16 units
    /// of `entry`; a target inside a surrogate pair maps to the pair start.
    fn source_at_prefix(&self, entry: &DisplayEntry, units: usize) -> usize {
        if entry.display.len() == entry.source.len() {
            return entry.source.start + units.min(entry.source.len());
        }
        let mut accumulated = 0usize;
        let mut pos = entry.source.start;
        while pos < entry.source.end {
            let ch = self.char_at(pos).expect("entry ranges are in the block");
            if accumulated + ch.len_utf16() > units {
                return pos;
            }
            accumulated += ch.len_utf16();
            pos += ch.len_utf8();
            if accumulated == units {
                return pos;
            }
        }
        entry.source.end
    }

    /// The char starting at absolute source `pos`.
    fn char_at(&self, pos: usize) -> Option<char> {
        self.source.get(pos - self.block.start..)?.chars().next()
    }

    /// The source text of an absolute byte `range`.
    fn source_slice(&self, range: &Range<usize>) -> &str {
        &self.source[range.start - self.block.start..range.end - self.block.start]
    }
}

/// What a run split out of a decoration piece is.
#[derive(Clone, Copy)]
enum SplitKind {
    Text(StyleSet),
    Hidden(Option<BlockMarkerRole>),
    /// Math content: rendered as normalized text, mapped atomically.
    Math(StyleSet),
}

/// Split one decoration piece at its `\n` bytes into display entries.
///
/// `local` is the piece range relative to the block source. A visible break is
/// a [`DisplayKind::LineBreak`] with the UTF-16 width of its source bytes (the
/// `\r` of a CRLF included when it is in this piece); a hidden break is one
/// with zero width.
fn push_split(
    entries: &mut Vec<DisplayEntry>,
    display: &mut usize,
    source: &str,
    block_start: usize,
    local: Range<usize>,
    kind: SplitKind,
) {
    if matches!(kind, SplitKind::Math(styles) if styles.contains(StyleSet::MATH_PANEL)) {
        push_run(entries, display, source, block_start, local, kind);
        return;
    }
    let mut run_start = local.start;
    let slice = &source[local.clone()];
    let mut search = 0usize;
    while let Some(found) = slice[search..].find('\n') {
        let offset = search + found;
        let at = local.start + offset;
        let mut break_start = at;
        if break_start > run_start && source.as_bytes()[at - 1] == b'\r' {
            break_start -= 1;
        }
        if run_start < break_start {
            push_run(
                entries,
                display,
                source,
                block_start,
                run_start..break_start,
                kind,
            );
        }
        let break_end = at + 1;
        let width = match kind {
            SplitKind::Text(_) | SplitKind::Math(_) => utf16_len(&source[break_start..break_end]),
            SplitKind::Hidden(_) => 0,
        };
        let end = checked_end(*display, width);
        entries.push(DisplayEntry {
            source: block_start + break_start..block_start + break_end,
            display: *display..end,
            kind: DisplayKind::LineBreak,
        });
        *display = end;
        run_start = break_end;
        search = offset + 1;
    }
    if run_start < local.end {
        push_run(
            entries,
            display,
            source,
            block_start,
            run_start..local.end,
            kind,
        );
    }
}

/// Push one non-break run with its display width.
fn push_run(
    entries: &mut Vec<DisplayEntry>,
    display: &mut usize,
    source: &str,
    block_start: usize,
    local: Range<usize>,
    kind: SplitKind,
) {
    let slice = &source[local.clone()];
    let (width, kind) = match kind {
        SplitKind::Text(styles) => (utf16_len(slice), DisplayKind::Text { styles }),
        SplitKind::Hidden(role) => (0, DisplayKind::Hidden(role)),
        SplitKind::Math(styles) => {
            let text = normalize_latex(slice);
            let width = utf16_len(&text);
            (
                width,
                DisplayKind::Math {
                    styles,
                    text: text.into(),
                },
            )
        }
    };
    let end = checked_end(*display, width);
    entries.push(DisplayEntry {
        source: block_start + local.start..block_start + local.end,
        display: *display..end,
        kind,
    });
    *display = end;
}

/// `start + width`, panicking with the cause when the display offset would
/// exceed `usize::MAX`.
///
/// Display offsets are accumulated from `display_base`; a base near
/// `usize::MAX` must fail at construction instead of wrapping into an inverted
/// range that panics later in a getter.
fn checked_end(start: usize, width: usize) -> usize {
    start
        .checked_add(width)
        .unwrap_or_else(|| panic!("display offset overflow: {start} + {width} exceeds usize::MAX"))
}

/// Number of UTF-16 code units in `text`.
fn utf16_len(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.chars().map(char::len_utf16).sum()
}

/// Build the line table from the entries.
///
/// Every [`DisplayKind::LineBreak`] entry ends a line; everything else is
/// appended to the current one (a widget is never split). The `\r` of a CRLF
/// is pulled out of the line content when it lives in the previous entry, but
/// only for a bare `\n` break: a break entry that already owns a `\r` (its
/// source is `\r\n`) must not retract a lone `\r` before it - that `\r` is
/// content (`TextBuffer` strips exactly one trailing `\r`).
fn build_lines(
    source: &str,
    block_range: &Range<usize>,
    display_base: usize,
    entries: &[DisplayEntry],
    ends_block: bool,
) -> Vec<DisplayLine> {
    let block_start = block_range.start;
    let ends_line = |e: &DisplayEntry| {
        matches!(
            e.kind,
            DisplayKind::LineBreak | DisplayKind::MarkdownBreak { cell: false }
        )
    };
    let trailing_tag = ends_block && source.ends_with('>') && entries.last().is_some_and(ends_line);
    let line_count = entries.iter().filter(|entry| ends_line(entry)).count()
        + usize::from(trailing_tag || entries.last().is_some_and(|entry| !ends_line(entry)));
    let mut lines = Vec::with_capacity(line_count);
    let mut line_source = block_start;
    let mut line_display = display_base;
    // Last source byte appended to the current line: (position, display
    // width, retractable). Widgets are atomic, so their bytes never retract.
    let mut last_byte: Option<(usize, usize, bool)> = None;

    for entry in entries {
        if ends_line(entry) {
            let mut content_source = entry.source.start;
            let mut content_display = entry.display.start;
            // A bare `\n` entry is the only one whose preceding `\r` can still
            // be in the previous entry; when the entry is `\r\n` it owns its
            // own CR and any earlier CR is a lone one (content, not break).
            if entry.source.end - entry.source.start == 1 {
                if let Some((pos, width, retractable)) = last_byte {
                    if retractable
                        && pos + 1 == entry.source.start
                        && source.as_bytes()[pos - block_start] == b'\r'
                    {
                        content_source = pos;
                        content_display -= width;
                    }
                }
            }
            let break_kind = if matches!(entry.kind, DisplayKind::MarkdownBreak { .. }) {
                LineBreak::Markdown
            } else if source[content_source - block_start..entry.source.end - block_start]
                .ends_with("\r\n")
            {
                LineBreak::CrLf
            } else {
                LineBreak::Lf
            };
            lines.push(DisplayLine {
                source: line_source..entry.source.end,
                display: line_display..entry.display.end,
                content_source: line_source..content_source,
                content_display: line_display..content_display,
                break_kind,
            });
            line_source = entry.source.end;
            line_display = entry.display.end;
            last_byte = None;
        } else {
            let pos = entry.source.end - 1;
            let (width, retractable) = match entry.kind {
                // Only a trailing ASCII `\r` is ever retracted, and it is one
                // UTF-16 unit in visible text and zero in hidden text.
                DisplayKind::Text { .. } => (1, true),
                DisplayKind::Hidden(_) => (0, true),
                // A math entry's display width is the normalized text's, not
                // its last source byte's, so it never retracts a `\r`.
                DisplayKind::MarkdownBreak { .. }
                | DisplayKind::Widget { .. }
                | DisplayKind::Math { .. } => (0, false),
                DisplayKind::LineBreak => unreachable!("handled above"),
            };
            last_byte = Some((pos, width, retractable));
        }
    }

    // A bare tag at the end of a paragraph has no following physical
    // line in the source buffer. Give its empty continuation a caret row.
    if line_source < block_range.end || trailing_tag {
        let display_end = entries
            .last()
            .map_or(line_display, |entry| entry.display.end);
        lines.push(DisplayLine {
            source: line_source..block_range.end,
            display: line_display..display_end,
            content_source: line_source..block_range.end,
            content_display: line_display..display_end,
            break_kind: LineBreak::None,
        });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoration::decorate;
    use crate::inline::parse_inline_tree_in_block;
    use crate::rng::SplitMix64;

    /// Decoration pieces of a single block starting at byte 0.
    fn pieces(source: &str, caret: Option<usize>) -> Vec<DecorationPiece> {
        let parse = parse_inline_tree_in_block(source, 0);
        decorate(&parse, 0..source.len(), caret)
    }

    /// Display map of a single block at display base 0.
    fn map(source: &str) -> DisplayMap {
        DisplayMap::from_pieces(source, 0..source.len(), &pieces(source, None), 0)
    }

    /// Display map of a single block with a caret and an explicit base.
    fn map_with(source: &str, caret: Option<usize>, base: usize) -> DisplayMap {
        DisplayMap::from_pieces(source, 0..source.len(), &pieces(source, caret), base)
    }

    fn entry_kinds(map: &DisplayMap, wanted: fn(&DisplayKind) -> bool) -> Vec<&DisplayEntry> {
        map.entries()
            .iter()
            .filter(|entry| wanted(&entry.kind))
            .collect()
    }

    /// I1/I2: entries are ordered, non-empty in source, on char boundaries,
    /// tile the block in both coordinate systems, and have the documented
    /// widths.
    fn assert_tiling(source: &str, map: &DisplayMap) {
        let block = map.block();
        let mut src = block.start;
        let mut disp = map.display().start;
        for entry in map.entries() {
            assert_eq!(entry.source.start, src, "source gap/overlap in {source:?}");
            assert!(entry.source.start < entry.source.end, "empty source entry");
            assert!(entry.source.end <= block.end, "entry outside block");
            assert!(
                source.is_char_boundary(entry.source.start)
                    && source.is_char_boundary(entry.source.end),
                "entry {:?} splits a char of {source:?}",
                entry.source
            );
            assert_eq!(entry.display.start, disp, "display gap/overlap");
            assert!(entry.display.start <= entry.display.end);
            let width = entry.display.end - entry.display.start;
            match &entry.kind {
                DisplayKind::Text { .. } => assert_eq!(
                    width,
                    utf16_len(&source[entry.source.clone()]),
                    "text entry {:?} width",
                    entry.source
                ),
                DisplayKind::Math { text, .. } => assert_eq!(
                    width,
                    utf16_len(text),
                    "math entry {:?} width",
                    entry.source
                ),
                DisplayKind::Hidden(_) => assert_eq!(width, 0, "hidden entry is not zero width"),
                DisplayKind::MarkdownBreak { .. } | DisplayKind::Widget { .. } => {
                    assert_eq!(width, 1, "object is not one unit")
                }
                DisplayKind::LineBreak => {
                    assert!(
                        source[entry.source.clone()].ends_with('\n'),
                        "break entry {:?} does not end in a newline",
                        entry.source
                    );
                    assert!(
                        width == 0 || width == utf16_len(&source[entry.source.clone()]),
                        "break entry {:?} width {width}",
                        entry.source
                    );
                }
            }
            src = entry.source.end;
            disp = entry.display.end;
        }
        assert_eq!(src, block.end, "entries stop at {src} in {source:?}");
        assert_eq!(disp, map.display().end, "display tiling");
    }

    /// I3: lines tile the block, content is nested, breaks match their source.
    fn assert_lines(source: &str, map: &DisplayMap) {
        let block = map.block();
        let mut src = block.start;
        let mut disp = map.display().start;
        for (i, line) in map.lines().iter().enumerate() {
            assert_eq!(
                line.source.start, src,
                "line {i} source start in {source:?}"
            );
            assert_eq!(line.display.start, disp, "line {i} display start");
            assert!(line.source.start < line.source.end, "empty line {i}");
            assert_eq!(line.content_source.start, line.source.start);
            assert!(line.content_source.end <= line.source.end);
            assert_eq!(line.content_display.start, line.display.start);
            assert!(line.content_display.end <= line.display.end);
            let break_source = &source[line.content_source.end..line.source.end];
            match line.break_kind {
                LineBreak::None => {
                    assert_eq!(i, map.lines().len() - 1, "only the last line has no break");
                    assert!(break_source.is_empty());
                    assert_eq!(line.content_source, line.source);
                    assert_eq!(line.content_display, line.display);
                }
                LineBreak::Lf => assert_eq!(break_source, "\n", "line {i}"),
                LineBreak::Markdown => assert!(!break_source.is_empty(), "line {i}"),
                LineBreak::CrLf => assert_eq!(break_source, "\r\n", "line {i}"),
            }
            src = line.source.end;
            disp = line.display.end;
        }
        assert_eq!(src, block.end, "lines stop at {src} in {source:?}");
        assert_eq!(disp, map.display().end, "line display tiling");
        // No line boundary strictly inside a widget.
        for entry in map.entries() {
            if !matches!(entry.kind, DisplayKind::Widget { .. }) {
                continue;
            }
            for line in map.lines() {
                assert!(
                    !(entry.source.start < line.source.start
                        && line.source.start < entry.source.end),
                    "line boundary inside widget {:?}",
                    entry.source
                );
            }
        }
    }

    /// I4-I6: monotone, clamped, and forward/inverse agree at every position.
    fn assert_mapping(source: &str, map: &DisplayMap) {
        let block = map.block();
        let mut offsets: Vec<usize> = source[block.clone()]
            .char_indices()
            .map(|(offset, _)| block.start + offset)
            .collect();
        offsets.push(block.end);

        let mut previous = map.display().start;
        for &x in &offsets {
            let before = map.source_to_display(x, Affinity::Before);
            let after = map.source_to_display(x, Affinity::After);
            assert!(before <= after, "affinity order at source {x}");
            assert!(
                before >= previous,
                "not monotone at source {x} of {source:?}"
            );
            previous = before;
            assert!((map.display().start..=map.display().end).contains(&before));

            let inv_before = map.display_to_source_with(before, Affinity::Before);
            let inv_after = map.display_to_source_with(before, Affinity::After);
            assert!(
                source.is_char_boundary(inv_before) && source.is_char_boundary(inv_after),
                "inverse left a char boundary at source {x} of {source:?}"
            );
            let Some(entry) = map.entry_at_source(x).map(|i| &map.entries()[i]) else {
                // Empty block: only the block position exists.
                assert_eq!(x, block.end);
                assert_eq!((inv_before, inv_after), (block.start, block.start));
                continue;
            };
            let at_boundary = entry.source.start == x || entry.source.end == x;
            let widget_inside = matches!(
                entry.kind,
                DisplayKind::Widget { .. } | DisplayKind::Math { .. }
            ) && !at_boundary;
            if widget_inside {
                assert_eq!(before, entry.display.start);
                assert_eq!(after, entry.display.end);
            } else {
                assert!(
                    inv_before <= x && x <= inv_after,
                    "source {x} not inside its preimage [{inv_before}, {inv_after}] of {source:?}"
                );
                // A position strictly inside a zero-width run (hidden source,
                // hidden line breaks) is neither the run start nor its end;
                // both ends round trip.
                let previous_hidden = x > block.start
                    && map
                        .entry_at_source(x - 1)
                        .is_some_and(|i| map.entries()[i].display.is_empty());
                let next_hidden = entry.display.is_empty();
                let seek_round_trip = if next_hidden {
                    !previous_hidden && at_boundary
                } else {
                    true
                };
                if seek_round_trip {
                    assert!(
                        inv_before == x || inv_after == x,
                        "source {x} does not round trip in {source:?}"
                    );
                }
            }
        }

        for d in map.display() {
            let before = map.display_to_source_with(d, Affinity::Before);
            let after = map.display_to_source_with(d, Affinity::After);
            assert!(before <= after, "preimage order at display {d}");
            let interior_math = map.entries().iter().find(|entry| {
                entry.display.start < d
                    && d < entry.display.end
                    && matches!(entry.kind, DisplayKind::Math { .. })
            });
            if let Some(entry) = interior_math {
                // Atomic like a widget, but several units wide: the two
                // affinities are the entry's source ends and map forward to
                // its display ends.
                assert_eq!((before, after), (entry.source.start, entry.source.end));
                assert_eq!(
                    map.source_to_display(before, Affinity::Before),
                    entry.display.start
                );
                assert_eq!(
                    map.source_to_display(after, Affinity::After),
                    entry.display.end
                );
                continue;
            }
            let expected = mid_surrogate(map, d);
            let forward_before = map.source_to_display(before, Affinity::Before);
            let forward_after = map.source_to_display(after, Affinity::After);
            match expected {
                Some(pair_start) => {
                    assert_eq!(forward_before, pair_start, "surrogate clamp at {d}");
                    assert_eq!(forward_after, pair_start, "surrogate clamp at {d}");
                }
                None => {
                    assert_eq!(forward_before, d, "display {d} does not round trip");
                    assert_eq!(forward_after, d, "display {d} does not round trip");
                }
            }
        }
    }

    /// The display offset of the pair start when `d` falls inside a surrogate
    /// pair (two UTF-16 units of one source char).
    fn mid_surrogate(map: &DisplayMap, d: usize) -> Option<usize> {
        for entry in map.entries() {
            if !(entry.display.start < d && d < entry.display.end) {
                continue;
            }
            if !matches!(
                entry.kind,
                DisplayKind::Text { .. } | DisplayKind::LineBreak
            ) {
                continue;
            }
            let target = d - entry.display.start;
            let mut accumulated = 0usize;
            let mut pos = entry.source.start;
            while pos < entry.source.end {
                let ch = map.char_at(pos)?;
                if accumulated + ch.len_utf16() > target {
                    return Some(entry.display.start + accumulated);
                }
                accumulated += ch.len_utf16();
                pos += ch.len_utf8();
                if accumulated == target {
                    return None;
                }
            }
        }
        None
    }

    /// Everything at once, for one block.
    fn check_block(source: &str, map: &DisplayMap) {
        assert_tiling(source, map);
        assert_lines(source, map);
        assert_mapping(source, map);
    }

    #[test]
    fn entries_tile_source_and_display() {
        let sources = [
            "plain text",
            "*em* **strong** `code` ~~gone~~",
            "[link](dest \"title\") and ![img](i.png)",
            "> quoted *em*\n> second `code`\n",
            "- item **strong**\n- [x] task\n",
            "# heading #\n\n---\n\n| a | b |\n|---|---|\n| `x|y` | *z* |\n",
            "a\r\nb\r\nc",
            "é中🙂 *ém* [é](中 \"🙂\")\r\n",
            "",
        ];
        for source in sources {
            for caret in [None, Some(0), Some(source.len())] {
                let map = map_with(source, caret, 7);
                check_block(source, &map);
                assert_eq!(map.block(), 0..source.len());
            }
        }
    }

    #[test]
    fn text_width_is_utf16() {
        let source = "é中🙂x";
        let map = map(source);
        assert_eq!(map.display_len(), 1 + 1 + 2 + 1);
        assert_eq!(map.display(), 0..5);
        for (offset, _) in source.char_indices() {
            assert_eq!(
                map.source_to_display(offset, Affinity::Before),
                utf16_len(&source[..offset])
            );
        }
        assert_eq!(map.source_to_display(source.len(), Affinity::Before), 5);
    }

    #[test]
    fn hidden_is_zero_width() {
        let source = "a *em* b";
        let map = map(source);
        assert_eq!(map.display_len(), 6, "display is \"a em b\"");
        let hidden = entry_kinds(&map, |kind| matches!(kind, DisplayKind::Hidden(_)));
        assert_eq!(hidden.len(), 2, "{:?}", map.entries());
        for entry in hidden {
            assert_eq!(entry.display.start, entry.display.end);
        }
        assert_eq!(map.source_to_display(2, Affinity::Before), 2);
        assert_eq!(map.source_to_display(3, Affinity::After), 2);
        assert_eq!(map.source_to_display(5, Affinity::Before), 4);
        assert_eq!(map.source_to_display(source.len(), Affinity::Before), 6);
    }

    #[test]
    fn widget_is_one_unit_and_atomic() {
        let source = "x ![alt\ntext](i.png) y";
        let map = map(source);
        let widgets = entry_kinds(&map, |kind| matches!(kind, DisplayKind::Widget { .. }));
        assert_eq!(widgets.len(), 1, "{:?}", map.entries());
        let widget = widgets[0];
        assert_eq!(widget.display.end - widget.display.start, 1);
        assert!(
            source[widget.source.clone()].contains('\n'),
            "the image source spans a line"
        );
        // One line: the widget's newline never splits.
        assert_eq!(map.lines().len(), 1, "{:?}", map.lines());
        // Constant over the widget source, one unit at its end.
        for offset in widget.source.clone() {
            assert_eq!(
                map.source_to_display(offset, Affinity::Before),
                widget.display.start
            );
        }
        assert_eq!(
            map.source_to_display(widget.source.end, Affinity::Before),
            widget.display.end
        );
        // The inverse never lands strictly inside the widget.
        for d in map.display() {
            let s = map.display_to_source(d);
            assert!(
                !(widget.source.start < s && s < widget.source.end),
                "display {d} mapped inside the widget to {s}"
            );
        }
    }

    #[test]
    fn math_renders_normalized_text_and_maps_atomically() {
        let source = "a $x^2$ b";
        let map = map(source);
        assert_tiling(source, &map);
        assert_lines(source, &map);
        assert_mapping(source, &map);
        assert_eq!(map.display_text(), "a x² b");
        let math = entry_kinds(&map, |kind| matches!(kind, DisplayKind::Math { .. }));
        assert_eq!(math.len(), 1, "{:?}", map.entries());
        let entry = math[0];
        // The `$` delimiters are hidden markers; the entry is the expression.
        assert_eq!(entry.source, 3..6);
        assert_eq!(
            entry.display.end - entry.display.start,
            "x²".encode_utf16().count()
        );
        // Atomic mapping: an interior source offset snaps to the entry ends.
        assert_eq!(
            map.source_to_display(4, Affinity::Before),
            entry.display.start
        );
        assert_eq!(map.source_to_display(4, Affinity::After), entry.display.end);
        assert_eq!(
            map.display_to_source(entry.display.start + 1),
            entry.source.start
        );
        assert_eq!(
            map.display_to_source_with(entry.display.start + 1, Affinity::After),
            entry.source.end
        );
    }

    #[test]
    fn math_memory_is_accounted_with_the_payloads() {
        let map = map("$\\frac{a}{b}$");
        let stats = map.memory_stats();
        assert!(
            stats.widget_payload >= "(a)⁄(b)".len(),
            "{stats:?}: the normalized text is retained"
        );
    }

    #[test]
    fn affinity_inside_hidden_run() {
        let source = "*em*";
        let map = map(source);
        assert_eq!(map.display_len(), 2);
        // The leading hidden run is [0, 1) at display 0.
        assert_eq!(map.display_to_source_with(0, Affinity::Before), 0);
        assert_eq!(map.display_to_source_with(0, Affinity::After), 1);
        // The trailing hidden run is [3, 4) at display 2.
        assert_eq!(map.display_to_source_with(2, Affinity::Before), 3);
        assert_eq!(map.display_to_source_with(2, Affinity::After), 4);
        // Default affinity is Before.
        assert_eq!(map.display_to_source(0), 0);
        // Both affinities produce the same display offset at a hidden
        // boundary, with distinct source positions behind it.
        for affinity in [Affinity::Before, Affinity::After] {
            assert_eq!(map.source_to_display(0, affinity), 0);
            assert_eq!(map.source_to_display(1, affinity), 0);
            assert_eq!(map.source_to_display(3, affinity), 2);
            assert_eq!(map.source_to_display(4, affinity), 2);
        }
    }

    #[test]
    fn mid_surrogate_clamps() {
        let source = "a🙂b";
        let map = map(source);
        assert_eq!(map.source_to_display(1, Affinity::Before), 1);
        assert_eq!(map.source_to_display(5, Affinity::Before), 3);
        // Display 2 is the second unit of the pair: both affinities clamp to
        // the pair start (source byte 1), never a byte inside the char.
        assert_eq!(map.display_to_source(2), 1);
        assert_eq!(map.display_to_source_with(2, Affinity::After), 1);
        assert_eq!(map.display_to_source(1), 1);
        assert_eq!(map.display_to_source(3), 5);
    }

    #[test]
    fn range_mapping_uses_the_end_affinity() {
        let widget = map("x![a](i)y");
        // Widget 1..8 occupies display 1..2.
        assert_eq!(widget.source_range_to_display(0..5, Affinity::Before), 0..1);
        assert_eq!(widget.source_range_to_display(0..5, Affinity::After), 0..2);
        assert_eq!(widget.source_range_to_display(0..9, Affinity::Before), 0..3);

        let emphasis = map("*em*");
        // The trailing hidden run is [3, 4) at display 2.
        assert_eq!(
            emphasis.display_range_to_source(2..2, Affinity::Before),
            3..3
        );
        assert_eq!(
            emphasis.display_range_to_source(2..2, Affinity::After),
            3..4
        );
        assert_eq!(
            emphasis.display_range_to_source(0..2, Affinity::Before),
            0..3
        );
        assert_eq!(
            emphasis.display_range_to_source(0..2, Affinity::After),
            0..4
        );
    }

    #[test]
    fn caret_positions_skip_surrogates_and_crlf_halves() {
        let mixed = map("a🙂\r\nb");
        assert!(mixed.is_caret_position(0));
        assert!(mixed.is_caret_position(1));
        assert!(!mixed.is_caret_position(2), "mid surrogate");
        assert_eq!(mixed.normalize_caret_position(2), 1);
        assert!(mixed.is_caret_position(3));
        assert!(!mixed.is_caret_position(4), "between \\r and \\n");
        assert_eq!(mixed.normalize_caret_position(4), 3);
        assert!(mixed.is_caret_position(5));
        assert!(mixed.is_caret_position(mixed.display().end));
        // Hidden runs have no illegal offsets: the affinity decides the side.
        let hidden = map("*em*");
        for d in hidden.display() {
            assert!(hidden.is_caret_position(d));
        }
    }

    #[test]
    fn display_text_is_the_layout_string() {
        assert_eq!(map("*em*").display_text(), "em");
        assert_eq!(map("a\r\nb").display_text(), "a\r\nb");
        assert_eq!(map("x![alt](i)y").display_text(), "x\u{FFFC}y");
        for source in ["a *em* b", "![a\nb](i)", "x\r\ny", "🙂é中", ""] {
            let map = map(source);
            assert_eq!(
                map.display_text().encode_utf16().count(),
                map.display_len(),
                "{source:?}"
            );
        }
    }

    #[test]
    #[should_panic(expected = "display offset overflow")]
    fn display_base_overflow_is_rejected() {
        let pieces = pieces("ab", None);
        let _ = DisplayMap::from_pieces("ab", 0..2, &pieces, usize::MAX);
    }

    #[test]
    fn display_base_at_the_limit_is_exact() {
        let pieces = pieces("ab", None);
        let base = usize::MAX - 2;
        let map = DisplayMap::from_pieces("ab", 0..2, &pieces, base);
        assert_eq!(map.display(), base..usize::MAX);
        assert_eq!(map.display_len(), 2);
        assert_eq!(map.source_to_display(2, Affinity::Before), usize::MAX);
        assert_eq!(map.display_to_source(usize::MAX), 2);
        // Out-of-range display offsets clamp to the block start.
        assert_eq!(map.display_to_source(0), 0);
    }

    #[test]
    #[should_panic(expected = "decoration pieces must tile")]
    fn pieces_that_do_not_tile_are_rejected() {
        let pieces = pieces("ab", None);
        let _ = DisplayMap::from_pieces("ab", 0..2, &pieces[1..], 0);
    }

    #[test]
    #[should_panic(expected = "splits a char")]
    fn a_piece_splitting_a_char_is_rejected() {
        let pieces = vec![DecorationPiece {
            range: 0..1,
            kind: PieceKind::Text {
                styles: StyleSet::EMPTY,
            },
        }];
        let _ = DisplayMap::from_pieces("é", 0..2, &pieces, 0);
    }

    #[test]
    fn lines_cover_block() {
        let cases: &[(&str, usize)] = &[
            ("a\r\nb", 2),
            ("a\n", 1),
            ("a\n\nb", 3),
            ("\r\n", 1),
            ("a\r", 1),
            // A lone CR before a CRLF is content, not part of the break.
            ("\r\r\n", 1),
            ("a\r\r\nb", 2),
            ("x\r\r\ny\r\n", 2),
            ("", 0),
            ("*a*\n", 1),
        ];
        for &(source, expected) in cases {
            let map = map(source);
            assert_eq!(map.lines().len(), expected, "{source:?}");
            assert_lines(source, &map);
            assert_eq!(
                map.line_starts().collect::<Vec<_>>(),
                map.lines()
                    .iter()
                    .map(|line| line.display.start)
                    .collect::<Vec<_>>()
            );
        }

        // The content ranges are exactly TextBuffer's lines: it strips one
        // trailing `\r`, so a second `\r` stays content.
        for source in ["\r\r\n", "a\r\r\nb", "x\r\r\ny\r\n"] {
            let index = BlockIndex::new(source);
            let buffer = index.text_buffer();
            let map = DisplayMap::build(&index, 0, Reveal::NONE);
            let phantom = usize::from(source.ends_with('\n'));
            assert_eq!(
                map.lines().len(),
                buffer.len_lines() - phantom,
                "{source:?}"
            );
            for (i, line) in map.lines().iter().enumerate() {
                assert_eq!(
                    &source[line.content_source.clone()],
                    buffer.line(i).unwrap(),
                    "{source:?} line {i}"
                );
            }
        }

        let map = map("a\r\nb");
        assert_eq!(map.lines()[0].break_kind, LineBreak::CrLf);
        assert_eq!(map.lines()[0].content_source, 0..1);
        assert_eq!(map.lines()[1].break_kind, LineBreak::None);

        // A definition block is fully hidden but still has its line.
        let index = BlockIndex::new("[x]: /u\n\npara\n");
        let definition = DisplayMap::build(&index, 0, Reveal::NONE);
        assert_eq!(definition.lines().len(), 1);
        assert_eq!(definition.display_len(), 0);
        assert_eq!(definition.lines()[0].break_kind, LineBreak::Lf);
        assert_eq!(definition.lines()[0].content_display, 0..0);
    }

    #[test]
    fn widget_owning_the_cr_keeps_its_bytes_as_content() {
        // A widget is atomic: when it owns the `\r` of what looks like a CRLF,
        // the following `\n` is an LF break and the widget's bytes stay
        // content. `decorate_block` never produces this (image ranges end at
        // `)`/`]`), but `from_pieces` accepts any tiling and the line table
        // stays consistent with widget atomicity instead of splitting it.
        let pieces = vec![
            DecorationPiece {
                range: 0..1,
                kind: PieceKind::Text {
                    styles: StyleSet::EMPTY,
                },
            },
            DecorationPiece {
                range: 1..2,
                kind: PieceKind::Widget {
                    node: 0,
                    widget: Box::new(WidgetKind::Image {
                        destination: "i".into(),
                        title: None,
                        alt: "a".into(),
                    }),
                },
            },
            DecorationPiece {
                range: 2..3,
                kind: PieceKind::Text {
                    styles: StyleSet::EMPTY,
                },
            },
        ];
        let map = DisplayMap::from_pieces("x\r\n", 0..3, &pieces, 0);
        let line = &map.lines()[0];
        assert_eq!(line.source, 0..3);
        assert_eq!(line.content_source, 0..2, "the widget's CR is content");
        assert_eq!(line.break_kind, LineBreak::Lf, "the break is the bare LF");
    }

    #[test]
    fn line_of_source_matches_buffer_lines() {
        let doc = "first *em* line\r\nsecond [link](u) line\n\n> quote `code`\n\n- item **b**\n";
        let index = BlockIndex::new(doc);
        let buffer = index.text_buffer();
        let mut checked = 0usize;
        for block in 0..index.blocks().len() {
            let range = index.block_byte_range(block).expect("block");
            let map = DisplayMap::build(&index, block, Reveal::NONE);
            if map.entries().iter().any(|entry| {
                matches!(entry.kind, DisplayKind::Widget { .. })
                    && doc[entry.source.clone()].contains('\n')
            }) {
                continue;
            }
            let first = buffer.char_to_line(buffer.byte_to_char(range.start));
            for (offset, _) in doc[range.clone()].char_indices() {
                let x = range.start + offset;
                let expected = buffer.char_to_line(buffer.byte_to_char(x)) - first;
                assert_eq!(
                    map.line_of_source(x),
                    Some(expected),
                    "offset {x} in {doc:?}"
                );
                checked += 1;
            }
            assert_eq!(
                map.line_of_source(range.end),
                Some(map.lines().len() - 1),
                "block end belongs to the last line"
            );
            for d in map.display() {
                let expected = map
                    .lines()
                    .iter()
                    .rposition(|line| line.display.start <= d)
                    .expect("non-empty");
                assert_eq!(map.line_of_display(d), Some(expected));
            }
        }
        assert!(checked > 50, "too few positions checked ({checked})");
    }

    #[test]
    fn base_only_shifts_display() {
        let source = "a *em* [x](u) 🙂\n- item\n";
        let local = map_with(source, None, 0);
        let shifted = map_with(source, None, 100);
        assert_eq!(shifted.display(), 100..100 + local.display_len());
        assert_eq!(local.entries().len(), shifted.entries().len());
        for (l, s) in local.entries().iter().zip(shifted.entries()) {
            assert_eq!(l.source, s.source);
            assert_eq!(l.kind, s.kind);
            assert_eq!(s.display.start, l.display.start + 100);
            assert_eq!(s.display.end, l.display.end + 100);
        }
        assert_eq!(local.lines().len(), shifted.lines().len());
        for (l, s) in local.lines().iter().zip(shifted.lines()) {
            assert_eq!(l.source, s.source);
            assert_eq!(l.content_source, s.content_source);
            assert_eq!(l.break_kind, s.break_kind);
            assert_eq!(s.display.start, l.display.start + 100);
            assert_eq!(s.content_display.start, l.content_display.start + 100);
        }
        for d in local.display() {
            assert_eq!(
                local.display_to_source(d),
                shifted.display_to_source(d + 100)
            );
        }
    }

    #[test]
    fn reveal_changes_widths_not_boundaries() {
        // Single constructs keep the decoration piece ranges stable across
        // carets (an image is the documented exception: outside the caret it
        // is one widget, inside it is re-partitioned source).
        let cases: &[(&str, &[usize])] = &[
            ("*em*", &[0, 1, 2, 3, 4]),
            ("a **strong** b", &[0, 2, 5, 10, 14]),
            ("[link](dest) tail", &[0, 3, 6, 11, 13, 15]),
            ("`code` and ~~gone~~", &[0, 3, 6, 12, 15, 18]),
        ];
        for &(source, carets) in cases {
            let none = map_with(source, None, 0);
            let none_ranges: Vec<Range<usize>> = none
                .entries()
                .iter()
                .map(|entry| entry.source.clone())
                .collect();
            let mut widths = std::collections::BTreeSet::new();
            widths.insert(none.display_len());
            for &caret in carets {
                let revealed = map_with(source, Some(caret), 0);
                let ranges: Vec<Range<usize>> = revealed
                    .entries()
                    .iter()
                    .map(|entry| entry.source.clone())
                    .collect();
                assert_eq!(ranges, none_ranges, "{source:?} caret {caret}");
                widths.insert(revealed.display_len());
                check_block(source, &revealed);
            }
            assert!(
                widths.len() > 1,
                "{source:?}: reveal never changed a width; the test is vacuous ({widths:?})"
            );
            assert!(widths.contains(&none.display_len()));
        }
    }

    /// One construct-heavy document with definitions, containers, images,
    /// CRLF, lone CR, tabs and astral text.
    fn generate_document(rng: &mut SplitMix64) -> String {
        const LABELS: &[&str] = &["ref", "img", "a b", "Σ"];
        let mut doc = String::new();
        for _ in 0..2 + rng.below(8) {
            let label = LABELS[rng.below(LABELS.len())];
            match rng.below(15) {
                0 => doc.push_str(&format!("[{label}]: /url{}\n\n", rng.below(3))),
                1 => doc.push_str(&format!(
                    "[{label}]: /pic{}.png \"title\"\n\n",
                    rng.below(3)
                )),
                2 => doc.push_str("para *em* **strong** `code` and plain text\n\n"),
                3 => doc.push_str(&format!(
                    "[text][{label}] and [{label}] and ![{label}][]\n\n"
                )),
                4 => doc.push_str(&format!("![alt *em*](img{}.png \"t\")\n\n", rng.below(3))),
                5 => doc.push_str("> quoted *em* and `code`\n\n"),
                6 => doc.push_str("- item **strong** [link](u)\n- second ~~gone~~\n\n"),
                7 => doc.push_str("| a | b |\n|---|---|\n| `x|y` | *z* |\n\n"),
                8 => doc.push_str("***both*** and **a *b* c** and [**a**](u)\n\n"),
                9 => doc.push_str("<https://x> *a\\*b* ~~<https://x> `c`~~\n\n"),
                10 => doc.push_str(&format!(
                    "text {} [{}][] [{}]\n{}\n\n",
                    label,
                    label,
                    LABELS[rng.below(LABELS.len())],
                    label
                )),
                11 => doc.push_str("line one\r\nline two *em*\r\n\r\n"),
                12 => doc.push_str("![multi\nline alt](i.png) and 🙂 é中\n\n"),
                13 => doc.push_str("lone\rcr\r\nand\ttab\r\n\r\n"),
                _ => doc.push_str("plain line\nsecond line with *em*\n\n"),
            }
        }
        doc
    }

    /// Carets worth sampling for one block.
    fn carets(source: &str, block: &Range<usize>, rng: &mut SplitMix64) -> Vec<Option<usize>> {
        let slice = &source[block.clone()];
        let chars = slice.chars().count() + 1;
        let random = |rng: &mut SplitMix64| {
            slice
                .char_indices()
                .nth(rng.below(chars))
                .map(|(offset, _)| block.start + offset)
                .unwrap_or(block.end)
        };
        vec![
            None,
            Some(block.start),
            Some(block.end),
            Some(random(rng)),
            Some(random(rng)),
        ]
    }

    /// One cell per display unit, derived from the decoration pieces (not from
    /// the map): a text char contributes one cell per UTF-16 unit, a widget
    /// one cell over its whole source, hidden source none.
    fn naive_cells(source: &str, pieces: &[DecorationPiece]) -> Vec<Range<usize>> {
        let mut cells = Vec::new();
        for piece in pieces {
            match &piece.kind {
                PieceKind::Text { .. } => {
                    for (offset, ch) in source[piece.range.clone()].char_indices() {
                        let start = piece.range.start + offset;
                        let range = start..start + ch.len_utf8();
                        for _ in 0..ch.len_utf16() {
                            cells.push(range.clone());
                        }
                    }
                }
                PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. } => {}
                PieceKind::MarkdownBreak { .. } | PieceKind::Widget { .. } => {
                    cells.push(piece.range.clone())
                }
            }
        }
        cells
    }

    /// Entries refine the pieces: every piece is covered by whole consecutive
    /// entries (a widget by exactly one) and no entry straddles a boundary.
    fn assert_refines(pieces: &[DecorationPiece], map: &DisplayMap) {
        let mut entries = map.entries().iter();
        for piece in pieces {
            let mut cursor = piece.range.start;
            while cursor < piece.range.end {
                let entry = entries
                    .next()
                    .unwrap_or_else(|| panic!("entries end inside {piece:?}"));
                assert_eq!(
                    entry.source.start, cursor,
                    "entry {:?} does not continue {piece:?}",
                    entry.source
                );
                assert!(
                    entry.source.end <= piece.range.end,
                    "entry {:?} straddles the end of {piece:?}",
                    entry.source
                );
                match (&piece.kind, &entry.kind) {
                    (PieceKind::Widget { .. }, DisplayKind::Widget { .. }) => {
                        assert_eq!(entry.source, piece.range, "a widget is one entry");
                    }
                    (PieceKind::Widget { .. }, other) => {
                        panic!("widget piece became {other:?}")
                    }
                    (_, DisplayKind::Widget { .. }) => {
                        panic!("non-widget piece {:?} became a widget", piece.range)
                    }
                    (
                        PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. },
                        DisplayKind::Text { .. },
                    ) => panic!("hidden piece {:?} produced text", piece.range),
                    _ => {}
                }
                cursor = entry.source.end;
            }
        }
        assert!(entries.next().is_none(), "entries outlive the pieces");
    }

    /// The naive oracle: no shared code with the binary searches, and the
    /// cell table comes from the decoration pieces, not from the map.
    fn assert_naive_differential(source: &str, pieces: &[DecorationPiece], map: &DisplayMap) {
        let cells = naive_cells(source, pieces);
        assert_eq!(cells.len(), map.display_len(), "cell count in {source:?}");
        let block = map.block();
        let base = map.display().start;

        let mut offsets: Vec<usize> = source[block.clone()]
            .char_indices()
            .map(|(offset, _)| block.start + offset)
            .collect();
        offsets.push(block.end);
        for x in offsets {
            for affinity in [Affinity::Before, Affinity::After] {
                let expected = match affinity {
                    Affinity::Before => cells.iter().filter(|cell| cell.end <= x).count(),
                    Affinity::After => cells.iter().filter(|cell| cell.start < x).count(),
                };
                assert_eq!(
                    map.source_to_display(x, affinity),
                    expected,
                    "source {x} {affinity:?} in {source:?}"
                );
            }
        }

        for d in map.display() {
            let local = d - base;
            for affinity in [Affinity::Before, Affinity::After] {
                // Mid-surrogate: clamp to the pair start (the two units share
                // one source char).
                let expected =
                    if local > 0 && local < cells.len() && cells[local - 1] == cells[local] {
                        cells[local].start
                    } else {
                        match affinity {
                            Affinity::Before => {
                                if local > 0 {
                                    cells[local - 1].end
                                } else {
                                    block.start
                                }
                            }
                            Affinity::After => {
                                if local < cells.len() {
                                    cells[local].start
                                } else {
                                    block.end
                                }
                            }
                        }
                    };
                assert_eq!(
                    map.display_to_source_with(d, affinity),
                    expected,
                    "display {d} {affinity:?} in {source:?}"
                );
            }
        }
    }

    #[test]
    fn differential_against_naive_unit_table() {
        let mut rng = SplitMix64::new(0xD15F_1A7E);
        let mut maps = 0usize;
        let mut widgets = 0usize;
        let mut astral = 0usize;
        for _ in 0..60 {
            let doc = generate_document(&mut rng);
            let index = BlockIndex::new(&doc);
            let mut cache = InlineCache::with_capacity(index.blocks().len().max(1));
            for block in 0..index.blocks().len() {
                let range = index.block_byte_range(block).expect("block");
                for caret in carets(&doc, &range, &mut rng) {
                    let reveal = caret.map_or(Reveal::NONE, Reveal::caret);
                    let pieces = decorate_block(&index, block, reveal);
                    let map =
                        DisplayMap::from_pieces(&doc[range.clone()], range.clone(), &pieces, 0);
                    // The per-block entry point builds the same map, cached
                    // or not.
                    assert_eq!(map, DisplayMap::build(&index, block, reveal));
                    let cached = DisplayMap::build_cached(&mut cache, &index, block, reveal, 0);
                    assert_eq!(cached, map, "cached build differs");
                    assert_refines(&pieces, &map);
                    check_block(&doc, &map);
                    assert_naive_differential(&doc, &pieces, &map);
                    assert_eq!(
                        map.display_text().encode_utf16().count(),
                        map.display_len(),
                        "display text length differs from display units"
                    );
                    maps += 1;
                    widgets += map
                        .entries()
                        .iter()
                        .filter(|entry| matches!(entry.kind, DisplayKind::Widget { .. }))
                        .count();
                    astral += map
                        .entries()
                        .iter()
                        .filter(|entry| {
                            matches!(entry.kind, DisplayKind::Text { .. })
                                && !doc[entry.source.clone()].is_ascii()
                        })
                        .count();
                }
            }
            if !index.blocks().is_empty() {
                assert!(cache.hits() > 0, "the cached path never hit");
            }
        }
        assert!(maps > 200, "too few maps checked ({maps})");
        assert!(widgets > 0, "no widgets exercised");
        assert!(astral > 0, "no non-ASCII text exercised");
    }

    #[test]
    fn multi_newline_pieces_split_into_exact_entries_and_lines() {
        let source = "a\nb\nc\n";
        let map = map(source);
        let entries: Vec<_> = map
            .entries()
            .iter()
            .map(|entry| {
                (
                    entry.source.clone(),
                    entry.display.clone(),
                    entry.kind.clone(),
                )
            })
            .collect();
        assert_eq!(entries.len(), 6);
        assert_eq!(
            entries[0],
            (
                0..1,
                0..1,
                DisplayKind::Text {
                    styles: StyleSet::EMPTY
                }
            )
        );
        assert_eq!(entries[1], (1..2, 1..2, DisplayKind::LineBreak));
        assert_eq!(
            entries[2],
            (
                2..3,
                2..3,
                DisplayKind::Text {
                    styles: StyleSet::EMPTY
                }
            )
        );
        assert_eq!(entries[3], (3..4, 3..4, DisplayKind::LineBreak));
        assert_eq!(
            entries[4],
            (
                4..5,
                4..5,
                DisplayKind::Text {
                    styles: StyleSet::EMPTY
                }
            )
        );
        assert_eq!(entries[5], (5..6, 5..6, DisplayKind::LineBreak));
        assert_eq!(map.display_len(), 6);
        let lines: Vec<_> = map
            .lines()
            .iter()
            .map(|line| {
                (
                    line.source.clone(),
                    line.display.clone(),
                    line.content_source.clone(),
                    line.content_display.clone(),
                    line.break_kind,
                )
            })
            .collect();
        assert_eq!(
            lines,
            vec![
                (0..2, 0..2, 0..1, 0..1, LineBreak::Lf),
                (2..4, 2..4, 2..3, 2..3, LineBreak::Lf),
                (4..6, 4..6, 4..5, 4..5, LineBreak::Lf),
            ]
        );
    }

    #[test]
    fn crlf_splits_as_one_break_with_content_without_cr() {
        let source = "a\r\nb";
        let map = map(source);
        let entries: Vec<_> = map
            .entries()
            .iter()
            .map(|entry| {
                (
                    entry.source.clone(),
                    entry.display.clone(),
                    entry.kind.clone(),
                )
            })
            .collect();
        assert_eq!(
            entries,
            vec![
                (
                    0..1,
                    0..1,
                    DisplayKind::Text {
                        styles: StyleSet::EMPTY
                    }
                ),
                (1..3, 1..3, DisplayKind::LineBreak),
                (
                    3..4,
                    3..4,
                    DisplayKind::Text {
                        styles: StyleSet::EMPTY
                    }
                ),
            ]
        );
        let lines: Vec<_> = map
            .lines()
            .iter()
            .map(|line| {
                (
                    line.source.clone(),
                    line.display.clone(),
                    line.content_source.clone(),
                    line.content_display.clone(),
                    line.break_kind,
                )
            })
            .collect();
        assert_eq!(
            lines,
            vec![
                (0..3, 0..3, 0..1, 0..1, LineBreak::CrLf),
                (3..4, 3..4, 3..4, 3..4, LineBreak::None),
            ]
        );
    }

    #[test]
    fn widget_newlines_stay_one_atomic_entry() {
        let source = "a\nb\n";
        let pieces = vec![DecorationPiece {
            range: 0..source.len(),
            kind: PieceKind::Widget {
                node: 0,
                widget: Box::new(WidgetKind::Image {
                    destination: "u".into(),
                    title: None,
                    alt: "a".into(),
                }),
            },
        }];
        let map = DisplayMap::from_pieces(source, 0..source.len(), &pieces, 0);
        assert_eq!(map.entries().len(), 1);
        assert!(matches!(map.entries()[0].kind, DisplayKind::Widget { .. }));
        assert_eq!(map.entries()[0].display, 0..1);
        assert_eq!(map.lines().len(), 1);
        assert_eq!(map.lines()[0].source, 0..source.len());
    }
}
