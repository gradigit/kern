//! Block-level Markdown index with incremental reparsing.
//!
//! The index is a flat, ordered sequence of [`Block`]s that partitions the
//! document's non-blank lines. Each block records the source range it covers
//! (char offsets, matching [`TextBuffer`]'s addressing) and a
//! [`BlockKind`] naming the construct that owns it.
//!
//! # Block model
//!
//! A block's public `kind` names the **outermost** construct that starts it:
//! inside a blockquote everything is [`BlockKind::BlockQuote`], inside a list
//! everything is a list kind. The inner construct that actually owns the
//! block's content is [`Block::leaf`], and the container stack (quote depth,
//! list items) is [`Block::container_path`]. Every block also carries a
//! [`Block::content_hash`] of its source slice, so a layout cache can key on
//! block content without re-slicing the rope.
//!
//! # Incremental reparse
//!
//! [`BlockIndex::apply_edit`] applies the edit to the rope, then rescans from
//! the nearest resume checkpoint at or before the edit: a complete scanner
//! snapshot (container stack, open leaf, open block, paragraph scratch) taken
//! every [`CHECKPOINT_INTERVAL`] blocks, with every position stored relative
//! to its line so it stays exact when later text changes length. The scan
//! stops at the first line where the parser state matches the old index
//! again: either a clean line boundary whose container stack equals the old
//! block's ("container-stack convergence"), or a checkpoint sitting exactly
//! at an old block's first line whose full stored state equals the scanner's.
//! From there on the old parse is deterministic and can be reused verbatim.
//! Everything between is reparsed, so an edit can open or close fences,
//! promote or demote setext headings, start or end tables and change list
//! nesting without special cases.
//!
//! The invariant this module is built around is
//! `incremental blocks == full_parse blocks` after every edit; the tests
//! exercise it with seeded random edits.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::buffer::TextBuffer;
use crate::definitions::DefinitionMap;

mod code;
mod indent;
pub use code::{fence_language, CodeFence};
mod pages;
mod section;
mod summary;

pub(crate) use indent::Prefix;
pub(crate) use pages::has_markup;
use pages::{Page, LITERAL_THRESHOLD};
pub use section::{DocumentBlock, DocumentSection};
use summary::summarize;

/// Kind of a block in the index.
///
/// Heading kinds carry their level (1..=6). List kinds describe the outermost
/// list container; a task item is [`BlockKind::TaskList`] regardless of
/// whether its list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockKind {
    /// One literal physical line in the editor's Markdown source view.
    SourceLine,
    /// An editor-only layout slice of a large Markdown block.
    TextPage,
    /// An editor-only literal slice of a very large code block or source line.
    CodePage,
    Paragraph,
    AtxHeading(u8),
    SetextHeading(u8),
    FencedCode,
    IndentedCode,
    UnorderedList,
    OrderedList,
    TaskList,
    BlockQuote,
    Table,
    ThematicBreak,
    HtmlBlock,
    ReferenceDefinition,
}

impl BlockKind {
    /// Layout portions of a construct that is too large to shape at once.
    pub fn is_page(self) -> bool {
        matches!(self, Self::TextPage | Self::CodePage)
    }
}

/// One open container level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    BlockQuote,
    List { ordered: bool, task: bool },
}

/// A container level with the indentation it established.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Container {
    pub kind: ContainerKind,
    /// Byte column (within the line) where the container's content starts.
    pub content_indent: usize,
    /// Byte column of the container's marker (`>` or the list bullet).
    pub marker_indent: usize,
    /// Continuation width in columns relative to this container's parent.
    pub width: u8,
    /// Optional indentation before this marker, in columns relative to its
    /// parent. Marker bytes alone can't recover this across tab stops.
    pub leading: u8,
}

/// One indexed block: a stable id, its outermost kind, its leaf construct,
/// its char range and a content hash.
///
/// `id` is stable across edits when the block survives unchanged; the suffix
/// after an edit keeps its ids and a reparsed region keeps them when it
/// produces the same number of blocks with the same kinds.
///
/// `kind` is the outermost container kind (see the module docs), while `leaf`
/// is the construct that owns the block's content: inside `> - item` the
/// block's `kind` is [`BlockKind::BlockQuote`] but its `leaf` is
/// [`BlockKind::Paragraph`]. The container path between the two is available
/// through [`Block::container_path`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub id: u64,
    pub kind: BlockKind,
    /// Construct that owns the block's content, independent of containers.
    pub leaf: BlockKind,
    pub range: Range<usize>,
    /// FNV-1a 64 hash of the block's source slice (UTF-8 bytes).
    ///
    /// Equal content always hashes equal; a changed byte changes the hash
    /// except for a 64-bit collision (probability 2^-64 per pair). The hash
    /// covers the **raw block slice, container markers included** (`> `, list
    /// bullets and indentation), so the same text at a different quote depth
    /// hashes differently. Document position and block id are not hashed
    /// separately, and neither is the `containers` vector: its markers are
    /// already bytes of the slice.
    pub content_hash: u64,
    /// Container stack at the block's first line (outermost first).
    containers: ContainerPath,
    /// The source slice contains `]:`, the closing marker of a reference
    /// definition.
    ///
    /// Cached at block construction so a whole-document definition map build
    /// can prove there is nothing to parse in one cheap pass: every
    /// definition contains `]:` in a single line, hence inside one block.
    has_definition_marker: bool,
    /// The block may take part in a reference definition: it contains `]:`,
    /// or an unmatched `[` that can pair with a closer in a later block.
    ///
    /// Cached alongside the content hash so consumers can inspect the
    /// block without collecting its rope slice.
    definition_relevant: bool,
    /// Presentation hints only. A tag may still resolve to a link.
    callout_candidate: bool,
    /// A blank line without the expected '>' markers separates quotes.
    quote_interrupted: bool,
    physical_lines: u32,
    page: Option<Page>,
}

impl Block {
    /// The outermost-to-innermost container stack at the block's start.
    ///
    /// Empty for a top-level block; `[BlockQuote, List{..}]` for a list item
    /// inside a blockquote.
    pub fn container_path(&self) -> &[Container] {
        self.containers.as_deref().unwrap_or_default()
    }

    /// Number of outer block quotes, excluding any inner list.
    pub fn quote_depth(&self) -> usize {
        self.container_path()
            .iter()
            .take_while(|c| c.kind == ContainerKind::BlockQuote)
            .count()
    }

    /// Only a quoted paragraph whose first line has a bracket can
    /// introduce a callout. Its inline decoration decides eligibility.
    pub fn may_start_callout(&self) -> bool {
        self.callout_candidate
    }

    /// Whether the block's source contains `]:` (see the field docs).
    fn definition_candidate(&self) -> bool {
        self.has_definition_marker
            && matches!(
                self.semantic_leaf(),
                BlockKind::Paragraph | BlockKind::ReferenceDefinition
                    // A multiline label can be consumed before a following
                    // setext or table delimiter promotes the paragraph.
                    | BlockKind::SetextHeading(_) | BlockKind::Table
            )
    }

    /// Number of source lines occupied by the block. A trailing LF ends
    /// the last line and does not add an empty line to the block.
    pub fn physical_lines(&self) -> usize {
        self.physical_lines as usize
    }

    /// Whether the block may take part in a reference definition (see the
    /// field docs): it contains `]:`, or has more `[` than `]`.
    pub fn may_affect_definitions(&self) -> bool {
        self.definition_relevant
            && !matches!(self.leaf, BlockKind::SourceLine | BlockKind::CodePage)
    }
}

/// One edit applied to a [`BlockIndex`], as recorded by
/// [`BlockIndex::apply_edit`].
///
/// The ranges are in the coordinates of the document **before** the edit:
/// `byte_range` is the coordinate system of [`DefinitionMap`] spans, so a
/// retained map can be rebased with
/// [`DefinitionMap::rebase`](crate::DefinitionMap::rebase) after every edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The replaced range in pre-edit char offsets (the clamped
    /// [`BlockIndex::apply_edit`] input).
    pub char_range: Range<usize>,
    /// The replaced range in pre-edit byte offsets.
    pub byte_range: Range<usize>,
    /// The text the edit removed.
    pub removed: String,
    /// The text the edit inserted.
    pub inserted: String,
}

impl Edit {
    /// Net byte change: `inserted.len() - removed.len()`, as `isize`.
    pub fn delta(&self) -> isize {
        self.inserted.len() as isize - self.removed.len() as isize
    }

    /// Whether the edit inserted or removed a line break.
    ///
    /// A line-break edit can restructure blocks arbitrarily far from the edit
    /// (a paragraph split, a fence opening, a list starting), so retained
    /// positional data must be re-derived, not rebased, after one.
    pub fn changes_line_structure(&self) -> bool {
        let is_break = |ch: char| ch == '\n' || ch == '\r';
        self.removed.chars().any(is_break) || self.inserted.chars().any(is_break)
    }
}

/// Preferences for the interactive Markdown projection. These accompany
/// a document across source switches without touching its bytes, syntax
/// caches, block identities or edit revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentOptions {
    /// Render ordered task extensions as checkboxes.
    pub ordered_tasks: bool,
    /// Render checkboxes at the start of ATX headings.
    pub heading_checkboxes: bool,
    /// Allow a wide table to use its natural column widths. The layout
    /// supplies a horizontal viewport for that table alone.
    pub horizontal_tables: bool,
}

impl Default for DocumentOptions {
    fn default() -> Self {
        Self {
            ordered_tasks: true,
            heading_checkboxes: true,
            horizontal_tables: false,
        }
    }
}

impl DocumentOptions {
    /// The innermost list owns the marker. A heading may itself be nested.
    pub fn tasks_enabled(self, block: &Block) -> bool {
        if let BlockKind::AtxHeading(_) = block.semantic_leaf() {
            return self.heading_checkboxes;
        }
        self.ordered_tasks
            || !matches!(
                block.container_path().last().map(|c| c.kind),
                Some(ContainerKind::List { ordered: true, .. })
            )
    }
}

/// A block index over a [`TextBuffer`] with incremental reparsing.
#[derive(Debug, Clone)]
pub struct BlockIndex {
    options: DocumentOptions,
    buffer: TextBuffer,
    source_mode: bool,
    interactive: bool,
    blocks: Vec<Block>,
    /// Whether each block's start boundary is fully described by its
    /// container path, parallel to `blocks`.
    convergeable: Vec<bool>,
    /// Parser state at every [`CHECKPOINT_INTERVAL`]-th block, parallel to
    /// `blocks`.
    ///
    /// A checkpoint is a complete scanner snapshot at a line start, with
    /// positions relative to that line. The state is a function of the text
    /// before the line, so it stays exact when an edit happens after it: an
    /// incremental reparse can resume from the nearest checkpoint at or before
    /// the edit instead of walking back to a blank-line boundary.
    checkpoints: Vec<Option<Box<ResumeState>>>,
    next_id: u64,
    /// Document-scoped reference definitions, prepared for the first layout
    /// or built on first use. Every edit clears this cache.
    definitions: OnceLock<DefinitionMap>,
    /// Lazily shared cross-page syntax. Plain text and code never need it.
    page_groups: OnceLock<Vec<pages::Group>>,
    /// Monotonic edit counter, bumped by every [`BlockIndex::apply_edit`].
    revision: u64,
    /// The most recent edit, or `None` before the first one.
    last_edit: Option<Edit>,
    /// The block range the most recent edit re-parsed, in post-edit block
    /// indices. `None` before the first edit.
    last_reparse: Option<Range<usize>>,
    definition_candidates: usize,
    definition_context_changed: bool,
}

/// Blocks between two resume checkpoints.
///
/// One checkpoint per interval bounds the work of an edit to
/// `CHECKPOINT_INTERVAL` blocks on each side while costing one boxed
/// [`ResumeState`] per interval (a few dozen bytes each).
const CHECKPOINT_INTERVAL: usize = 32;

impl BlockIndex {
    /// Build an index over `text`.
    pub fn new(text: &str) -> Self {
        Self::from_buffer(TextBuffer::from_text(text), false, 0, false)
    }

    /// Index literal lines, including whitespace-only ones, without
    /// interpreting Markdown. Uses the same edit and checkpoint machinery.
    pub fn source(text: &str) -> Self {
        Self::from_buffer(TextBuffer::from_text(text), true, 0, false)
    }

    /// Editor projection. Large constructs share their semantic parses
    /// across layout pages, keeping shaping and caret geometry local.
    pub fn interactive(text: &str, source_mode: bool) -> Self {
        Self::interactive_snapshot(TextBuffer::from_text(text), source_mode)
    }

    /// Open a document for immediate layout. Resolve references while the
    /// decoded file is still available, so a first paint doesn't need a
    /// second contiguous copy of the text. Snapshot readers stay lazy.
    pub fn interactive_for_layout(text: &str, source_mode: bool) -> Self {
        let index = Self::interactive(text, source_mode);
        if index.has_definition_candidates() {
            index
                .definitions
                .get_or_init(|| DefinitionMap::from_index_text(&index, text));
        }
        index
    }

    /// Build the editor projection of a shared text snapshot, including
    /// when indexing it on a thread separate from the live editor.
    pub fn interactive_snapshot(buffer: TextBuffer, source_mode: bool) -> Self {
        Self::from_buffer(buffer, source_mode, 0, true)
    }

    /// Re-index the shared rope without changing the document revision.
    /// Block IDs and caches are local to each projection.
    pub fn reindexed(&self, source_mode: bool) -> Self {
        Self::from_buffer(
            self.buffer.clone(),
            source_mode,
            self.revision,
            self.interactive,
        )
        .with_options(self.options)
    }

    /// Preferences applied only when building an interactive projection.
    pub fn options(&self) -> DocumentOptions {
        self.options
    }

    /// Set up a document before its first layout.
    pub fn with_options(mut self, options: DocumentOptions) -> Self {
        self.set_options(options);
        self
    }

    /// A subsequent layout sync observes this change even at the same
    /// revision, width and reveal position.
    pub fn set_options(&mut self, options: DocumentOptions) {
        self.options = options;
    }

    /// Editor-only extensions can change how cell delimiters are interpreted.
    pub(crate) fn interactive_syntax(&self) -> bool {
        self.interactive && !self.source_mode
    }

    /// Whether blocks represent literal lines instead of Markdown constructs.
    pub fn is_source(&self) -> bool {
        self.source_mode
    }

    pub(crate) fn from_buffer(
        buffer: TextBuffer,
        source_mode: bool,
        revision: u64,
        interactive: bool,
    ) -> Self {
        let (blocks, convergeable, checkpoints) = scan_document(&buffer, source_mode, interactive);
        let next_id = blocks.len() as u64;
        Self {
            options: DocumentOptions::default(),
            buffer,
            source_mode,
            interactive,
            definition_candidates: blocks.iter().filter(|b| b.definition_candidate()).count(),
            definition_context_changed: false,
            blocks,
            convergeable,
            checkpoints,
            next_id,
            definitions: OnceLock::new(),
            page_groups: OnceLock::new(),
            revision,
            last_edit: None,
            last_reparse: None,
        }
    }

    /// A necessary (but insufficient) condition for a reference definition.
    /// Cached so typing a bracket or colon in a large document does not
    /// require inspecting all blocks again.
    pub fn has_definition_candidates(&self) -> bool {
        self.definition_candidates != 0
    }

    /// Can the last edit change a definition, including a label, title
    /// or continuation living in a different block from its closing `]:`?
    pub fn last_definition_context_changed(&self) -> bool {
        self.definition_context_changed
    }

    /// The indexed blocks, in document order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// A quote continues across blank lines only when each line carries
    /// the same quote depth, including the first line of a new scan.
    pub fn continues_quote(&self, at: usize, depth: usize) -> bool {
        let Some(current) = self.blocks.get(at) else {
            return false;
        };
        at != 0
            && depth != 0
            && !current.quote_interrupted
            && current.quote_depth() == depth
            && self.blocks[at - 1].quote_depth() == depth
    }

    /// Container stack recorded at the start of block `block_index`.
    pub fn block_containers(&self, block_index: usize) -> Option<&[Container]> {
        self.blocks
            .get(block_index)
            .map(|block| block.container_path())
    }

    /// The text buffer the index was built over.
    pub fn text_buffer(&self) -> &TextBuffer {
        &self.buffer
    }

    /// Absolute UTF-8 byte range of block `block_index`, or `None` when the
    /// index has no such block.
    ///
    /// [`Block::range`] is in char offsets (the [`TextBuffer`]'s addressing);
    /// this is the same range in the byte offsets the Markdown parsers and the
    /// decoration model use. The conversion lives here so callers never mix
    /// the two units.
    pub fn block_byte_range(&self, block_index: usize) -> Option<Range<usize>> {
        let block = self.blocks.get(block_index)?;
        Some(self.buffer.char_to_byte(block.range.start)..self.buffer.char_to_byte(block.range.end))
    }

    /// Visit blocks in source order with one seek into the rope. The
    /// callback receives the block number, its absolute byte offset, the
    /// gap since the previous block and the exact Markdown of this block.
    /// A gap belongs to the following block even when starting partway
    /// through the document. Returns the byte offset following the final
    /// block, or `None` on invalid bounds or early termination.
    pub fn visit_block_sources(
        &self,
        positions: Range<usize>,
        mut visit: impl FnMut(usize, usize, &str, &str) -> bool,
    ) -> Option<usize> {
        let blocks = self.blocks.get(positions.clone())?;
        let start = positions
            .start
            .checked_sub(1)
            .map_or(0, |i| self.blocks[i].range.end);
        let mut offset = self.buffer.char_to_byte(start);
        if blocks.is_empty() {
            return Some(offset);
        }
        let mut reader = BlockReader::new(&self.buffer, start);
        let mut separator = String::new();
        let mut scratch = String::new();
        for (i, block) in positions.zip(blocks) {
            let gap = reader.read_to(block.range.start, &mut separator);
            offset += gap.len();
            let text = reader.read_to(block.range.end, &mut scratch);
            if !visit(i, offset, gap, text) {
                return None;
            }
            offset += text.len();
        }
        Some(offset)
    }

    /// Walk the source of selected blocks in document order. Skip the gaps
    /// and unselected blocks without copying them into contiguous strings.
    /// The visitor receives the block number, absolute byte offset and raw
    /// Markdown. Returning false stops the walk immediately.
    pub fn visit_matching_sources(
        &self,
        include: impl Fn(&Block) -> bool,
        mut visit: impl FnMut(usize, usize, &str) -> bool,
    ) {
        let mut reader = BlockReader::new(&self.buffer, 0);
        let mut offset = 0;
        let mut scratch = String::new();
        for (i, block) in self.blocks.iter().enumerate() {
            if !include(block) {
                continue;
            }
            reader.until(block.range.start, |part| offset += part.len());
            let text = reader.read_to(block.range.end, &mut scratch);
            if !visit(i, offset, text) {
                break;
            }
            offset += text.len();
        }
    }

    /// The document-scoped reference definitions of this index.
    ///
    /// Built by [`interactive_for_layout`](Self::interactive_for_layout) when
    /// candidates exist, otherwise on first call. Cached until the next
    /// [`apply_edit`](Self::apply_edit), so walking every block of a document
    /// with [`parse_inlines`](crate::parse_inlines) pays for one map build per
    /// document instead of one per block.
    pub fn definitions(&self) -> &DefinitionMap {
        self.definitions
            .get_or_init(|| DefinitionMap::from_index(self))
    }

    /// The cached definition map, if prepared or used since the last edit.
    ///
    /// A work-proof probe: after an edit the cache is empty, so a test can
    /// assert that a code path did **not** force a full definition parse by
    /// observing `None`.
    pub fn cached_definitions(&self) -> Option<&DefinitionMap> {
        self.definitions.get()
    }

    /// Monotonic edit counter: incremented by every
    /// [`apply_edit`](Self::apply_edit), never reset.
    ///
    /// Two snapshots with equal revisions and equal text have equal blocks; a
    /// consumer can use it to detect "no edit since the last sync" in O(1).
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The most recent edit applied to this index, in pre-edit coordinates.
    ///
    /// `None` before the first edit. Used to rebase retained position data
    /// (see [`Edit`]).
    pub fn last_edit(&self) -> Option<&Edit> {
        self.last_edit.as_ref()
    }

    /// The block range the most recent edit re-parsed, in **post-edit** block
    /// indices (half-open), or `None` before the first edit.
    ///
    /// Contract, in two halves:
    ///
    /// - blocks before the range are untouched: same id, kind, leaf, container
    ///   path, content hash and char range;
    /// - blocks after it are the old blocks shifted by the edit's net char
    ///   delta: same id, kind, leaf, container path and content hash, with
    ///   their char range shifted by that delta.
    ///
    /// The range is conservative in both directions: it starts at the block the
    /// reparse resumed from (a checkpoint at or before the edit, so up to one
    /// checkpoint interval of blocks before the block holding it) and ends one
    /// past the last block the parser had to re-scan - the first block at
    /// which the scan proved its state identical to the old parse is not
    /// included. A scan that runs to the end of the document reports through
    /// the last block; when it resumed from the document start (no usable
    /// checkpoint) that is the whole document.
    pub fn last_reparse_range(&self) -> Option<Range<usize>> {
        self.last_reparse.clone()
    }

    /// Fully rescan the current text and return the blocks.
    ///
    /// The interactive projection can keep interior page boundaries close
    /// to their original locations while typing. A fresh projection can
    /// split the same literal construct at different grapheme boundaries.
    ///
    /// Ids are assigned from zero and are not comparable with the ids of the
    /// incrementally maintained index; this helper exists for tests and
    /// diagnostics.
    pub fn full_parse(&self) -> Vec<Block> {
        scan_document(&self.buffer, self.source_mode, self.interactive).0
    }

    /// Whether block `idx` starts at a boundary no edit at or after it can
    /// affect.
    ///
    /// A boundary is safe when the container stack is empty, the previous
    /// line is blank, and the last block before it is not a construct that
    /// survives a blank line: a list stays open across blanks and indented
    /// code continues when the next line is indented again.
    ///
    /// Kept for diagnostics: the incremental reparse resumes at any
    /// `convergeable` block start (a clean line boundary whose state is
    /// exactly its container path), which is the exact condition rather than
    /// this conservative heuristic.
    #[allow(dead_code)]
    fn is_safe_boundary(&self, idx: usize) -> bool {
        if !self.blocks[idx].container_path().is_empty() {
            return false;
        }
        let line = self.buffer.char_to_line(self.blocks[idx].range.start);
        if line == 0 {
            return true;
        }
        if !self
            .buffer
            .line(line - 1)
            .is_some_and(|text| is_blank(&text))
        {
            return false;
        }
        match idx.checked_sub(1) {
            Some(previous) => !matches!(
                self.blocks[previous].kind,
                BlockKind::UnorderedList
                    | BlockKind::OrderedList
                    | BlockKind::TaskList
                    | BlockKind::IndentedCode
            ),
            None => true,
        }
    }

    /// Apply one edit and reparse only the affected region.
    ///
    /// `range` is a char range (clamped to the buffer, like
    /// [`TextBuffer::remove`]); `replacement` is inserted at `range.start`.
    /// Afterwards the index is indistinguishable from a fresh
    /// [`BlockIndex::new`] over the edited text, except for block ids.
    ///
    /// Work is proportional to the region between the last clean parser
    /// boundary before the edit and the convergence point. A document with no
    /// clean boundaries (for example one long lazy paragraph) degenerates to
    /// a full rescan, so a single edit can cost about as much as rebuilding
    /// the index.
    pub fn apply_edit(&mut self, range: Range<usize>, replacement: &str) {
        self.page_groups.take();
        let len = self.buffer.len_chars();
        let start = range.start.min(len);
        let end = range.end.min(len).max(start);
        let removed = end - start;
        let inserted = replacement.chars().count();
        let delta = inserted as isize - removed as isize;
        let removed_text = self.buffer.slice(start..end);
        let byte_range = self.buffer.char_to_byte(start)..self.buffer.char_to_byte(end);

        if self.interactive
            && (len > LITERAL_THRESHOLD || len.saturating_add_signed(delta) > LITERAL_THRESHOLD)
        {
            let local = self.try_page_edit(
                start..end,
                byte_range.clone(),
                &removed_text,
                replacement,
                delta,
            );
            if self.source_mode && !local {
                self.repage_source(start..end, replacement, delta);
            }
            if local || self.source_mode {
                self.definitions.take();
                self.revision += 1;
                self.last_edit = Some(Edit {
                    char_range: start..end,
                    byte_range,
                    removed: removed_text,
                    inserted: replacement.to_owned(),
                });
                return;
            }
        }

        // Reparse from the block containing the edit start, expanded
        // backwards to the nearest resume checkpoint at or before the edit:
        // the snapshot stored there is a function of the text before its line,
        // which the edit does not touch, so the scan can resume from it and
        // reproduce everything after exactly. A checkpoint after the edit
        // offset cannot be used (it would skip the edit). With no checkpoint
        // the document start is the boundary.
        let mut from_idx = self
            .blocks
            .partition_point(|block| block.range.start <= start)
            .saturating_sub(1);
        let checkpoint_line = |index: usize, checkpoint: &ResumeState| {
            self.blocks[index]
                .range
                .start
                .saturating_add(checkpoint.line_back)
        };
        while from_idx > 0
            && !self.checkpoints[from_idx]
                .as_ref()
                .is_some_and(|checkpoint| checkpoint_line(from_idx, checkpoint) <= start)
        {
            from_idx -= 1;
        }
        let (from_line, resume_state) = if from_idx > 0 {
            let checkpoint = self.checkpoints[from_idx].as_ref().expect("checked above");
            (
                self.buffer
                    .char_to_line(checkpoint_line(from_idx, checkpoint)),
                Some((**checkpoint).clone()),
            )
        } else {
            (0, None)
        };

        self.buffer.discard(start..end);
        self.buffer.insert(start, replacement);
        let new_end = start + inserted;

        // Scan forward until the parser state matches the old index at the
        // corresponding source offset; the rest of the document is unchanged.
        // Two rules accept a stop:
        //
        // - a clean line boundary (no open block, no open leaf) at an old
        //   block start whose own boundary state is fully known, so equal
        //   container stacks mean equal full state;
        // - a resume checkpoint whose complete stored state equals the
        //   scanner's, at an old block past the edit. The stored state is the
        //   old parse's state at that line, so equality proves the rest of
        //   the scan would reproduce the old parse exactly.
        let buffer = &self.buffer;
        let blocks = &self.blocks;
        let convergeable = &self.convergeable;
        let checkpoints = &self.checkpoints;
        let edit_block = blocks
            .partition_point(|block| block.range.start <= start)
            .saturating_sub(1);
        let line_start = buffer.line_to_char(from_line).unwrap_or(0);
        let mut scanner = match resume_state {
            Some(checkpoint) => Scanner::resume_at(buffer, checkpoint, line_start, self.next_id),
            None => Scanner::resume(buffer, Vec::new(), self.next_id),
        };
        scanner.interactive = self.interactive;
        // Old block containing the current scan offset; the offset only grows.
        let mut cursor = from_idx;
        let stopped =
            scanner.scan_until::<true>(line_start, self.source_mode, |offset, scanner| {
                if offset < new_end {
                    return false;
                }
                let old_offset = offset as isize - delta;
                if old_offset < 0 {
                    return false;
                }
                let old_offset = old_offset as usize;
                if blocks.is_empty() {
                    return false;
                }
                while cursor + 1 < blocks.len() && blocks[cursor + 1].range.start <= old_offset {
                    cursor += 1;
                }
                // The stop is provable only when the checkpoint sits exactly at
                // the block's first line: the full-state equality at this line is
                // then also the state at the block start, so the new parse of that
                // block equals the old one and the old suffix is kept verbatim.

                if scanner.current.is_none()
                    && scanner.state.leaf == Leaf::None
                    && blocks[cursor].range.start == old_offset
                    && convergeable[cursor]
                    && scanner.state.containers.as_slice() == blocks[cursor].container_path()
                {
                    return true;
                }
                // A checkpoint proves the suffix from its block on: the old block
                // must be past the edit, and the checkpoint must sit on this line.
                if cursor > edit_block && blocks[cursor].range.start >= end {
                    if let Some(checkpoint) = &checkpoints[cursor] {
                        if checkpoint.line_back == 0
                            && blocks[cursor].range.start == old_offset
                            && checkpoint_matches(scanner, checkpoint, offset)
                        {
                            return true;
                        }
                    }
                }
                false
            });
        let new_blocks = scanner.blocks;
        let new_convergeable = scanner.convergeable;
        let next_id = scanner.next_id;
        let reparse_len = new_blocks.len();

        // Both stop rules require the exact start of the block under
        // cursor. It is the first block of the untouched suffix.
        let suffix_idx = stopped.then_some(cursor);

        // Splice: keep the prefix, replace the dirty region, keep (and shift)
        // the converged suffix in place. Resume checkpoints ride along with
        // their blocks: the suffix's checkpoints stay exact (their state is a
        // function of the text before them, and convergence proves the parse
        // reached them in the same state).
        //
        // `splice` moves the suffix at most once (and not at all when the
        // replaced region keeps its block count) instead of draining the
        // suffix into three temporary vectors and pushing it back.
        let suffix_start = suffix_idx.unwrap_or(self.blocks.len());
        let replaced_len = suffix_start - from_idx;
        let mut new_blocks = new_blocks;
        if replaced_len == new_blocks.len()
            && self.blocks[from_idx..suffix_start]
                .iter()
                .zip(&new_blocks)
                .all(|(old, new)| old.kind == new.kind)
        {
            for (old, new) in self.blocks[from_idx..suffix_start]
                .iter()
                .zip(new_blocks.iter_mut())
            {
                // Markers on a different layout page may affect every
                // fragment of the logical block, even if this slice matches.
                if old.page.is_none() && new.page.is_none() {
                    new.id = old.id;
                }
            }
        } else {
            // Splitting or joining paragraphs can change the number of
            // blocks scanned since the checkpoint. Preserve the identities
            // of the untouched edges too, including reference owners.
            let old = &self.blocks[from_idx..suffix_start];
            let same = |a: &Block, b: &Block| {
                a.page.is_none()
                    && b.page.is_none()
                    && a.leaf == b.leaf
                    && a.containers == b.containers
                    && a.content_hash == b.content_hash
            };
            for (old, new) in old.iter().zip(&mut new_blocks) {
                if old.range.end > start || old.range != new.range || !same(old, new) {
                    break;
                }
                new.id = old.id;
            }
            for (old, new) in old.iter().rev().zip(new_blocks.iter_mut().rev()) {
                if old.range.start < end
                    || old.range.start.saturating_add_signed(delta) != new.range.start
                    || old.range.len() != new.range.len()
                    || !same(old, new)
                {
                    break;
                }
                new.id = old.id;
            }
        }
        let old_blocks = &self.blocks[from_idx..suffix_start];
        let had_candidates = self.has_definition_candidates();
        self.definition_candidates -= old_blocks
            .iter()
            .filter(|b| b.definition_candidate())
            .count();
        self.definition_candidates += new_blocks
            .iter()
            .filter(|b| b.definition_candidate())
            .count();
        // Even an edit isolated by blank lines can, for example, open a
        // fence that swallows later definitions. Compare the candidates
        // inside the whole reparse, including their parsing context.
        let candidates_changed = (had_candidates || self.has_definition_candidates())
            && old_blocks
                .iter()
                .filter(|b| b.definition_candidate())
                .map(candidate_key)
                .ne(new_blocks
                    .iter()
                    .filter(|b| b.definition_candidate())
                    .map(candidate_key));
        self.next_id = self.next_id.max(next_id);
        if from_idx == 0 && suffix_start == self.blocks.len() {
            // A complete replacement can take ownership of the scanner's
            // vectors. In particular a large paste into an empty document
            // never has two copies of the new block table.
            self.blocks = new_blocks;
            self.convergeable = new_convergeable;
            self.checkpoints = scanner.checkpoints;
        } else {
            self.blocks.splice(from_idx..suffix_start, new_blocks);
            self.convergeable
                .splice(from_idx..suffix_start, new_convergeable);
            self.checkpoints
                .splice(from_idx..suffix_start, scanner.checkpoints);
        }
        let suffix_new_start = from_idx + reparse_len;
        if delta != 0 {
            for block in &mut self.blocks[suffix_new_start..] {
                block.range.start = (block.range.start as isize + delta) as usize;
                block.range.end = (block.range.end as isize + delta) as usize;
            }
        }
        // A scanner starts at its first block. Reconnect its leading gap
        // and the untouched suffix, whose first gap may have changed.
        summary::refresh_boundary(&self.buffer, &mut self.blocks, from_idx);
        if from_idx != suffix_new_start {
            summary::refresh_boundary(&self.buffer, &mut self.blocks, suffix_new_start);
        }
        self.definition_context_changed = candidates_changed
            || (self.has_definition_candidates()
                && edit_near_definition(&self.blocks, &self.buffer, start..new_end));
        // The document changed: any cached definition map is stale.
        self.definitions.take();
        self.revision += 1;
        self.last_reparse = Some(from_idx..from_idx + reparse_len);
        self.last_edit = Some(Edit {
            char_range: start..end,
            byte_range,
            removed: removed_text,
            inserted: replacement.to_string(),
        });
    }
}

fn candidate_key(block: &Block) -> (u64, u64, BlockKind, &[Container]) {
    (
        block.id,
        block.content_hash,
        block.semantic_leaf(),
        block.container_path(),
    )
}

/// A reference definition can span several parser blocks, but cannot
/// cross an empty line. Gaps between complete indexed blocks are blank
/// lines. Only an *untouched* gap can isolate a candidate: a newline in
/// the replacement itself cannot be used as evidence about the old text.
/// All blocks outside the reparse already matched the scanner on resume.
fn edit_near_definition(blocks: &[Block], buffer: &TextBuffer, edit: Range<usize>) -> bool {
    // Whitespace on a partly edited line can belong to a label or title.
    // Only count *complete* unedited lines as separating blank lines.
    let mut left = buffer
        .line_to_char(buffer.char_to_line(edit.start))
        .unwrap_or(0);
    let at = blocks.partition_point(|b| b.range.end <= left);
    for block in blocks[..at].iter().rev() {
        if block.range.end < left {
            break;
        }
        if block.definition_candidate() {
            return true;
        }
        left = block.range.start;
    }
    let mut right = buffer
        .line_to_char(buffer.char_to_line(edit.end) + 1)
        .unwrap_or_else(|| buffer.len_chars());
    for block in &blocks[at..] {
        if block.range.start > right {
            break;
        }
        if block.definition_candidate() {
            return true;
        }
        right = right.max(block.range.end);
    }
    false
}

// ---------------------------------------------------------------------------
// Scanner
// ---------------------------------------------------------------------------

/// Leaf construct currently open at the end of a scanned line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    None,
    Paragraph,
    Fence { ch: u8, len: usize },
    Table,
    Html(HtmlEnd),
    IndentedCode,
    ReferenceDefinition(RefDefState),
}

/// Continuation state of an open reference-definition block.
///
/// A definition may continue past its first line: a title can start on the
/// line after the destination (and a title can span lines), so the block stays
/// open while the next line can still belong to the definition - the same
/// extent `pulldown-cmark` gives the definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefDefState {
    /// The destination was parsed; a title may still follow on a later line.
    AfterDestination,
    /// A title opened with this closing delimiter and has not closed yet.
    Title(u8),
}

/// How an HTML block terminates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HtmlEnd {
    /// End when the line contains this marker (case-insensitive).
    Marker(&'static str),
    /// End at the next blank line (HTML block types 6 and 7).
    BlankLine,
}

/// A recognized HTML block start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HtmlStart {
    end: HtmlEnd,
    /// CommonMark types 1-6 can interrupt a paragraph; type 7 cannot.
    interrupts_paragraph: bool,
}

/// Parser state at a line boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ScanState {
    containers: Vec<Container>,
    leaf: Leaf,
}

/// Snapshot of the scanner at one line start, kept every
/// [`CHECKPOINT_INTERVAL`] blocks so an edit can resume there.
///
/// Every position is stored as a distance back from the checkpoint line
/// start, never as an absolute offset: an edit shifts absolute offsets but
/// not these, so a checkpoint stays valid (and needs no maintenance) when the
/// text before it changes length. The snapshot is complete: restoring it
/// reproduces the scan exactly from that line on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResumeState {
    /// Container stack and leaf at the line start.
    state: ScanState,
    /// The block being built at the line start, if any.
    current: Option<ResumeBlock>,
    /// Distance from the line start back to the open block's start.
    current_start_back: usize,
    /// Distance from the line start back to the open block's end.
    current_end_back: usize,
    /// The open paragraph's last line contained a `|`.
    last_paragraph_line_has_pipe: bool,
    /// Cell count of the open paragraph's last line.
    last_paragraph_cells: usize,
    /// Distance from the line start back to the open paragraph's last line.
    last_paragraph_line_start_back: usize,
    /// Distance from the line start back to the first pending blank line.
    pending_blank_back: Option<usize>,
    /// Distance from the line start forward to the block's first line (0 when
    /// the checkpoint line is the block's first line).
    line_back: usize,
}

/// The open [`Builder`] inside a [`ResumeState`], without its own nested
/// checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResumeBlock {
    id: u64,
    kind: BlockKind,
    leaf: BlockKind,
    containers: ContainerPath,
    convergeable: bool,
}

/// Block being accumulated.
struct Builder {
    id: u64,
    kind: BlockKind,
    leaf: BlockKind,
    start: usize,
    end: usize,
    containers: ContainerPath,
    convergeable: bool,
    /// Scanner snapshot at the block's start line, when a checkpoint was due.
    resume: Option<Box<ResumeState>>,
}

/// Blocks close in source order, including after a table split or trimming
/// blank lines from indented code. One independent forward cursor therefore
/// suffices for all hashes, even if the scanner has read ahead. Seek only
/// once, at the first block of the reparse.
struct BlockReader<'a> {
    chunks: ropey::iter::Chunks<'a>,
    tail: &'a str,
    position: usize,
}

impl<'a> BlockReader<'a> {
    fn new(buffer: &'a TextBuffer, start: usize) -> Self {
        let (mut chunks, offset) = buffer.chunks_at(start);
        let chunk = chunks.next().unwrap_or_default();
        let byte = ropey::str_utils::char_to_byte_idx(chunk, offset);
        Self {
            chunks,
            tail: &chunk[byte..],
            position: start,
        }
    }

    /// Most blocks and separators fit in the current leaf. Borrow that
    /// slice and only copy when the parser needs a contiguous cross-leaf span.
    fn read_to<'b>(&mut self, end: usize, scratch: &'b mut String) -> &'b str
    where
        'a: 'b,
    {
        let remaining = end - self.position;
        if remaining == 0 {
            return "";
        }
        if self.tail.is_empty() {
            self.tail = self.chunks.next().expect("block ends within the buffer");
        }
        let bytes = ropey::str_utils::char_to_byte_idx(self.tail, remaining);
        let (first, tail) = self.tail.split_at(bytes);
        self.tail = tail;
        if !tail.is_empty() {
            self.position = end;
            return first;
        }
        self.position += first.chars().count();
        if self.position == end {
            return first;
        }
        scratch.clear();
        scratch.push_str(first);
        self.until(end, |part| scratch.push_str(part));
        scratch
    }

    fn until(&mut self, end: usize, mut visit: impl FnMut(&str)) {
        debug_assert!(self.position <= end);
        while self.position < end {
            if self.tail.is_empty() {
                self.tail = self.chunks.next().expect("block ends within the buffer");
            }
            let remaining = end - self.position;
            let bytes = ropey::str_utils::char_to_byte_idx(self.tail, remaining);
            let (part, rest) = self.tail.split_at(bytes);
            visit(part);
            self.position += if rest.is_empty() {
                part.chars().count()
            } else {
                remaining
            };
            self.tail = rest;
        }
    }
}

// Only the scanner's open stack changes. Closed blocks and checkpoints
// can share the exact same path, including both indents at each level.
// No allocation for a top-level block or a hit in this small local cache.
type ContainerPath = Option<Arc<[Container]>>;

#[derive(Default)]
struct Paths {
    recent: [ContainerPath; 20],
}

impl Paths {
    fn capture(&mut self, path: &[Container]) -> ContainerPath {
        let last = path.last()?;
        // Bucket by depth and last marker for alternating list/quote
        // levels. Only an exact match can reuse the allocation.
        let kind = match last.kind {
            ContainerKind::BlockQuote => 0,
            ContainerKind::List { ordered, task } => {
                1 + usize::from(ordered) + 2 * usize::from(task)
            }
        };
        let slot = &mut self.recent[(path.len() - 1) % 4 * 5 + kind];
        if slot.as_deref() != Some(path) {
            *slot = Some(Arc::from(path));
        }
        slot.clone()
    }
}

struct Scanner<'a> {
    interactive: bool,
    paths: Paths,
    buffer: &'a TextBuffer,
    state: ScanState,
    blocks: Vec<Block>,
    /// Parallel to `blocks`: whether the block's start state is fully
    /// described by its container path.
    convergeable: Vec<bool>,
    /// Parallel to `blocks`: the scanner snapshot at the block's checkpoint
    /// line, captured every [`CHECKPOINT_INTERVAL`] blocks.
    checkpoints: Vec<Option<Box<ResumeState>>>,
    /// Snapshot captured at the current line start, taken by the open block or
    /// by [`Scanner::start_block`].
    pending_checkpoint: Option<Box<ResumeState>>,
    /// Scanner-local block index of the last captured checkpoint, so one
    /// interval captures once even while a block stays open across lines.
    last_checkpoint_block: Option<usize>,
    next_id: u64,
    current: Option<Builder>,
    /// Leaf state at the start of the current line.
    line_start_leaf: Leaf,
    /// Whether the current line opened, closed or updated a container.
    containers_changed: bool,
    /// The open paragraph's last line contains a `|` (GFM table header test).
    last_paragraph_line_has_pipe: bool,
    /// Cell count of the open paragraph's last line, when it contains a `|`.
    last_paragraph_cells: usize,
    /// Char offset where the open paragraph's last line starts.
    last_paragraph_line_start: usize,
    /// First trailing blank line after indented code, trimmed on close.
    pending_blank: Option<usize>,
    /// Char offset of the current line's start (set at the top of
    /// [`Scanner::process`]).
    current_line_start: usize,
}

impl<'a> Scanner<'a> {
    fn resume(buffer: &'a TextBuffer, containers: Vec<Container>, next_id: u64) -> Self {
        Self {
            buffer,
            interactive: false,
            paths: Paths::default(),
            state: ScanState {
                containers,
                leaf: Leaf::None,
            },
            blocks: Vec::new(),
            convergeable: Vec::new(),
            checkpoints: Vec::new(),
            pending_checkpoint: None,
            last_checkpoint_block: None,
            next_id,
            current: None,
            line_start_leaf: Leaf::None,
            containers_changed: false,
            last_paragraph_line_has_pipe: false,
            last_paragraph_cells: 0,
            last_paragraph_line_start: 0,
            pending_blank: None,
            current_line_start: 0,
        }
    }

    /// Resume with a full checkpoint snapshot taken at `line_start`.
    fn resume_at(
        buffer: &'a TextBuffer,
        checkpoint: ResumeState,
        line_start: usize,
        next_id: u64,
    ) -> Self {
        let current = checkpoint.current.map(|block| Builder {
            id: block.id,
            kind: block.kind,
            leaf: block.leaf,
            start: line_start.saturating_sub(checkpoint.current_start_back),
            end: line_start.saturating_sub(checkpoint.current_end_back),
            containers: block.containers,
            convergeable: block.convergeable,
            // The checkpoint that produced this snapshot is not nested: a
            // resumed open block re-captures its own at the resume line.
            resume: None,
        });
        Self {
            buffer,
            interactive: false,
            paths: Paths::default(),
            state: checkpoint.state,
            blocks: Vec::new(),
            convergeable: Vec::new(),
            checkpoints: Vec::new(),
            pending_checkpoint: None,
            last_checkpoint_block: None,
            next_id,
            current,
            line_start_leaf: Leaf::None,
            containers_changed: false,
            last_paragraph_line_has_pipe: checkpoint.last_paragraph_line_has_pipe,
            last_paragraph_cells: checkpoint.last_paragraph_cells,
            last_paragraph_line_start: line_start
                .saturating_sub(checkpoint.last_paragraph_line_start_back),
            pending_blank: checkpoint
                .pending_blank_back
                .map(|back| line_start.saturating_sub(back)),
            current_line_start: 0,
        }
    }

    /// Snapshot the scanner at a line start (`line_start`), with every
    /// position stored relative to it.
    fn capture(&self, line_start: usize) -> ResumeState {
        ResumeState {
            state: ScanState {
                containers: self.state.containers.clone(),
                leaf: self.state.leaf,
            },
            current: self.current.as_ref().map(|builder| ResumeBlock {
                id: builder.id,
                kind: builder.kind,
                leaf: builder.leaf,
                containers: builder.containers.clone(),
                convergeable: builder.convergeable,
            }),
            current_start_back: self
                .current
                .as_ref()
                .map_or(0, |builder| line_start.saturating_sub(builder.start)),
            current_end_back: self
                .current
                .as_ref()
                .map_or(0, |builder| line_start.saturating_sub(builder.end)),
            last_paragraph_line_has_pipe: self.last_paragraph_line_has_pipe,
            last_paragraph_cells: self.last_paragraph_cells,
            last_paragraph_line_start_back: line_start
                .saturating_sub(self.last_paragraph_line_start),
            pending_blank_back: self
                .pending_blank
                .map(|pending| line_start.saturating_sub(pending)),
            line_back: self
                .current
                .as_ref()
                .map_or(0, |builder| line_start.saturating_sub(builder.start)),
        }
    }

    // Only a closing fence can end top-level literal code. Extend the
    // block through complete lines if neither side of a rope seam contains
    // the delimiter. Check the tail first so a huge unfinished physical
    // line is inspected at most once. Process checkpoint lines normally.
    fn fence_run(&self, chunk: &str, partial: &str) -> Option<usize> {
        let Leaf::Fence { ch, .. } = self.state.leaf else {
            return None;
        };
        if !self.state.containers.is_empty() || self.checkpoint_due() {
            return None;
        }
        let end = memchr::memchr(ch, chunk.as_bytes()).unwrap_or(chunk.len());
        let last = memchr::memrchr(b'\n', &chunk.as_bytes()[..end])?;
        memchr::memchr(ch, partial.as_bytes())
            .is_none()
            .then_some(last + 1)
    }

    /// Scan lines from a known line start. Return true if `stop` accepted
    /// the scanner state and character offset before a subsequent line,
    /// or false when we reached EOF and closed the final block.
    /// With `FENCE_RUNS`, the stop condition must not accept the interior
    /// of an open top-level fence. Both edit convergence tests require
    /// the start of a block. A full scan has no stop condition.
    fn scan_until<const FENCE_RUNS: bool>(
        &mut self,
        mut start: usize,
        source_mode: bool,
        mut stop: impl FnMut(usize, &Scanner<'_>) -> bool,
    ) -> bool {
        // Resume with one rope seek. Borrow complete lines and stitch
        // together just the ones crossing chunks. Test the stop condition
        // *before* reading the next line, which can be arbitrarily long.
        let (chunks, mut skip) = self.buffer.chunks_at(start);
        let mut partial = String::new();
        for mut chunk in chunks {
            if skip != 0 {
                chunk = &chunk[ropey::str_utils::char_to_byte_idx(chunk, skip)..];
                skip = 0;
            }
            if FENCE_RUNS {
                if let Some(through) = self.fence_run(chunk, &partial) {
                    let (run, tail) = chunk.split_at(through);
                    start += partial.chars().count() + run.chars().count();
                    self.append_line(start);
                    partial.clear();
                    chunk = tail;
                }
            }
            for part in chunk.split_inclusive('\n') {
                if !part.ends_with('\n') {
                    partial.push_str(part);
                    continue;
                }
                let raw = if partial.is_empty() {
                    part
                } else {
                    partial.push_str(part);
                    &partial
                };
                start = self.process_raw_line(start, raw, source_mode);
                partial.clear();
                if stop(start, self) {
                    // A resumed open block belongs to the untouched suffix.
                    summarize(self.buffer, &mut self.blocks);
                    return true;
                }
            }
        }
        // A final LF leaves a last, empty line in the buffer.
        self.process_raw_line(start, &partial, source_mode);
        self.finish();
        false
    }

    fn process_raw_line(&mut self, start: usize, raw: &str, source_mode: bool) -> usize {
        let end = start + raw.chars().count();
        let body = raw.strip_suffix('\n').unwrap_or(raw);
        let body = body.strip_suffix('\r').unwrap_or(body);
        self.process_line(start, end, body, source_mode);
        end
    }

    fn finish(&mut self) {
        self.close_current();
        summarize(self.buffer, &mut self.blocks);
    }

    fn close_current(&mut self) {
        // Trailing blank lines belong to indented code only when more code
        // follows; trim them when the block actually ends.
        if let Some(pending) = self.pending_blank.take() {
            if let Some(current) = &mut self.current {
                current.end = pending;
            }
        }
        if let Some(current) = self.current.take() {
            if self.interactive && current.end - current.start > LITERAL_THRESHOLD {
                self.emit_pages(current);
            } else {
                self.emit_block(current, None);
            }
        }
    }

    fn emit_block(&mut self, current: Builder, page: Option<Page>) {
        // Only the block boundaries affect later parsing. Fill the byte
        // summaries together when this scan reaches EOF or converges.
        self.blocks.push(Block {
            id: current.id,
            kind: current.kind,
            leaf: current.leaf,
            content_hash: 0,
            range: current.start..current.end,
            containers: current.containers,
            page,
            has_definition_marker: false,
            definition_relevant: false,
            callout_candidate: false,
            quote_interrupted: false,
            physical_lines: 0,
        });
        self.convergeable.push(current.convergeable);
        self.checkpoints.push(current.resume);
    }

    fn start_block(&mut self, kind: BlockKind, start: usize, end: usize) {
        debug_assert!(self.current.is_none());
        let leaf = kind;
        let kind = public_kind(&self.state, kind);
        let convergeable = !self.containers_changed && self.line_start_leaf == Leaf::None;
        // The checkpoint captured at this line start describes the state
        // before the line, so it is exact only when the block starts at the
        // line start (a table promotion can start a block mid-line) and no
        // other block completed since it was captured.
        let resume = match &self.pending_checkpoint {
            Some(_)
                if start == self.current_line_start
                    && self.blocks.len() == self.last_checkpoint_block.unwrap_or(usize::MAX) =>
            {
                self.pending_checkpoint.take()
            }
            _ => None,
        };
        self.current = Some(Builder {
            id: self.next_id,
            kind,
            leaf,
            start,
            end,
            containers: self.paths.capture(&self.state.containers),
            convergeable,
            resume,
        });
        self.next_id += 1;
    }

    fn append_line(&mut self, end: usize) {
        if let Some(current) = &mut self.current {
            current.end = end;
        }
    }

    fn can_continue_lazily(&self, text: &str, pos: Prefix) -> bool {
        let rest = &text[pos.byte..];
        // A reference definition is paragraph-like for lazy continuation: its
        // title can continue without the container marker, as in pulldown.
        matches!(
            self.state.leaf,
            Leaf::Paragraph | Leaf::ReferenceDefinition(_)
        ) && !is_blank(rest)
            && !starts_new_block(text, pos, true)
    }

    #[cfg(test)]
    fn process(&mut self, line: usize, line_buf: &mut String, source_mode: bool) {
        let start = self.buffer.line_to_char(line).expect("line start");
        let end = self
            .buffer
            .line_to_char(line + 1)
            .unwrap_or_else(|| self.buffer.len_chars());
        if !source_mode {
            assert!(self.buffer.line_into(line, line_buf), "line in range");
        }
        self.process_line(start, end, line_buf, source_mode);
    }

    fn checkpoint_due(&self) -> bool {
        self.blocks.len() % CHECKPOINT_INTERVAL == 0
            && self.last_checkpoint_block != Some(self.blocks.len())
    }

    fn process_line(&mut self, start: usize, end: usize, text: &str, source_mode: bool) {
        // Capture the scanner state where a resume checkpoint is due: every
        // CHECKPOINT_INTERVAL blocks, once per interval even while a block
        // stays open. All positions are stored as distances back from this
        // line start, so the checkpoint survives later edits unchanged.
        self.current_line_start = start;
        let due = self.checkpoint_due();
        self.pending_checkpoint = None;
        if due {
            self.last_checkpoint_block = Some(self.blocks.len());
            let checkpoint = Box::new(self.capture(start));
            match &mut self.current {
                // The open block owns this checkpoint.
                Some(current) => current.resume = Some(checkpoint),
                // A block starting on this line will take it.
                None => self.pending_checkpoint = Some(checkpoint),
            }
        }
        if source_mode {
            // As in the Markdown index, the trailing insertion position
            // after a final LF is owned by the view, not a zero-byte block.
            if start < end {
                self.start_block(BlockKind::SourceLine, start, end);
                self.close_current();
            }
            return;
        }

        let bytes = text.as_bytes();
        self.line_start_leaf = self.state.leaf;
        self.containers_changed = false;

        // 1. Match the containers that are already open.
        let mut pos = Prefix::default();
        let mut matched = 0usize;
        let mut lazy = false;
        let mut new_item = false;
        while matched < self.state.containers.len() {
            let container = self.state.containers[matched];
            match container.kind {
                ContainerKind::BlockQuote => {
                    if let Some((marker, content)) = pos.quote(bytes) {
                        self.containers_changed = true;
                        self.state.containers[matched] =
                            Container::at(ContainerKind::BlockQuote, pos, marker, content);
                        pos = content;
                        matched += 1;
                    } else if self.can_continue_lazily(text, pos) {
                        lazy = true;
                        break;
                    } else {
                        break;
                    }
                }
                ContainerKind::List { ordered, .. } => {
                    let width = usize::from(container.width);
                    let at = pos.indent(bytes, width);
                    let indent = at.column - pos.column;
                    if indent == width || at.byte == bytes.len() {
                        pos = at;
                        matched += 1;
                    } else {
                        // The indentation already scanned for a continuation
                        // also locates a possible sibling. A rule wins over
                        // a bullet even immediately after another item.
                        let sibling = if indent < 4 && !is_thematic_break(&text[at.byte..]) {
                            parse_list_marker(text, at)
                        } else {
                            None
                        };
                        if let Some(marker) = sibling {
                            if marker.ordered != ordered {
                                break;
                            }
                            self.containers_changed = true;
                            let kind = ContainerKind::List {
                                ordered,
                                task: marker.task,
                            };
                            self.state.containers[matched] =
                                Container::at(kind, pos, at, marker.content);
                            pos = marker.content;
                            matched += 1;
                            new_item = true;
                            // A sibling ends the old item's descendants.
                            // Parse any new children against its own prefix.
                            break;
                        } else if self.can_continue_lazily(text, pos) {
                            lazy = true;
                            break;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        // 2. Close containers that no longer continue (lazy paragraph
        //    continuation keeps them open).
        if !lazy && matched < self.state.containers.len() {
            self.containers_changed = true;
            self.state.containers.truncate(matched);
            if self.state.leaf != Leaf::None {
                self.close_current();
                self.state.leaf = Leaf::None;
            }
        }
        if new_item {
            self.close_current();
            self.state.leaf = Leaf::None;
        }

        let content = &text[pos.byte..];

        // 3. Continue the leaf that is open, if any.
        match self.state.leaf {
            Leaf::Fence { ch, len } => {
                if pos
                    .marker(bytes)
                    .is_some_and(|p| fence_close(&text[p.byte..], ch, len))
                {
                    self.append_line(end);
                    self.close_current();
                    self.state.leaf = Leaf::None;
                } else {
                    self.append_line(end);
                }
                return;
            }
            Leaf::Html(html_end) => {
                if html_end == HtmlEnd::BlankLine && is_blank(content) {
                    self.close_current();
                    self.state.leaf = Leaf::None;
                } else {
                    self.append_line(end);
                    if html_ends(content, html_end) {
                        self.close_current();
                        self.state.leaf = Leaf::None;
                    }
                }
                return;
            }
            Leaf::IndentedCode => {
                if is_blank(content) {
                    if self.pending_blank.is_none() {
                        self.pending_blank = Some(start);
                    }
                    self.append_line(end);
                    return;
                }
                if pos.marker(bytes).is_none() {
                    self.pending_blank = None;
                    self.append_line(end);
                    return;
                }
                if let (Some(pending), Some(current)) =
                    (self.pending_blank.take(), &mut self.current)
                {
                    current.end = pending;
                }
                self.close_current();
                self.state.leaf = Leaf::None;
            }
            Leaf::Table => {
                // pulldown keeps a table open over any non-blank line that is
                // not a block start - a pipe-less line is just a one-cell row.
                if !is_blank(content) && !starts_new_block(text, pos, false) {
                    self.append_line(end);
                    return;
                }
                self.close_current();
                self.state.leaf = Leaf::None;
            }
            Leaf::ReferenceDefinition(state) => {
                let line = if is_blank(content) {
                    RefDefLine::Stop
                } else {
                    refdef_line(state, text, pos)
                };
                match line {
                    RefDefLine::Continue(next) => {
                        self.append_line(end);
                        self.state.leaf = Leaf::ReferenceDefinition(next);
                        return;
                    }
                    RefDefLine::Finish => {
                        self.append_line(end);
                        self.close_current();
                        self.state.leaf = Leaf::None;
                        return;
                    }
                    RefDefLine::Stop => {
                        self.close_current();
                        self.state.leaf = Leaf::None;
                    }
                }
            }
            _ => {}
        }

        // 4. Blank line: ends paragraphs and tables, keeps containers.
        if is_blank(content) {
            if new_item && self.current.is_none() {
                self.start_block(BlockKind::Paragraph, start, end);
                self.append_line(end);
                self.close_current();
            } else {
                self.close_current();
                self.state.leaf = Leaf::None;
            }
            return;
        }

        // 5. Open new containers (blockquote first, then lists; a thematic
        //    break or a setext underline wins over a list marker).
        let after = loop {
            let at = pos.indent(bytes, 4);
            if at.column == pos.column + 4 {
                break at;
            }
            let after = &text[at.byte..];
            if after.starts_with('>') {
                self.close_current();
                self.state.leaf = Leaf::None;
                self.containers_changed = true;
                let content = at.ascii(1).indent(bytes, 1);
                self.state.containers.push(Container::at(
                    ContainerKind::BlockQuote,
                    pos,
                    at,
                    content,
                ));
                pos = content;
                continue;
            }
            // No other byte can start a list. Leave ordinary prose and
            // every non-list marker to the leaf parser below.
            if !matches!(
                after.as_bytes().first(),
                Some(b'-' | b'+' | b'*' | b'0'..=b'9')
            ) {
                break at;
            }
            // Enter then Tab leaves a marker with a separator and no
            // content yet. In Kern keep that child editable instead of
            // promoting its parent to a Setext heading. Strict indexing,
            // unspaced "-" underlines and top-level paragraphs stay literal.
            let editing_child = self.interactive
                && self.state.leaf == Leaf::Paragraph
                && matches!(
                    self.state.containers.last().map(|c| c.kind),
                    Some(ContainerKind::List { .. })
                )
                && after.ends_with([' ', '\t']);
            if self.state.leaf == Leaf::Paragraph && !editing_child && setext_level(after).is_some()
            {
                break at;
            }
            if is_thematic_break(after) {
                break at;
            }
            if let Some(marker) = parse_list_marker(text, at) {
                // CommonMark: a list interrupts a paragraph only if the item
                // is non-empty and an ordered list starts at 1.
                if self.state.leaf == Leaf::Paragraph
                    && !marker_interrupts_paragraph(&marker, text)
                    && !(editing_child && marker.content.byte == bytes.len())
                {
                    break at;
                }
                self.close_current();
                self.state.leaf = Leaf::None;
                self.containers_changed = true;
                let kind = ContainerKind::List {
                    ordered: marker.ordered,
                    task: marker.task,
                };
                self.state
                    .containers
                    .push(Container::at(kind, pos, at, marker.content));
                pos = marker.content;
                continue;
            }
            break at;
        };

        // 6. Start or continue a leaf.
        let indent = after.column - pos.column;
        let body = &text[after.byte..];

        if indent < 4 {
            if let Some(level) = atx_heading(body) {
                self.close_current();
                self.state.leaf = Leaf::None;
                self.start_block(BlockKind::AtxHeading(level), start, end);
                self.append_line(end);
                self.close_current();
                return;
            }
            if let Some((ch, len)) = fence_open(body) {
                self.close_current();
                self.state.leaf = Leaf::Fence { ch, len };
                self.start_block(BlockKind::FencedCode, start, end);
                self.append_line(end);
                return;
            }
            // A bare br is a rendered separator, including the placeholder
            // above a nested list. Strict mode retains HTML block type 7.
            if let Some(html) = html_start(body)
                .filter(|_| !self.interactive || !crate::decoration::standalone_break(body))
            {
                // Type 7 cannot interrupt a paragraph; types 1-6 can.
                if self.state.leaf != Leaf::Paragraph || html.interrupts_paragraph {
                    self.close_current();
                    self.state.leaf = Leaf::Html(html.end);
                    self.start_block(BlockKind::HtmlBlock, start, end);
                    self.append_line(end);
                    if html_ends(body, html.end) {
                        self.close_current();
                        self.state.leaf = Leaf::None;
                    }
                    return;
                }
            }
            // A setext underline cannot be a lazy continuation line of a
            // block quote or list item (CommonMark example 93).
            if self.state.leaf == Leaf::Paragraph && !lazy {
                if let Some(level) = setext_level(body) {
                    if let Some(current) = &mut self.current {
                        current.kind = public_kind(&self.state, BlockKind::SetextHeading(level));
                        current.leaf = BlockKind::SetextHeading(level);
                    }
                    self.append_line(end);
                    self.close_current();
                    self.state.leaf = Leaf::None;
                    return;
                }
            }
            if is_thematic_break(body) {
                self.close_current();
                self.state.leaf = Leaf::None;
                self.start_block(BlockKind::ThematicBreak, start, end);
                self.append_line(end);
                self.close_current();
                return;
            }
            if self.state.leaf != Leaf::Paragraph && is_reference_definition(body) {
                self.close_current();
                self.state.leaf = Leaf::None;
                self.start_block(BlockKind::ReferenceDefinition, start, end);
                self.append_line(end);
                // The definition may continue on later lines (title on the
                // next line, multi-line title), so keep the block open while
                // pulldown would still consider those lines part of it.
                match refdef_first_line(after_destination(body).unwrap_or("")) {
                    RefDefLine::Continue(next) => {
                        self.state.leaf = Leaf::ReferenceDefinition(next);
                    }
                    RefDefLine::Finish | RefDefLine::Stop => self.close_current(),
                }
                return;
            }
            if self.state.leaf == Leaf::Paragraph
                && self.last_paragraph_line_has_pipe
                && is_table_delimiter(body)
                && cell_count(body) == self.last_paragraph_cells
            {
                self.promote_paragraph_to_table(end);
                return;
            }
        }

        if indent >= 4 && self.state.leaf != Leaf::Paragraph {
            self.close_current();
            self.state.leaf = Leaf::IndentedCode;
            self.start_block(BlockKind::IndentedCode, start, end);
            self.append_line(end);
            return;
        }

        if self.state.leaf == Leaf::Paragraph {
            self.append_line(end);
        } else {
            self.close_current();
            self.state.leaf = Leaf::Paragraph;
            self.start_block(BlockKind::Paragraph, start, end);
            self.append_line(end);
        }
        self.last_paragraph_line_start = start;
        self.last_paragraph_line_has_pipe = body.contains('|');
        self.last_paragraph_cells = if self.last_paragraph_line_has_pipe {
            if self.interactive {
                cell_count(body)
            } else {
                split_cells(body).count()
            }
        } else {
            0
        };
    }

    /// Turn the open paragraph into a table: the header row is the paragraph's
    /// last line, so a multi-line paragraph is split there.
    fn promote_paragraph_to_table(&mut self, end: usize) {
        let table_kind = public_kind(&self.state, BlockKind::Table);
        let header_start = self.last_paragraph_line_start;
        let paragraph_start = self.current.as_ref().map(|current| current.start);
        if let (Some(paragraph_start), Some(current)) = (paragraph_start, &mut self.current) {
            if paragraph_start < header_start {
                current.end = header_start;
                self.close_current();
                self.start_block(BlockKind::Table, header_start, end);
                self.append_line(end);
                self.state.leaf = Leaf::Table;
                return;
            }
        }
        if let Some(current) = &mut self.current {
            current.kind = table_kind;
            current.leaf = BlockKind::Table;
        }
        self.append_line(end);
        self.state.leaf = Leaf::Table;
    }
}

/// Whether `scanner`'s parser state at line start `line_start` equals the
/// stored checkpoint state.
///
/// The comparison covers every field that influences the rest of the parse:
/// the container stack and open leaf, the open block builder (kind, leaf,
/// containers, convergeability and its block-relative extents), and the
/// paragraph scratch fields. Block ids are excluded: they identify output, not
/// parse state, and an incrementally reparsed region legitimately assigns new
/// ones.
fn checkpoint_matches(scanner: &Scanner<'_>, checkpoint: &ResumeState, line_start: usize) -> bool {
    if scanner.state != checkpoint.state {
        return false;
    }
    match (&scanner.current, &checkpoint.current) {
        (None, None) => {}
        (Some(current), Some(stored)) => {
            if current.kind != stored.kind
                || current.leaf != stored.leaf
                || current.containers != stored.containers
                || current.convergeable != stored.convergeable
                || line_start.saturating_sub(current.start) != checkpoint.current_start_back
                || line_start.saturating_sub(current.end) != checkpoint.current_end_back
            {
                return false;
            }
        }
        _ => return false,
    }
    scanner.last_paragraph_line_has_pipe == checkpoint.last_paragraph_line_has_pipe
        && scanner.last_paragraph_cells == checkpoint.last_paragraph_cells
        && line_start.saturating_sub(scanner.last_paragraph_line_start)
            == checkpoint.last_paragraph_line_start_back
        && scanner
            .pending_blank
            .map(|pending| line_start.saturating_sub(pending))
            == checkpoint.pending_blank_back
}

#[cfg(test)]
fn full_scan(
    buffer: &TextBuffer,
    source_mode: bool,
) -> (Vec<Block>, Vec<bool>, Vec<Option<Box<ResumeState>>>) {
    scan_document(buffer, source_mode, false)
}

fn scan_document(
    buffer: &TextBuffer,
    source_mode: bool,
    interactive: bool,
) -> (Vec<Block>, Vec<bool>, Vec<Option<Box<ResumeState>>>) {
    let mut scanner = Scanner::resume(buffer, Vec::new(), 0);
    scanner.interactive = interactive;
    if interactive && source_mode && buffer.len_chars() > LITERAL_THRESHOLD {
        scanner.emit_source_pages(0..buffer.len_chars());
        return (scanner.blocks, scanner.convergeable, scanner.checkpoints);
    }
    let reserve = if source_mode {
        buffer.len_lines()
    } else {
        (buffer.len_lines() / 2).min(65_536)
    };
    scanner.blocks.reserve(reserve);
    scanner.convergeable.reserve(reserve);
    scanner.checkpoints.reserve(reserve);
    scanner.scan_until::<true>(0, source_mode, |_, _| false);
    (scanner.blocks, scanner.convergeable, scanner.checkpoints)
}

/// FNV-1a 64 over `bytes`.
///
/// Chosen for the per-block content hash: one multiply and xor per byte, no
/// table, no allocation beyond the caller's slice, and good avalanche for
/// short inputs. It is a hash, not a checksum: a 64-bit collision is possible
/// with probability 2^-64 per compared pair. Shared with the definition map's
/// epochs and fingerprint.
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    fnv1a64_update(FNV_OFFSET_BASIS, bytes)
}

/// Continue an FNV-1a 64 hash over `bytes`.
fn fnv1a64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;

fn public_kind(state: &ScanState, leaf: BlockKind) -> BlockKind {
    match state.containers.first().map(|container| container.kind) {
        Some(ContainerKind::BlockQuote) => BlockKind::BlockQuote,
        Some(ContainerKind::List { ordered, task }) => match (task, ordered) {
            (true, _) => BlockKind::TaskList,
            (false, true) => BlockKind::OrderedList,
            (false, false) => BlockKind::UnorderedList,
        },
        None => leaf,
    }
}

// ---------------------------------------------------------------------------
// Line-level helpers
// ---------------------------------------------------------------------------

pub(crate) fn skip_spaces(bytes: &[u8], mut pos: usize, max: usize) -> usize {
    let mut count = 0;
    while count < max && bytes.get(pos) == Some(&b' ') {
        pos += 1;
        count += 1;
    }
    pos
}

pub(crate) fn is_blank(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

pub(crate) fn atx_heading(text: &str) -> Option<u8> {
    let bytes = text.as_bytes();
    let mut level = 0usize;
    while level < 6 && bytes.get(level) == Some(&b'#') {
        level += 1;
    }
    if level == 0 {
        return None;
    }
    match bytes.get(level) {
        None | Some(b' ' | b'\t') => Some(level as u8),
        _ => None,
    }
}

/// The verbatim body of one top-level fenced block, without opening and
/// closing lines. A shorter run inside a longer fence is regular content.
pub fn fenced_code_body(source: &str) -> Option<&str> {
    let (open, body) = source.split_once('\n')?;
    let (ch, len) = fence_open(open.trim_start_matches(' '))?;
    let end = body.strip_suffix('\n').unwrap_or(body);
    let last = end.rfind('\n').map_or(0, |pos| pos + 1);
    let line = end[last..].trim_end_matches('\r');
    let candidate = line.trim_start_matches(' ');
    if line.len() - candidate.len() <= 3 && fence_close(candidate, ch, len) {
        Some(&body[..last])
    } else {
        Some(body)
    }
}

pub(crate) fn fence_open(text: &str) -> Option<(u8, usize)> {
    let bytes = text.as_bytes();
    let ch = *bytes.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let mut len = 0;
    while bytes.get(len) == Some(&ch) {
        len += 1;
    }
    if len < 3 {
        return None;
    }
    // A backtick fence's info string may not contain backticks.
    if ch == b'`' && text[len..].contains('`') {
        return None;
    }
    Some((ch, len))
}

pub(crate) fn fence_close(text: &str, ch: u8, open_len: usize) -> bool {
    let bytes = text.as_bytes();
    let mut len = 0;
    while bytes.get(len) == Some(&ch) {
        len += 1;
    }
    len >= open_len && text[len..].chars().all(|c| c == ' ' || c == '\t')
}

pub(crate) fn is_thematic_break(text: &str) -> bool {
    if text.len() < 3 || !matches!(text.as_bytes()[0], b'-' | b'*' | b'_') {
        return false;
    }
    let mut marker = None;
    let mut count = 0usize;
    for ch in text.bytes() {
        match ch {
            b' ' | b'\t' => continue,
            b'-' | b'*' | b'_' => {
                if marker.is_some_and(|prev| prev != ch) {
                    return false;
                }
                marker = Some(ch);
                count += 1;
            }
            _ => return false,
        }
    }
    count >= 3
}

pub(crate) fn setext_level(text: &str) -> Option<u8> {
    if !matches!(text.as_bytes().first(), Some(b'-' | b'=')) {
        return None;
    }
    let trimmed = text.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().all(|ch| ch == '=') {
        Some(1)
    } else if trimmed.chars().all(|ch| ch == '-') {
        Some(2)
    } else {
        None
    }
}

pub(crate) struct ListMarker {
    pub(crate) ordered: bool,
    /// Ordered-list start number (0 for bullets).
    pub(crate) start: u64,
    pub(crate) task: bool,
    pub(crate) content: Prefix,
}

pub(crate) fn parse_list_marker(text: &str, pos: Prefix) -> Option<ListMarker> {
    let bytes = text.as_bytes();
    let mut i = pos.byte;
    let mut start = 0u64;
    let ordered = match bytes.get(i) {
        Some(b'-' | b'+' | b'*') => {
            i += 1;
            false
        }
        Some(ch) if ch.is_ascii_digit() => {
            let digits_start = i;
            while matches!(bytes.get(i), Some(ch) if ch.is_ascii_digit()) && i - digits_start < 9 {
                i += 1;
            }
            start = text[digits_start..i].parse().unwrap_or(1);
            match bytes.get(i) {
                Some(b'.' | b')') => i += 1,
                _ => return None,
            }
            true
        }
        _ => return None,
    };
    // The marker must be followed by whitespace or the end of the line.
    match bytes.get(i) {
        None => {}
        Some(b' ' | b'\t') => {}
        _ => return None,
    }
    let end = pos.ascii(i - pos.byte);
    let mut content = end.indent(bytes, 5);
    // Empty items establish one padding column, even with no space
    // after the bullet. Five columns or more leave the excess for code.
    if content.byte == bytes.len() {
        // Keep all trailing whitespace in the rendered marker, while
        // requiring just one padding column on the next line.
        content.column = end.column + 1;
        content.extra = 0;
    } else if content.column >= end.column + 5 {
        content = end.indent(bytes, 1);
    }
    let task = content.extra == 0 && is_task_marker(&text[content.byte..]);
    Some(ListMarker {
        ordered,
        start,
        task,
        content,
    })
}

/// CommonMark: a list interrupts a paragraph only when the item is not empty
/// and an ordered list starts at 1.
fn marker_interrupts_paragraph(marker: &ListMarker, text: &str) -> bool {
    let empty = is_blank(&text[marker.content.byte..]);
    !empty && (!marker.ordered || marker.start == 1)
}

pub(crate) fn is_task_marker(text: &str) -> bool {
    let bytes = text.as_bytes();
    matches!(
        bytes,
        [b'[', b' ', b']', ..] | [b'[', b'x' | b'X', b']', ..]
    ) && matches!(bytes.get(3), None | Some(b' ' | b'\t'))
}

/// What one line contributes to an open reference-definition block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefDefLine {
    /// The line belongs to the definition and it continues.
    Continue(RefDefState),
    /// The line belongs to the definition and ends it.
    Finish,
    /// The line starts a new block; the definition ended before it.
    Stop,
}

/// Whether `text` starts a link reference definition (`[label]: dest`).
///
/// This follows pulldown-cmark's grammar for the label, the destination and
/// the tail: a label has no unescaped `[`, is closed by `]`, is followed by
/// `:`, a destination must follow (an empty destination is only valid as
/// `<>`), and after the destination (and an optional title) only whitespace
/// may remain on the line. `[TODO]: fix this later` is therefore a paragraph,
/// not a definition.
fn is_reference_definition(text: &str) -> bool {
    after_destination(text).is_some_and(definition_tail_is_valid)
}

/// Whether what follows a definition's destination is a valid tail.
///
/// Nothing, whitespace, or an optional title. A title that does not close on
/// this line may continue on the next one - [`refdef_line`] tracks it - so an
/// unclosed title opener is accepted here; anything else after a complete
/// destination or title makes the line a paragraph.
fn definition_tail_is_valid(after_destination: &str) -> bool {
    let rest = after_destination.trim_start_matches([' ', '\t']);
    match rest.as_bytes().first() {
        None => true,
        Some(&open @ (b'"' | b'\'' | b'(')) => {
            let close = if open == b'(' { b')' } else { open };
            match title_end(&rest[1..], close) {
                Some(end) => rest[end + 2..].trim_matches([' ', '\t', '\r']).is_empty(),
                // The title continues on a later line.
                None => true,
            }
        }
        Some(_) => false,
    }
}

/// The text after a definition's `[label]: destination`, or `None` when
/// `text` does not start a link reference definition.
fn after_destination(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut i = 1;
    let mut codepoints = 0usize;
    loop {
        match *bytes.get(i)? {
            b'\\' => {
                bytes.get(i + 1)?;
                i += 2;
                codepoints += 2;
            }
            b'[' => return None,
            b']' => break,
            _ => {
                i += 1;
                codepoints += 1;
            }
        }
        if codepoints > 999 {
            return None;
        }
    }
    if codepoints == 0 || bytes.get(i + 1) != Some(&b':') {
        return None;
    }
    // A label must contain at least one non-whitespace character.
    if text[1..i]
        .chars()
        .all(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c'))
    {
        return None;
    }
    scan_destination(&text[i + 2..])
}

/// The text after a link destination parsed from `text`, or `None` when no
/// valid destination starts it.
fn scan_destination(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while matches!(bytes.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    match *bytes.get(i)? {
        b'<' => {
            i += 1;
            loop {
                match *bytes.get(i)? {
                    b'>' => return Some(&text[i + 1..]),
                    b'<' | b'\n' | b'\r' => return None,
                    b'\\' => i += 2,
                    _ => i += 1,
                }
            }
        }
        _ => {
            let start = i;
            let mut parens = 0isize;
            while let Some(&byte) = bytes.get(i) {
                match byte {
                    b' ' | b'\t' | b'\n' | b'\r' => break,
                    // A trailing backslash is literal, as is one
                    // before whitespace or any non-punctuation byte.
                    b'\\' if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
                        i += 2;
                        continue;
                    }
                    b'(' => parens += 1,
                    b')' => {
                        parens -= 1;
                        if parens < 0 {
                            return None;
                        }
                    }
                    byte if byte < 0x20 => return None,
                    _ => {}
                }
                i += 1;
            }
            (i > start && parens == 0).then(|| &text[i..])
        }
    }
}

/// State after the first line of a definition: open a title if the line has
/// one, otherwise wait for a possible title on the next line.
fn refdef_first_line(after_destination: &str) -> RefDefLine {
    let rest = after_destination.trim_start_matches([' ', '\t']);
    match rest.as_bytes().first() {
        Some(&open @ (b'"' | b'\'' | b'(')) => {
            let close = if open == b'(' { b')' } else { open };
            if title_closes(&rest[1..], close) {
                RefDefLine::Finish
            } else {
                RefDefLine::Continue(RefDefState::Title(close))
            }
        }
        _ => RefDefLine::Continue(RefDefState::AfterDestination),
    }
}

/// What `content` (a line after its containers) contributes to a definition
/// in `state`.
fn refdef_line(state: RefDefState, text: &str, pos: Prefix) -> RefDefLine {
    let content = &text[pos.byte..];
    match state {
        RefDefState::AfterDestination => {
            let rest = content.trim_start_matches([' ', '\t']);
            match rest.as_bytes().first() {
                Some(&open @ (b'"' | b'\'' | b'(')) => {
                    let close = if open == b'(' { b')' } else { open };
                    if title_closes(&rest[1..], close) {
                        RefDefLine::Finish
                    } else {
                        RefDefLine::Continue(RefDefState::Title(close))
                    }
                }
                _ => RefDefLine::Stop,
            }
        }
        RefDefState::Title(close) => {
            if title_closes(content, close) {
                RefDefLine::Finish
            } else if starts_new_block(text, pos, false) {
                RefDefLine::Stop
            } else {
                RefDefLine::Continue(RefDefState::Title(close))
            }
        }
    }
}

/// Whether `text` contains `close` outside a backslash escape.
fn title_closes(text: &str, close: u8) -> bool {
    title_end(text, close).is_some()
}

/// Byte offset of the first `close` in `text` outside a backslash escape.
fn title_end(text: &str, close: u8) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'\\' => i += 2,
            _ if byte == close => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn html_start(text: &str) -> Option<HtmlStart> {
    // This runs on ordinary lines as well. Only a tag's short ASCII
    // name needs a case-insensitive comparison.
    if !text.starts_with('<') {
        return None;
    }
    if text.starts_with("<!--") {
        return Some(HtmlStart {
            end: HtmlEnd::Marker("-->"),
            interrupts_paragraph: true,
        });
    }
    if text.starts_with("<?") {
        return Some(HtmlStart {
            end: HtmlEnd::Marker("?>"),
            interrupts_paragraph: true,
        });
    }
    if text.starts_with("<![CDATA[") {
        return Some(HtmlStart {
            end: HtmlEnd::Marker("]]>"),
            interrupts_paragraph: true,
        });
    }
    if text.starts_with("<!") {
        return Some(HtmlStart {
            end: HtmlEnd::Marker(">"),
            interrupts_paragraph: true,
        });
    }
    let (tag, after) = html_tag_name(text)?;
    if matches!(
        text.as_bytes().get(after),
        None | Some(b' ' | b'\t' | b'>' | b'/')
    ) {
        if !text.starts_with("</") {
            for (name, marker) in [
                ("script", "</script>"),
                ("pre", "</pre>"),
                ("style", "</style>"),
                ("textarea", "</textarea>"),
            ] {
                if tag.eq_ignore_ascii_case(name) {
                    return Some(HtmlStart {
                        end: HtmlEnd::Marker(marker),
                        interrupts_paragraph: true,
                    });
                }
            }
        }
        if HTML_BLOCK_TAGS
            .iter()
            .any(|name| tag.eq_ignore_ascii_case(name))
        {
            return Some(HtmlStart {
                end: HtmlEnd::BlankLine,
                interrupts_paragraph: true,
            });
        }
    }
    // Type 7: a complete open or closing tag alone on the line. It cannot
    // interrupt a paragraph.
    if complete_tag_alone(text, after) {
        return Some(HtmlStart {
            end: HtmlEnd::BlankLine,
            interrupts_paragraph: false,
        });
    }
    None
}

/// Tag name and the byte offset just past it, for text starting with `<`.
fn html_tag_name(text: &str) -> Option<(&str, usize)> {
    if !text.starts_with('<') {
        return None;
    }
    let mut i = 1; // skip '<'
    if text.as_bytes().get(i) == Some(&b'/') {
        i += 1;
    }
    let start = i;
    if !text
        .as_bytes()
        .get(i)
        .is_some_and(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    while text
        .as_bytes()
        .get(i)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    {
        i += 1;
    }
    Some((&text[start..i], i))
}

/// Whether the line is exactly one complete open or closing tag (plus
/// trailing whitespace), ignoring `>` inside quoted attribute values.
fn complete_tag_alone(text: &str, mut i: usize) -> bool {
    let mut quote = None;
    while let Some(ch) = text[i..].chars().next() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => {
                    return text[i + 1..].chars().all(|c| c == ' ' || c == '\t');
                }
                _ => {}
            },
        }
        i += ch.len_utf8();
    }
    false
}

fn html_ends(text: &str, end: HtmlEnd) -> bool {
    match end {
        HtmlEnd::Marker(marker) if marker.starts_with("</") => {
            text.match_indices("</").any(|(at, _)| {
                text.as_bytes()
                    .get(at..at + marker.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(marker.as_bytes()))
            })
        }
        HtmlEnd::Marker(marker) => text.contains(marker),
        HtmlEnd::BlankLine => false,
    }
}

const HTML_BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

fn split_cells(text: &str) -> impl Iterator<Item = &str> {
    let trimmed = text.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed.split('|')
}

/// Keep the same separators for header recognition, inline parsing and
/// cell decoration. A backtick run is protective only when matched, and
/// escaped delimiters, including those inside a code span, stay literal.
pub fn table_pipes(text: &str, mut visit: impl FnMut(usize, bool)) {
    use pulldown_cmark::{Event, Parser};
    let mut code = text.contains('`').then(|| {
        Parser::new(text)
            .into_offset_iter()
            .filter_map(|(event, range)| matches!(event, Event::Code(_)).then_some(range))
            .peekable()
    });
    for (at, _) in text.match_indices('|') {
        if text.as_bytes()[..at]
            .iter()
            .rev()
            .take_while(|&&b| b == b'\\')
            .count()
            % 2
            == 1
        {
            continue;
        }
        let protected = code.as_mut().is_some_and(|spans| {
            while spans.peek().is_some_and(|r| r.end <= at) {
                spans.next();
            }
            spans.peek().is_some_and(|r| r.start <= at)
        });
        visit(at, protected);
    }
}

fn cell_count(text: &str) -> usize {
    if !text.contains(['`', '\\']) {
        return split_cells(text).count();
    }
    let text = text.trim();
    let mut n = 1;
    table_pipes(text, |at, code| {
        if !code && at != 0 && at + 1 < text.len() {
            n += 1;
        }
    });
    n
}

pub(crate) fn is_table_delimiter(text: &str) -> bool {
    if !text.contains('|') {
        return false;
    }
    split_cells(text).all(|cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.chars().all(|ch| ch == '-')
    })
}

/// Whether `text` would start a new block, for lazy-continuation and table
/// continuation decisions.
///
/// `in_paragraph` enables the CommonMark interruption rules: type-7 HTML and
/// non-qualifying list items do not interrupt a paragraph, and a setext
/// underline is never a lazy-continuation boundary.
fn starts_new_block(text: &str, pos: Prefix, in_paragraph: bool) -> bool {
    let Some(p) = pos.marker(text.as_bytes()) else {
        return false;
    };
    let rest = &text[p.byte..];
    atx_heading(rest).is_some()
        || fence_open(rest).is_some()
        || is_thematic_break(rest)
        || parse_list_marker(text, p)
            .is_some_and(|marker| !in_paragraph || marker_interrupts_paragraph(&marker, text))
        || rest.starts_with('>')
        || html_start(rest).is_some_and(|html| !in_paragraph || html.interrupts_paragraph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(text: &str) -> BlockIndex {
        BlockIndex::new(text)
    }

    fn kinds(index: &BlockIndex) -> Vec<BlockKind> {
        index.blocks().iter().map(|block| block.kind).collect()
    }

    fn sources(index: &BlockIndex) -> Vec<String> {
        index
            .blocks()
            .iter()
            .map(|block| index.text_buffer().slice(block.range.clone()))
            .collect()
    }

    fn containers(index: &BlockIndex) -> Vec<Vec<Container>> {
        (0..index.blocks().len())
            .map(|i| index.block_containers(i).expect("containers").to_vec())
            .collect()
    }

    /// Blocks must be ordered, in range and non-overlapping.
    fn assert_valid(index: &BlockIndex) {
        let len = index.text_buffer().len_chars();
        let mut previous_end = 0usize;
        for block in index.blocks() {
            assert!(
                block.range.start <= block.range.end,
                "inverted range {:?}",
                block.range
            );
            assert!(
                block.range.end <= len,
                "range {:?} out of document",
                block.range
            );
            assert!(
                previous_end <= block.range.start,
                "blocks overlap at {:?}",
                block.range
            );
            previous_end = block.range.end;
        }
    }

    #[test]
    fn empty_document_has_no_blocks() {
        let index = index("");
        assert!(index.blocks().is_empty());
        assert!(index.full_parse().is_empty());
        assert_valid(&index);
    }

    #[test]
    fn paragraphs_merge_lines_and_split_on_blank_lines() {
        let index = index("alpha\nbeta\n\ngamma\n");
        assert_eq!(kinds(&index), vec![BlockKind::Paragraph; 2]);
        assert_eq!(sources(&index), vec!["alpha\nbeta\n", "gamma\n"]);
        assert_valid(&index);
    }

    #[test]
    fn atx_headings_carry_their_level() {
        let index = index("# one\n\n### three\n\n###### six\n\n####### seven\n");
        assert_eq!(
            kinds(&index),
            vec![
                BlockKind::AtxHeading(1),
                BlockKind::AtxHeading(3),
                BlockKind::AtxHeading(6),
                BlockKind::Paragraph,
            ]
        );
        assert_valid(&index);
    }

    #[test]
    fn setext_headings_promote_paragraphs() {
        let index = index("title\n=====\n\nsubtitle\n---\n\nplain\n");
        assert_eq!(
            kinds(&index),
            vec![
                BlockKind::SetextHeading(1),
                BlockKind::SetextHeading(2),
                BlockKind::Paragraph,
            ]
        );
        assert_eq!(
            sources(&index),
            vec!["title\n=====\n", "subtitle\n---\n", "plain\n"]
        );
    }

    #[test]
    fn setext_underline_can_follow_a_multi_line_paragraph() {
        let index = index("first\nsecond\n===\n");
        assert_eq!(kinds(&index), vec![BlockKind::SetextHeading(1)]);
        assert_eq!(sources(&index), vec!["first\nsecond\n===\n"]);
    }

    #[test]
    fn setext_underline_cannot_be_a_lazy_continuation() {
        // CommonMark example 93: the underline never matches the quote prefix,
        // so it is paragraph text, not a heading.
        for text in ["> foo\nbar\n===\n", "- foo\nbar\n===\n"] {
            let index = index(text);
            assert!(
                index
                    .blocks()
                    .iter()
                    .all(|block| !matches!(block.leaf, BlockKind::SetextHeading(_))),
                "{text:?}: {:?}",
                kinds(&index)
            );
        }
        // A marked underline is still a heading inside the container.
        let index = index("> foo\n> ===\n");
        assert_eq!(index.blocks()[0].leaf, BlockKind::SetextHeading(1));
    }

    #[test]
    fn markers_more_than_three_columns_past_the_content_are_not_items() {
        // CommonMark example 312: `    - e` continues item d's paragraph.
        let shallow = index("- a\n - b\n  - c\n   - d\n    - e\n");
        let last = shallow.blocks().last().expect("blocks");
        assert_eq!(last.leaf, BlockKind::Paragraph);
        assert_eq!(last.container_path().len(), 1);
        assert_eq!(shallow.text_buffer().char_to_line(last.range.start), 3);
        // CommonMark example 313: `    3. c` is indented code after a blank line.
        let deep = index("1. a\n\n  2. b\n\n    3. c\n");
        let last = deep.blocks().last().expect("blocks");
        assert_eq!(last.leaf, BlockKind::IndentedCode);
    }

    #[test]
    fn thematic_breaks_are_recognized_before_list_markers() {
        let index = index("---\n\n***\n\n___\n\n- - -\n");
        assert_eq!(kinds(&index), vec![BlockKind::ThematicBreak; 4]);
        assert_valid(&index);
    }

    #[test]
    fn fenced_code_spans_until_the_matching_fence() {
        let text = "```rust\n# not a heading\n```\n\n~~~\n```\nlonger:\n~~~~\n\npara\n";
        let index = index(text);
        assert_eq!(
            kinds(&index),
            vec![
                BlockKind::FencedCode,
                BlockKind::FencedCode,
                BlockKind::Paragraph,
            ]
        );
        assert_eq!(
            sources(&index),
            vec![
                "```rust\n# not a heading\n```\n",
                "~~~\n```\nlonger:\n~~~~\n",
                "para\n",
            ]
        );
    }

    #[test]
    fn unclosed_fence_runs_to_end_of_document() {
        let index = index("```\ncode\n\nstill code\n");
        assert_eq!(kinds(&index), vec![BlockKind::FencedCode]);
        assert_eq!(sources(&index), vec!["```\ncode\n\nstill code\n"]);
    }

    #[test]
    fn indented_code_drops_trailing_blank_lines() {
        let index = index("    code\n    more\n\ntext\n");
        assert_eq!(
            kinds(&index),
            vec![BlockKind::IndentedCode, BlockKind::Paragraph]
        );
        assert_eq!(sources(&index), vec!["    code\n    more\n", "text\n"]);
    }

    #[test]
    fn lists_split_on_items_and_classify_their_flavor() {
        let index = index("- one\n- two\n\n1. first\n2. second\n\n- [ ] todo\n- [x] done\n");
        assert_eq!(
            kinds(&index),
            vec![
                BlockKind::UnorderedList,
                BlockKind::UnorderedList,
                BlockKind::OrderedList,
                BlockKind::OrderedList,
                BlockKind::TaskList,
                BlockKind::TaskList,
            ]
        );
    }

    #[test]
    fn equal_paths_share_storage_and_same_bucket_paths_keep_every_indent() {
        let idx = index("- one\n  - two\n- three\n");
        let path = |n: usize| idx.blocks()[n].containers.as_ref().unwrap();
        assert!(Arc::ptr_eq(path(0), path(2)));
        assert_eq!(path(1).len(), 2);
        let mut paths = Paths::default();
        assert!(paths.capture(&[]).is_none());
        for n in 1..=16 {
            let mut path = vec![
                Container {
                    kind: ContainerKind::BlockQuote,
                    content_indent: n,
                    marker_indent: n + 1,
                    width: 2,
                    leading: 0,
                };
                n
            ];
            let old = paths.capture(&path).unwrap();
            path[0].marker_indent += 3;
            let updated = paths.capture(&path).unwrap();
            assert_ne!(updated, old);
            assert_eq!(&*updated, path.as_slice());
            assert_eq!(old[0].marker_indent, n + 1);
            assert!(Arc::ptr_eq(&updated, &paths.capture(&path).unwrap()));
        }
    }

    #[test]
    fn nested_lists_record_their_container_stack() {
        let index = index("- one\n  - two\n- three\n");
        assert_eq!(kinds(&index), vec![BlockKind::UnorderedList; 3]);
        let paths = containers(&index);
        assert_eq!(paths[0].len(), 1);
        assert_eq!(paths[1].len(), 2);
        assert_eq!(paths[2].len(), 1);
        assert!(paths.iter().flatten().all(|container| matches!(
            container.kind,
            ContainerKind::List {
                ordered: false,
                task: false
            }
        )));
    }

    #[test]
    fn blockquote_nesting_is_tracked_and_lazy_lines_continue() {
        let index = index("> outer\n> > inner\n> back\n");
        assert_eq!(kinds(&index), vec![BlockKind::BlockQuote; 2]);
        let paths = containers(&index);
        assert_eq!(paths[0].len(), 1);
        assert_eq!(paths[1].len(), 2);
        // The third line lazily continues the nested paragraph.
        assert_eq!(sources(&index), vec!["> outer\n", "> > inner\n> back\n"]);
    }

    #[test]
    fn list_inside_blockquote_keeps_the_outermost_kind() {
        let index = index("> - item\n>   more\n");
        assert_eq!(kinds(&index), vec![BlockKind::BlockQuote]);
        let path = &containers(&index)[0];
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].kind, ContainerKind::BlockQuote);
        assert!(matches!(path[1].kind, ContainerKind::List { .. }));
    }

    #[test]
    fn gfm_table_spans_header_delimiter_and_rows() {
        let index = index("| a | b |\n|---|---|\n| 1 | 2 |\n\npara\n");
        assert_eq!(kinds(&index), vec![BlockKind::Table, BlockKind::Paragraph]);
        assert_eq!(sources(&index)[0], "| a | b |\n|---|---|\n| 1 | 2 |\n");
    }

    #[test]
    fn table_start_splits_a_preceding_paragraph() {
        let index = index("intro\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert_eq!(kinds(&index), vec![BlockKind::Paragraph, BlockKind::Table]);
        assert_eq!(
            sources(&index),
            vec!["intro\n", "| a | b |\n|---|---|\n| 1 | 2 |\n"]
        );
    }

    #[test]
    fn reference_definitions_are_their_own_blocks() {
        let index = index("[foo]: /url\n\n[bar]: /other \"title\"\n");
        assert_eq!(kinds(&index), vec![BlockKind::ReferenceDefinition; 2]);
    }

    #[test]
    fn last_edit_describes_the_applied_edit_in_old_coordinates() {
        let mut index = index("alpha\n\nβeta [x]\n");
        assert_eq!(index.revision(), 0);
        assert!(index.last_edit().is_none());

        // Replace "βeta" (chars 7..11; β is 2 bytes, so bytes 7..12) with "Z".
        index.apply_edit(7..11, "Z");
        let revision = index.revision();
        let edit = index.last_edit().expect("an edit was recorded").clone();
        assert_eq!(revision, 1);
        assert_eq!(edit.char_range, 7..11);
        assert_eq!(edit.byte_range, 7..12);
        assert_eq!(edit.removed, "βeta");
        assert_eq!(edit.inserted, "Z");
        assert_eq!(edit.delta(), -4);

        // A second edit replaces the record.
        index.apply_edit(0..0, "Σ");
        let edit = index.last_edit().expect("an edit was recorded");
        assert_eq!(edit.char_range, 0..0);
        assert_eq!(edit.byte_range, 0..0);
        assert_eq!(edit.removed, "");
        assert_eq!(edit.inserted, "Σ");
        assert_eq!(edit.delta(), 2);
        assert_eq!(index.revision(), 2);
    }

    #[test]
    fn cached_definitions_probe_tracks_the_once_lock() {
        let mut index = index("[a]: /url\n\nuse [a]\n");
        assert!(index.cached_definitions().is_none());
        assert_eq!(index.definitions().len(), 1);
        assert!(index.cached_definitions().is_some());
        // Any edit drops the cache; reading it again rebuilds.
        index.apply_edit(0..0, "intro\n\n");
        assert!(index.cached_definitions().is_none());
        assert_eq!(index.definitions().len(), 1);
        assert!(index.cached_definitions().is_some());
    }

    #[test]
    fn reference_definitions_include_their_continuation_lines() {
        // A title on the next line belongs to the definition block.
        let parsed = index("[foo]: /url\n  \"title\"\n\n[bar]: /b\n");
        assert_eq!(kinds(&parsed), vec![BlockKind::ReferenceDefinition; 2]);
        assert_eq!(
            sources(&parsed),
            vec!["[foo]: /url\n  \"title\"\n", "[bar]: /b\n"]
        );

        // A multi-line title too.
        let multiline = index("[foo]: /url\n  \"multi\n  line\"\n\npara\n");
        assert_eq!(
            kinds(&multiline),
            vec![BlockKind::ReferenceDefinition, BlockKind::Paragraph]
        );
        assert_eq!(sources(&multiline)[0], "[foo]: /url\n  \"multi\n  line\"\n");

        // A definition right after a title continuation starts a new block.
        let chained = index("[foo]: /url\n  \"title\"\n[bar]: /b\n");
        assert_eq!(kinds(&chained), vec![BlockKind::ReferenceDefinition; 2]);
    }

    #[test]
    fn reference_definition_stops_at_the_next_block() {
        let index = index("[foo]: /url\n  \"title\"\n# heading\n");
        assert_eq!(
            kinds(&index),
            vec![BlockKind::ReferenceDefinition, BlockKind::AtxHeading(1)]
        );
        assert_eq!(sources(&index)[0], "[foo]: /url\n  \"title\"\n");
    }

    #[test]
    fn tables_include_pipe_less_continuation_rows() {
        // pulldown keeps a table open over a pipe-less line, including one
        // that would otherwise look like a definition.
        let parsed = index("| a |\n|---|\nno pipe\n[a]: /url\n");
        assert_eq!(kinds(&parsed), vec![BlockKind::Table]);
        assert_eq!(sources(&parsed), vec!["| a |\n|---|\nno pipe\n[a]: /url\n"]);

        // A real block start still ends it.
        let interrupted = index("| a |\n|---|\nrow\n# heading\n");
        assert_eq!(
            kinds(&interrupted),
            vec![BlockKind::Table, BlockKind::AtxHeading(1)]
        );
    }

    #[test]
    fn bracketed_text_before_a_colon_is_not_a_definition() {
        // `[b] [c]:` is a paragraph, not a definition, so the next line stays
        // in the same paragraph (as in pulldown).
        let parsed = index("[b] [c]: /x\n[a]: /second\n");
        assert_eq!(kinds(&parsed), vec![BlockKind::Paragraph]);

        // A destination is required.
        let no_destination = index("[a]:\n");
        assert_eq!(kinds(&no_destination), vec![BlockKind::Paragraph]);

        // But a plain token is a valid destination.
        let quoted_destination = index("[a]: \"title\"\n");
        assert_eq!(
            kinds(&quoted_destination),
            vec![BlockKind::ReferenceDefinition]
        );
    }

    #[test]
    fn tag_names_ignore_ascii_case_and_only_matching_end_tags_terminate_raw_text() {
        for name in HTML_BLOCK_TAGS {
            for prefix in ["<", "</"] {
                let s = format!("{prefix}{}> 한글", name.to_ascii_uppercase());
                assert_eq!(html_start(&s), html_start(&s.to_ascii_lowercase()));
                assert!(html_start(&s).is_some_and(|h| h.interrupts_paragraph));
            }
        }
        for name in ["script", "style", "pre", "textarea"] {
            let opener = format!("<{} a='음악 >'>", name.to_ascii_uppercase());
            let html = html_start(&opener).unwrap();
            assert!(!html_ends(&format!("</{name}x> </{name}"), html.end));
            assert!(html_ends(
                &format!("한국 </🦉> </{}> end", name.to_ascii_uppercase()),
                html.end
            ));
            assert!(html_start(&format!("<{name}x> text")).is_none());
        }
        for (text, end) in [
            ("<!--", "-->"),
            ("<?", "?>"),
            ("<![CDATA[", "]]>"),
            ("<![cdata[", ">"),
        ] {
            assert_eq!(html_start(text).unwrap().end, HtmlEnd::Marker(end));
        }
    }

    #[test]
    fn html_blocks_end_at_their_terminator_or_blank_line() {
        let index = index("<div>\ncontent\n</div>\n\n<!-- comment -->\nafter\n");
        assert_eq!(
            kinds(&index),
            vec![
                BlockKind::HtmlBlock,
                BlockKind::HtmlBlock,
                BlockKind::Paragraph
            ]
        );
        assert_eq!(sources(&index)[0], "<div>\ncontent\n</div>\n");
        assert_eq!(sources(&index)[1], "<!-- comment -->\n");
    }

    #[test]
    fn bracketed_labels_named_like_html_tags_are_not_html_blocks() {
        // `[Table ...]` is a link label, not a `<table>` tag: the tag-name
        // scanner must require the leading `<` or `table`/`blockquote` in a
        // label would misclassify the block as raw HTML.
        let parsed =
            index("- [Table Matrix](#table-matrix)\n- [Blockquote Matrix](#blockquote-matrix)\n");
        assert_eq!(
            kinds(&parsed),
            vec![BlockKind::UnorderedList, BlockKind::UnorderedList]
        );
        assert!(parsed
            .blocks()
            .iter()
            .all(|block| block.leaf == BlockKind::Paragraph));
        // A real tag still opens an HTML block.
        let html = index("<table>\n");
        assert_eq!(html.blocks()[0].leaf, BlockKind::HtmlBlock);
    }

    #[test]
    fn definition_relevance_flag_covers_definitions_and_open_labels() {
        let parsed =
            index("[ref]: /url\n\nplain text\n\n[balanced] link\n\n[open label\n\nclosing\n");
        let flags: Vec<bool> = parsed
            .blocks()
            .iter()
            .map(|block| block.may_affect_definitions())
            .collect();
        assert_eq!(flags, vec![true, false, false, true, false]);
    }

    #[test]
    fn source_walk_matches_independent_slices_after_edits_and_cancels() {
        let md = format!(
            "\r\n{}{}\n   \r\n",
            "\n# 글 🗒️\n\n> quote\n\n  \n\tcode\r\n\n".repeat(140),
            "aβ文".repeat(16000)
        );
        let mut index = BlockIndex::interactive_snapshot(TextBuffer::from_text(&md), false);
        index.apply_edit(20..29, "*β*\n\n 🖌️");
        let text = index.text_buffer().chunks().collect::<String>();
        let n = index.blocks().len();
        for limit in [1, 7, n] {
            let keep = |block: &Block| block.range.start % 3 == 0 || block.range.len() > 100;
            let mut expected = index
                .blocks()
                .iter()
                .enumerate()
                .filter(|(_, b)| keep(b))
                .map(|(i, _)| i)
                .take(limit);
            let mut seen = 0;
            index.visit_matching_sources(keep, |i, at, src| {
                assert_eq!(Some(i), expected.next());
                assert_eq!(index.block_byte_range(i), Some(at..at + src.len()));
                assert_eq!(src, &text[at..at + src.len()]);
                seen += 1;
                seen < limit
            });
            assert_eq!(expected.next(), None);
        }
        for range in [0..n, 1..20, n - 2..n, n..n, 0..0] {
            let mut end = if range.start == 0 {
                0
            } else {
                index.block_byte_range(range.start - 1).unwrap().end
            };
            let mut seen = range.clone();
            let last = index.visit_block_sources(range, |i, at, gap, src| {
                assert_eq!(Some(i), seen.next());
                assert_eq!(index.block_byte_range(i), Some(at..at + src.len()));
                assert_eq!(gap, &text[end..at]);
                end = at + src.len();
                assert_eq!(src, &text[at..end]);
                true
            });
            assert_eq!(seen.next(), None);
            assert_eq!(last, Some(end));
        }
        let mut visits = 0;
        assert_eq!(
            index.visit_block_sources(0..n, |_, _, _, _| {
                visits += 1;
                visits != 11
            }),
            None
        );
        assert_eq!(visits, 11);
        assert_eq!(
            index.visit_block_sources(n..n + 1, |_, _, _, _| panic!()),
            None
        );
    }

    #[test]
    fn fragmented_rope_chunks_hash_and_scan_like_the_block_slice() {
        // Build a rope fragmented by many appends so the `]:` marker lands on
        // a chunk boundary (`]` last byte of one chunk, `:` first of the next).
        // The scanner must see the marker and hash across the seam exactly as
        // it would over one contiguous slice.
        let mut buffer = TextBuffer::from("");
        buffer.insert(buffer.len_chars(), &"a".repeat(500));
        buffer.insert(buffer.len_chars(), "]");
        buffer.insert(buffer.len_chars(), ":");
        for _ in 0..10 {
            buffer.insert(buffer.len_chars(), &"b".repeat(50));
        }
        assert!(
            !buffer.chunks().any(|chunk| chunk.contains("]:")),
            "the marker must straddle a chunk boundary"
        );
        let (blocks, _, _) = full_scan(&buffer, false);
        assert_eq!(blocks.len(), 1);
        let block = &blocks[0];
        let text = buffer.slice(block.range.clone());
        assert!(text.contains("]:"));
        assert!(block.has_definition_marker);
        assert!(block.definition_relevant);
        assert_eq!(block.content_hash, fnv1a64(text.as_bytes()));
        assert_eq!(block.range, 0..text.chars().count());
    }

    #[test]
    fn task_marker_sets_the_task_kind() {
        let index = index("- [ ] todo\n- [x] done\n");
        assert_eq!(kinds(&index), vec![BlockKind::TaskList; 2]);
    }

    #[test]
    fn nested_list_in_blockquote_exposes_leaf_and_container_path() {
        let index = index("> - item\n>   - inner\n> - back\n");
        for block in index.blocks() {
            assert_eq!(block.kind, BlockKind::BlockQuote);
            assert_eq!(block.leaf, BlockKind::Paragraph);
            assert_eq!(block.container_path()[0].kind, ContainerKind::BlockQuote);
        }
        // The nested item is inside quote + two list levels.
        assert!(index
            .blocks()
            .iter()
            .any(|block| block.container_path().len() >= 3));
        // The accessor and the index API agree.
        for (i, block) in index.blocks().iter().enumerate() {
            assert_eq!(
                Some(block.container_path()),
                index.block_containers(i),
                "block {i}"
            );
        }
    }

    #[test]
    fn table_block_exposes_the_table_leaf() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 |\n";
        let index = index(text);
        assert_eq!(index.blocks().len(), 1);
        let block = &index.blocks()[0];
        assert_eq!(block.kind, BlockKind::Table);
        assert_eq!(block.leaf, BlockKind::Table);
        assert!(block.container_path().is_empty());
    }

    #[test]
    fn fence_inside_a_list_keeps_the_list_kind_and_fence_leaf() {
        let index = index("- item\n  ```\n  code\n  ```\n");
        let fence = index
            .blocks()
            .iter()
            .find(|block| block.leaf == BlockKind::FencedCode)
            .expect("fence block");
        assert_eq!(fence.kind, BlockKind::UnorderedList);
        assert_eq!(fence.container_path().len(), 1);
        assert!(matches!(
            fence.container_path()[0].kind,
            ContainerKind::List { .. }
        ));
        // The item's paragraph is in the same list container.
        let paragraph = index
            .blocks()
            .iter()
            .find(|block| block.leaf == BlockKind::Paragraph)
            .expect("paragraph block");
        assert_eq!(paragraph.kind, BlockKind::UnorderedList);
        assert_eq!(paragraph.container_path(), fence.container_path());
    }

    #[test]
    fn content_hash_tracks_content_not_position_or_id() {
        let a = index("alpha\n\nbeta\n");
        let b = index("alpha\n\nbeta\n");
        assert_eq!(a.blocks()[0].content_hash, b.blocks()[0].content_hash);
        assert_ne!(a.blocks()[0].content_hash, a.blocks()[1].content_hash);

        // Any content change changes the hash.
        for changed in ["alpha!\n\nbeta\n", "alpha \n\nbeta\n", "alph\n\nbeta\n"] {
            assert_ne!(
                a.blocks()[0].content_hash,
                index(changed).blocks()[0].content_hash,
                "{changed:?}"
            );
        }

        // Position and id are not part of the hash: the same text at a
        // different document offset hashes the same.
        let moved = index("beta\n\nalpha\n");
        assert_eq!(a.blocks()[0].content_hash, moved.blocks()[1].content_hash);
        assert_ne!(a.blocks()[0].id, moved.blocks()[1].id);
    }

    #[test]
    fn content_hash_is_fnv1a_of_the_block_slice() {
        let index = index("# title\n\npara\n");
        assert_eq!(
            index.blocks()[0].content_hash,
            fnv1a64(b"# title\n"),
            "known FNV-1a 64 vector"
        );
        // FNV-1a 64 of the empty input is the offset basis; no block is empty,
        // but the function itself is the documented one.
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn streaming_full_scan_matches_line_scanner_and_raw_slices() {
        let long = " 한글🙂[label]:tail ".repeat(180);
        for ending in ["", "\r", "\n", "\r\n"] {
            let text = format!(
                "# Heading\r\n\r\n{long}\r\n\r\n    code\n\n  \n\
                                para\n| a | b |\n|---|---|\n| x | y |\n{long}{ending}"
            );
            let mut buffer = TextBuffer::from_text(&text);
            buffer.insert(1, "🌐");
            for source in [false, true] {
                let (blocks, flags, _) = full_scan(&buffer, source);
                let mut line_scanner = Scanner::resume(&buffer, Vec::new(), 0);
                let mut scratch = String::new();
                for line in 0..buffer.len_lines() {
                    line_scanner.process(line, &mut scratch, source);
                }
                line_scanner.finish();
                assert_eq!(blocks, line_scanner.blocks);
                assert_eq!(flags, line_scanner.convergeable);
                for block in blocks {
                    let raw = buffer.slice(block.range);
                    assert_eq!(block.content_hash, fnv1a64(raw.as_bytes()));
                    assert_eq!(
                        block.physical_lines as usize,
                        raw.split_inclusive('\n').count()
                    );
                }
            }
        }
    }

    #[test]
    fn whole_fence_runs_match_per_line_scanning_including_seams_and_checkpoints() {
        for n in [
            0,
            1,
            CHECKPOINT_INTERVAL - 1,
            CHECKPOINT_INTERVAL,
            CHECKPOINT_INTERVAL + 1,
        ] {
            for marker in ["~~~~", "````"] {
                let intro = "paragraph\n\n".repeat(n);
                let content = "let name = \"텍스트🙂\";\r\n".repeat(1537);
                for closer in ["", "   ", "    ", "\t"] {
                    let source=format!("{intro}   {marker}rust\n{content}{}\n{}\n{closer}{marker}\t\r\n\n# Heading\n", &marker[..3], "x".repeat(4152));
                    let mut buffer = TextBuffer::from_text(&source);
                    buffer.insert(intro.len() + 72, "🗒");
                    for interactive in [false, true] {
                        let (blocks, convergeable, checkpoints) =
                            scan_document(&buffer, false, interactive);
                        let mut each = Scanner::resume(&buffer, Vec::new(), 0);
                        each.interactive = interactive;
                        each.scan_until::<false>(0, false, |_, _| false);
                        assert_eq!(blocks, each.blocks);
                        assert_eq!(convergeable, each.convergeable);
                        assert_eq!(checkpoints, each.checkpoints);
                    }
                }
            }
        }
    }

    #[test]
    fn a_resumed_scan_stops_at_exact_character_offsets_across_chunks() {
        for ending in ["", "\n", "\r", "\r\n"] {
            let doc = format!(
                "{}\n한글\r\n{}\r\n- [ ] task\n\n[link]: <a>\n{}{}",
                "🙂 abc".repeat(152),
                "가🙂bc".repeat(2000),
                "字".repeat(1500),
                ending
            );
            let mut buffer = TextBuffer::from_text(&doc);
            buffer.insert(52, "字🙂");
            let total = buffer.len_lines();
            for literal in [false, true] {
                for from in 0..total {
                    for end in from + 1..=total {
                        let offset = buffer.line_to_char(from).unwrap();
                        let mut actual = Scanner::resume(&buffer, Vec::new(), 0);
                        let mut boundary = from;
                        let stopped = actual.scan_until::<false>(offset, literal, |at, _| {
                            boundary += 1;
                            assert_eq!(buffer.line_to_char(boundary), Some(at));
                            boundary == end
                        });
                        assert_eq!(stopped, end < total);
                        let mut reference = Scanner::resume(&buffer, Vec::new(), 0);
                        let mut scratch = String::new();
                        for line in from..end {
                            reference.process(line, &mut scratch, literal);
                        }
                        if stopped {
                            summarize(&buffer, &mut reference.blocks);
                        } else {
                            reference.finish();
                        }
                        assert_eq!(actual.blocks, reference.blocks);
                        assert_eq!(actual.convergeable, reference.convergeable);
                    }
                }
            }
        }
    }

    /// Every captured resume checkpoint must reproduce the rest of the parse
    /// exactly: resuming at its line yields the same blocks (kind, leaf,
    /// range, containers, content hash) and convergeability as a full scan
    /// from the document start.
    #[test]
    fn resume_checkpoints_round_trip_to_the_full_parse() {
        let documents = [
            "# head\n\n- item *one*\n- item two\n\n> quote\n> more\n\n```\ncode\n```\n\n\
             | a | b |\n|---|---|\n| 1 | 2 |\n\npara with [link](https://x) and `code`\n\n"
                .repeat(24),
            "- tight item with **bold**\n  - nested item\n  - [x] task\n".repeat(120),
            "> quoted line one\n> quoted line two\n>```\n> code\n>```\n".repeat(80),
        ];
        for (case, document) in documents.iter().enumerate() {
            let index = index(document);
            let full = index.full_parse();
            let full_convergeable = full_scan(&index.buffer, false).1;
            let mut checked = 0usize;
            for (position, checkpoint) in index.checkpoints.iter().enumerate() {
                let Some(checkpoint) = checkpoint else {
                    continue;
                };
                let line_start = index.blocks[position].range.start + checkpoint.line_back;
                let from_line = index.buffer.char_to_line(line_start);
                let mut scanner =
                    Scanner::resume_at(&index.buffer, (**checkpoint).clone(), line_start, 0);
                let mut line_buf = String::new();
                for line in from_line..index.buffer.len_lines() {
                    scanner.process(line, &mut line_buf, false);
                }
                scanner.finish();
                let normalize = |blocks: &[Block]| -> Vec<_> {
                    blocks
                        .iter()
                        .map(|block| {
                            (
                                block.kind,
                                block.leaf,
                                block.range.clone(),
                                block.container_path().to_vec(),
                                block.content_hash,
                            )
                        })
                        .collect()
                };
                assert_eq!(
                    normalize(&scanner.blocks),
                    normalize(&full[position..]),
                    "case {case}: resumed blocks from checkpoint at block {position}"
                );
                assert_eq!(
                    scanner.convergeable,
                    full_convergeable[position..].to_vec(),
                    "case {case}: resumed convergeability from block {position}"
                );
                checked += 1;
            }
            assert!(
                checked >= 3,
                "case {case}: only {checked} checkpoints exercised"
            );
        }
    }
}
