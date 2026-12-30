//! The headless editor view model: document, layout, caret, selection,
//! scrolling and the command interpreter.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Weak,
};
use std::time::{Duration, Instant};

use kern_core::{
    Affinity, BlockIndex, BlockKind, DefinitionMap, DisplayKind, DisplayMap, InlineCache, LinkInfo,
    LinkTarget, Reveal, StyleSet,
};
use kern_layout::{
    text_advance, EditorLayout, LayoutView, LineStops, MockMetrics, Point, Rect, TextMetrics,
    Viewport,
};

use crate::caret::{Caret, Selection};
use crate::command::{Command, Composition, CopyFlavor, EditOutcome, Motion};
use crate::find::FindQuery;
use crate::history::{AppliedEdit, EditRecord, GroupKind, History};
use crate::paragraphs::EmptyRows;

/// A single-use read of the editor's current index. Queued work holds
/// only a weak pointer. A completed projection owns its rope independently.
pub struct SearchSnapshot {
    index: Weak<BlockIndex>,
    definitions: Weak<DefinitionMap>,
    cancelled: Arc<AtomicBool>,
    history: crate::find::SearchHistory,
}
impl SearchSnapshot {
    /// Build an immutable search document if the revision is still current.
    pub fn project(self, stale: impl Fn() -> bool + Sync) -> Option<crate::SearchDocument> {
        self.project_reusing(None, stale)
    }

    /// Reuse sections proven unchanged by this editor since `previous`.
    /// A different document, mode, or expired edit history rebuilds in full.
    pub fn project_reusing(
        self,
        previous: Option<&crate::SearchDocument>,
        stale: impl Fn() -> bool + Sync,
    ) -> Option<crate::SearchDocument> {
        let cancelled = || self.cancelled.load(Ordering::Acquire) || stale();
        let document = crate::SearchDocument::with_reader(
            || (!cancelled()).then(|| self.index.upgrade()).flatten(),
            &cancelled,
            previous,
            &self.history,
            &self.definitions,
        )?;
        (!cancelled()).then_some(document)
    }
}
mod bidi;
mod navigation;
mod rendered;
mod table;
mod typing;
mod words;

/// The editor state machine: one document, one layout, one caret and
/// selection, one scroll offset.
///
/// # Coordinates
///
/// Caret and selection offsets are **source bytes** - the coordinate system of
/// the display map and the layout's hit testing. Edits convert to the char
/// offsets [`BlockIndex::apply_edit`] wants.
///
/// # Layout synchronization
///
/// Rendered and source modes keep [`Reveal::NONE`] as the caret moves.
/// Hybrid mode syncs [`EditorLayout`] with [`Reveal::caret`] at the exact
/// offset because two offsets on one line can expose different syntax. A
/// small document keeps every display map. Large rich documents measure
/// the viewport and its neighbors on demand and retain compact prefix sums
/// when a map is evicted. Scroll anchoring keeps the same text in view.
///
/// The engine decorates with a [`DefinitionMap`] retained across edits: after
/// every primitive edit the map is rebased by the edit envelope
/// ([`BlockIndex::last_edit`](kern_core::BlockIndex::last_edit)) instead of
/// being rebuilt by a full-document parse. An edit that may have changed a
/// definition leaves the map stale, and the next sync rebuilds it (the
/// engine's definitions stamp decides exactly that).
///
/// # Word class
///
/// [`Motion::WordLeft`] and [`Motion::WordRight`] treat alphanumerics
/// and `_` as word characters, including their combining marks. Rendered
/// navigation skips hidden inline Markdown and treats objects atomically.
///
/// # Edits
///
/// Every edit goes through [`BlockIndex::apply_edit`]:
///
/// - [`Command::Insert`] replaces the selection (or inserts at the caret) and
///   leaves the caret after the inserted text.
/// - [`Command::Backspace`] / [`Command::Delete`] remove the selection, or one
///   atomic unit: a hidden marker entry or a widget is removed whole even when
///   the caret reveals it as editable text (the unit comes from an unrevealed
///   map), a line break (CRLF included) is one unit, and any other char is one
///   unit.
/// - [`Command::Enter`] splits: a blank line (`\n\n`) between paragraphs, a
///   plain line break inside fenced or indented code.
/// - [`Command::Join`] deletes the line break at the end of the caret's
///   visual line, joining it with the next.
///
/// # Block gaps
///
/// Native document layout keeps extra paragraph separators visible as
/// empty rows. In fixed-grid layout a caret in a gap is painted
/// at the end of the previous block's last line (the layout clamps it), and
/// every command treats it as belonging to that line: `Join` deletes the break
/// before it, `Enter` uses that block's code policy, `Indent` edits its first
/// line. `DocumentStart`/`DocumentEnd` and external [`set_caret`](Self::set_caret) calls can
/// place the caret in a gap; horizontal motion leads out of one.
#[derive(Debug)]
pub struct EditorState<M: TextMetrics = MockMetrics> {
    search_reader: Option<Arc<AtomicBool>>,
    search_history: Option<crate::find::SearchHistory>,
    index: Arc<BlockIndex>,
    engine: EditorLayout<M>,
    alternate: Option<Box<Projection<M>>>,
    track_navigation: bool,
    navigation: Option<navigation::Navigation>,
    width: f32,
    /// The readable column width, if one is set: the layout centers a column
    /// of this width inside [`width`](Self::width).
    readable_width: Option<f32>,
    /// The horizontal content inset derived from `width` and `readable_width`
    /// (`(width - readable) / 2`, clamped at zero).
    inset: f32,
    caret: Caret,
    selection: Selection,
    scroll: f32,
    viewport_height: f32,
    empty_rows: EmptyRows,
    blank: Option<BlankParagraph>,
    /// Column kept across a run of vertical motions.
    desired_x: Option<f32>,
    history: History,
    typing: typing::Typing,
    /// The caret offset the current layout was revealed for.
    ///
    /// The exact offset, not its line: inline markers reveal per node range,
    /// so two offsets on one line can decorate differently.
    revealed_caret: usize,
    /// Hybrid editing shows the local Markdown. Rendered editing leaves
    /// the layout stable while the selection moves. Source mode overrides both.
    reveal_syntax: bool,
    /// The layout no longer matches the document or the width.
    ///
    /// The layout contract is: the engine has been synced at
    /// `(index, width, inset, reveal())`.
    layout_dirty: bool,
    /// Retained definition map, kept in the document's current byte
    /// coordinates by [`EditorState::note_edit`].
    definitions: Arc<DefinitionMap>,
    /// Whether `definitions` is valid for the current index. Cleared when an
    /// edit cannot be rebased exactly; the next use rebuilds it.
    definitions_valid: bool,

    /// Provisional IME composition: a source-anchored overlay that is never
    /// part of the document. Cleared by document edits and undo/redo; kept by
    /// motions, selection changes and metrics changes.
    composition: Option<Composition>,
    /// Last block's links, kept for the pointer queries (hand cursor, click):
    /// a hover over one block must parse it once, not once per mouse move.
    link_cache: RefCell<Option<LinkCacheEntry>>,
}

/// The other presentation of the same rope, retained only until an
/// edit or a change of metrics. Selection, history and scroll always belong
/// to the live editor. The host does not pay for this on document open.
#[derive(Debug)]
struct Projection<M: TextMetrics> {
    index: Arc<BlockIndex>,
    engine: EditorLayout<M>,
    definitions: Arc<DefinitionMap>,
    empty_rows: EmptyRows,
}

/// One cached block parse for [`EditorState::link_at`].
#[derive(Debug, Clone)]
struct LinkCacheEntry {
    /// The document revision the links were parsed from.
    revision: u64,
    /// The block they belong to.
    block: usize,
    /// Its resolved links, in document order.
    links: Vec<LinkInfo>,
}

/// One visual line's slice of a selection, in layout geometry.
///
/// Returned by [`EditorState::selection_lines`]: every line the selection
/// covers appears exactly once, in line order, with the source range it
/// selects there and the line-relative pixel range to highlight.
#[derive(Debug, Clone, PartialEq)]
pub struct LineSelection {
    /// Flat visual line index in the layout.
    pub line: usize,
    /// Selected source range on this line (clipped to the line's source).
    pub source: Range<usize>,
    /// Left edge of the highlight in pixels from the line start.
    pub x: f32,
    /// Width of the highlight in pixels.
    pub width: f32,
}

/// One painted piece of the provisional IME composition.
///
/// The shell draws [`text`](Self::text) at [`x`](Self::x) (line-relative) with
/// an underline; it is an overlay, never a document edit. The geometry is
/// derived from the composition anchor in the current layout, so a wrap or
/// metrics change moves it without the composition itself changing.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositionPaint {
    /// Flat visual line index the text is painted on.
    pub line: usize,
    /// Left edge in pixels from the line's left edge.
    pub x: f32,
    /// Advance width of the text in pixels.
    pub width: f32,
    /// The provisional text (its first line: an IME composes one line).
    pub text: String,
}

/// The active empty paragraph between layout lines. No synthetic
/// characters enter the rope, parser, undo history or accessibility text.
#[derive(Debug, Clone, Copy)]
struct BlankParagraph {
    /// Next real layout line, or one past the last.
    next: usize,
    top: f32,
    caret: Rect,
}

impl EditorState<MockMetrics> {
    /// Editor over `text` with monospace mock metrics.
    pub fn from_text(text: &str, width: f32, viewport_height: f32) -> Self {
        Self::new(
            BlockIndex::new(text),
            width,
            viewport_height,
            MockMetrics::monospace(),
        )
    }
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Editor over `index`, wrapping at `width` and showing `viewport_height`
    /// pixels.
    ///
    /// The caret starts at the first block's start (or the document start for
    /// an empty document) and the layout is built with that caret revealed.
    pub fn new(index: BlockIndex, width: f32, viewport_height: f32, metrics: M) -> Self {
        Self::new_with_readable_width(index, width, viewport_height, metrics, None)
    }

    /// [`new`](Self::new) with a readable column already set, so the document
    /// is laid out once at its inset instead of once at full width and once
    /// more after a re-wrap.
    pub fn new_with_readable_width(
        index: BlockIndex,
        width: f32,
        viewport_height: f32,
        metrics: M,
        readable: Option<f32>,
    ) -> Self {
        Self::new_configured(index, width, viewport_height, metrics, readable, true)
    }

    /// Construct a document in its requested editing mode without first
    /// laying out, then discarding, another presentation.
    pub fn new_configured(
        index: BlockIndex,
        width: f32,
        viewport_height: f32,
        metrics: M,
        readable: Option<f32>,
        reveal_syntax: bool,
    ) -> Self {
        let readable = readable.filter(|width| width.is_finite() && *width > 0.0);
        let inset = metrics.document_inset(width, readable);
        let caret = Caret::before(index.blocks().first().map_or(0, |block| {
            index.text_buffer().char_to_byte(block.range.start)
        }));
        let mut engine = EditorLayout::new_with_inset(&index, width, metrics, inset);
        // The engine builds the definition map only when the document can hold
        // one (a `]:` marker exists); an empty map is provably correct
        // otherwise, so the view never forces the parse the engine skipped.
        let definitions = index.cached_definitions().cloned().unwrap_or_default();
        if reveal_syntax && !index.is_source() {
            engine.sync_with_definitions(&index, width, Reveal::caret(caret.offset), &definitions);
        }
        let revealed_caret = caret.offset;
        let mut state = Self {
            search_reader: None,
            search_history: None,
            index: Arc::new(index),
            engine,
            alternate: None,
            track_navigation: false,
            navigation: None,
            width,
            readable_width: readable,
            inset,
            caret,
            selection: Selection::caret(caret),
            scroll: 0.0,
            viewport_height: viewport_height.max(0.0),
            empty_rows: EmptyRows::default(),
            blank: None,
            desired_x: None,
            history: History::new(),
            typing: typing::Typing::default(),
            revealed_caret,
            reveal_syntax,
            layout_dirty: false,
            definitions: Arc::new(definitions),
            definitions_valid: true,

            composition: None,
            link_cache: RefCell::new(None),
        };
        state.prepare_selection();
        state.sync_empty_rows();
        state.prepare_viewport();
        state
    }

    // -- accessors ---------------------------------------------------------

    /// The document index.
    pub fn index(&self) -> &BlockIndex {
        &self.index
    }

    /// Let a background search borrow this revision. A queued request does
    /// not pin the index. An edit revokes any readers before writing.
    pub fn search_snapshot(&mut self) -> SearchSnapshot {
        let cancelled = self
            .search_reader
            .get_or_insert_with(|| Arc::new(AtomicBool::new(false)));
        SearchSnapshot {
            index: Arc::downgrade(&self.index),
            definitions: if self.definitions_valid && self.index.has_definition_candidates() {
                Arc::downgrade(&self.definitions)
            } else {
                Weak::new()
            },
            cancelled: Arc::clone(cancelled),
            history: self
                .search_history
                .get_or_insert_with(Default::default)
                .clone(),
        }
    }

    fn retire_search(&mut self) {
        if let Some(cancelled) = self.search_reader.take() {
            cancelled.store(true, Ordering::Release);
            // In-flight readers stop between blocks. Give a large index a
            // short chance to return to unique ownership. Never wait on a
            // particular thread or a long-running parser.
            if self.index.blocks().len() > 4096 && Arc::strong_count(&self.index) > 1 {
                let start = Instant::now();
                while Arc::strong_count(&self.index) > 1
                    && start.elapsed() < Duration::from_micros(750)
                {
                    std::thread::yield_now();
                }
            }
        }
    }

    fn write_index(&mut self) -> &mut BlockIndex {
        self.retire_search();
        Arc::make_mut(&mut self.index)
    }

    /// The current layout (revealed at the caret).
    pub fn layout(&self) -> LayoutView<'_, M> {
        self.engine.layout(&self.index)
    }

    /// Blocks with live display maps and wrapped geometry. A large document
    /// also has a compact prefix summary for every offscreen block.
    pub fn resident_blocks(&self) -> usize {
        self.engine.resident_blocks()
    }

    /// The metrics the layout was measured with.
    pub fn metrics(&self) -> &M {
        self.engine.metrics()
    }

    /// The caret (the selection head).
    pub fn caret(&self) -> Caret {
        self.caret
    }

    /// The full selection.
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// The scroll offset in pixels.
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// The viewport height in pixels.
    pub fn viewport_height(&self) -> f32 {
        self.viewport_height
    }

    /// The full layout width in pixels: the coordinate space lines live in.
    /// Text wraps at `content_width(width, inset)`.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The readable column width in pixels, if one is set.
    pub fn readable_width(&self) -> Option<f32> {
        self.readable_width
    }

    /// The horizontal content inset in pixels: the left edge of every line
    /// box (`(width - readable_width) / 2`, or 0 for full width).
    pub fn inset(&self) -> f32 {
        self.inset
    }

    /// The desired column of the current vertical run, if any.
    pub fn desired_x(&self) -> Option<f32> {
        self.desired_x
    }

    /// The whole document text.
    pub fn text(&self) -> String {
        let buffer = self.index.text_buffer();
        buffer.slice(0..buffer.len_chars())
    }

    /// The document length in bytes.
    pub fn byte_len(&self) -> usize {
        self.index.text_buffer().len_bytes()
    }

    /// The undo/redo history.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Whether an undo step exists.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether a redo step exists.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// The source text the selection covers (empty when collapsed).
    pub fn selected_source(&self) -> String {
        let range = self.selection.range();
        let buffer = self.index.text_buffer();
        buffer.slice(buffer.byte_to_char(range.start)..buffer.byte_to_char(range.end))
    }

    /// The visible display text of the selection (empty when collapsed).
    ///
    /// Hidden Markdown markers, hidden line breaks and hidden block syntax
    /// contribute nothing; widgets contribute their `U+FFFC` placeholder, as
    /// the display map defines them. This is the [`CopyFlavor::Plain`] payload.
    ///
    /// The decoration is computed unrevealed: the payload is a function of the
    /// selected range only, never of where the caret happens to reveal
    /// Markdown or of the selection direction (F-TR-004).
    pub fn selected_display_text(&self) -> String {
        if self.index.is_source() {
            return self.selected_source();
        }
        let mut out = String::new();
        self.visit_selected_text(|_, _, _, text| out.push_str(text));
        out
    }

    /// Visit visible text with its absolute source position, block kind
    /// and inline attributes. Both clipboard formats use the same spans,
    /// including blank paragraphs and selections inside a formatted run.
    pub fn visit_selected_text(&self, mut emit: impl FnMut(usize, BlockKind, StyleSet, &str)) {
        let range = self.selection.range();
        if range.is_empty() {
            return;
        }
        if self.index.is_source() {
            emit(
                range.start,
                BlockKind::SourceLine,
                StyleSet::EMPTY,
                &self.selected_source(),
            );
            return;
        }
        let layout = self.layout();
        let first = layout.block_at_source(range.start).unwrap_or(0);
        let mut cursor = range.start;
        let preserve_gap =
            |emit: &mut dyn FnMut(usize, BlockKind, StyleSet, &str), cursor: usize, end: usize| {
                if self.metrics().document_layout() && end > cursor {
                    // The block scanner skips paragraph separators.
                    if let Some(mut gap) = self.index.text_buffer().slice_bytes(cursor..end) {
                        gap.retain(|ch| matches!(ch, '\n' | '\r'));
                        if !gap.is_empty() {
                            emit(cursor, BlockKind::Paragraph, StyleSet::EMPTY, &gap);
                        }
                    }
                }
            };
        for block in first..self.index.blocks().len() {
            let Some(source) = layout.block_source_range(block) else {
                break;
            };
            if source.start >= range.end {
                break;
            }
            let clipped = source.start.max(range.start)..source.end.min(range.end);
            if clipped.start >= clipped.end {
                continue;
            }
            let Some(map) = self.block_map(block, Reveal::NONE) else {
                continue;
            };
            preserve_gap(&mut emit, cursor, clipped.start);
            cursor = clipped.end;
            let leaf = self.index.blocks()[block].semantic_leaf();
            let base = map.block().start;
            let entries = map.entries();
            let first = entries.partition_point(|e| e.source.end <= clipped.start);
            for entry in &entries[first..] {
                if entry.source.start >= clipped.end {
                    break;
                }
                if entry.display.is_empty() {
                    continue;
                }
                let start = entry.source.start.max(clipped.start);
                let end = entry.source.end.min(clipped.end);
                let source = || &map.source()[start - base..end - base];
                match &entry.kind {
                    DisplayKind::Text { styles } => emit(start, leaf, *styles, source()),
                    DisplayKind::LineBreak => emit(start, leaf, StyleSet::EMPTY, source()),
                    // Map both endpoints with downstream affinity. A
                    // selection starting inside an atom skips that atom.
                    DisplayKind::Widget { .. } if start == entry.source.start => {
                        emit(start, leaf, StyleSet::EMPTY, "\u{fffc}")
                    }
                    DisplayKind::Math { styles, text } if start == entry.source.start => {
                        emit(start, leaf, *styles, text)
                    }
                    _ => {}
                }
            }
        }
        preserve_gap(&mut emit, cursor, range.end);
    }

    /// The clipboard payload of the selection in `flavor`.
    pub fn copy_text(&self, flavor: CopyFlavor) -> String {
        match flavor {
            CopyFlavor::Plain => self.selected_display_text(),
            CopyFlavor::Markdown => self.selected_source(),
        }
    }

    /// The plain-text clipboard payload of the selection (empty when
    /// collapsed).
    ///
    /// The same as [`selected_display_text`](Self::selected_display_text):
    /// what the reader sees is what the default Copy puts on the clipboard.
    pub fn selected_text(&self) -> String {
        self.selected_display_text()
    }

    /// The provisional IME composition, if any.
    pub fn composition(&self) -> Option<&Composition> {
        self.composition.as_ref()
    }

    /// The composition as one underlined paint piece, if there is one.
    ///
    /// The anchor is the composition's source start. Its line is the one that
    /// contains that offset (the same rule insertion follows: a shared
    /// boundary belongs to the later line, an offset inside a line break to
    /// the line it ends), resolved without a y lookup, which would skip
    /// zero-height lines. The affinity is then chosen so the caret paints on
    /// that line, and `x` is clamped into it. An empty composition paints
    /// nothing. An IME composes a single line, so only the text before its
    /// first line break is painted, while a commit inserts the whole string.
    ///
    /// On an empty document the layout has no lines; the piece then describes
    /// the shell's synthetic caret line (line 0, at the content inset) so the
    /// first composition in a new file is visible, inside the readable column
    /// when one is set.
    pub fn composition_paint(&self) -> Option<CompositionPaint> {
        let composition = self.composition.as_ref()?;
        let text: String = composition
            .text
            .chars()
            .take_while(|ch| !matches!(ch, '\n' | '\r'))
            .collect();
        if text.is_empty() {
            return None;
        }
        let anchor = composition.range.start.min(self.doc_end());
        let layout = self.layout();
        let (line, x) = if self.blank.is_some() && anchor == self.caret.offset {
            (layout.line_count(), self.inset)
        } else if layout.line_count() == 0 {
            // Empty document: the shell paints one synthetic caret line at
            // the content inset.
            (0, self.inset)
        } else {
            let line_index = layout.line_at_source(anchor)?;
            let caret = self.caret_on_line(anchor, line_index, Affinity::After);
            let line = layout.line(line_index)?;
            // The same stop walk hit testing uses: normalize the caret's
            // display offset, then read its pen x (never inside a cluster).
            let map = layout.block_display_map(line.block)?;
            let display =
                map.normalize_caret_position(map.source_to_display(caret.offset, caret.affinity));
            let x = if let Some(cell) = layout.cell_at(line_index, caret.offset, caret.affinity) {
                cell.line.x - line.x + cell.stops.x_at_with(display, caret.affinity)
            } else {
                layout
                    .line_stops(line_index)?
                    .x_at_with(display, caret.affinity)
            };
            (line_index, x.clamp(0.0, line.width.max(0.0)))
        };
        // The overlay is not part of the document, so it has no stops of its
        // own: measure it with the layout's cluster/tab/kerning rules from the
        // anchor pen (tabs advance relative to it).
        let width = text_advance(self.engine.metrics(), &text, x);
        Some(CompositionPaint {
            line,
            x,
            width,
            text,
        })
    }

    /// Start, replace or clear the provisional composition.
    ///
    /// The range is clamped to the document and to char boundaries; an empty
    /// text with an empty range is a legal "not yet typed" composition.
    pub fn set_composition(&mut self, composition: Option<Composition>) -> EditOutcome {
        self.apply(Command::SetComposition(composition))
    }

    /// Replace the provisional text, keeping the anchored range (a no-op
    /// without a composition).
    pub fn update_composition(&mut self, text: &str) -> EditOutcome {
        self.apply(Command::UpdateComposition(text.to_string()))
    }

    /// Insert the provisional text over its anchored range as one undoable
    /// edit and clear the composition.
    pub fn commit_composition(&mut self) -> EditOutcome {
        self.apply(Command::CommitComposition(None))
    }

    /// [`commit_composition`](Self::commit_composition) with the IME's final
    /// string (which can differ from the last provisional text).
    pub fn commit_composition_with(&mut self, text: &str) -> EditOutcome {
        self.apply(Command::CommitComposition(Some(text.to_string())))
    }

    /// Drop the provisional composition without touching the document.
    pub fn cancel_composition(&mut self) -> EditOutcome {
        self.apply(Command::CancelComposition)
    }

    /// The primitive edits the last command applied, in order.
    ///
    /// Empty for a command that changed no text. A test can replay a command
    /// trace against an independent `String` model by applying each edit's
    /// `range`, `removed` and `inserted` in order.
    pub fn last_edits(&self) -> &[AppliedEdit] {
        self.history.last_edits()
    }

    /// Seal the open undo run: the next edit starts a new step.
    ///
    /// The shell decides when a run ends (focus loss, a pause, a save); the
    /// view has no clock.
    pub fn seal_history(&mut self) {
        self.apply(Command::SealHistory);
    }

    /// The caret rectangle in the current layout.
    pub fn caret_rect(&self) -> Option<Rect> {
        self.rect_of(self.caret)
    }

    fn prepare_selection(&mut self) {
        self.engine.prepare_position(&self.index, self.caret.offset);
        if self.selection.anchor.offset != self.caret.offset {
            self.engine
                .prepare_position(&self.index, self.selection.anchor.offset);
        }
    }

    /// Refine estimates before publishing any geometry to the shell. Preserve
    /// the reading position even when measuring a page above it. A jump to
    /// the end keeps the bottom edge pinned across the change in total height.
    fn prepare_viewport(&mut self) {
        if !self.engine.is_windowed() {
            return;
        }
        let pinned = self.scroll > 0.0 && self.scroll >= self.max_scroll();
        let top = self.project_y(self.scroll).0;
        self.scroll += self.engine.prepare_viewport(
            &self.index,
            top,
            self.viewport_height,
            self.caret.offset,
            self.selection.anchor.offset,
        );
        if pinned {
            self.scroll = self.max_scroll();
        }
        self.clamp_scroll();
        // A very tall image near EOF can move the bottom by many pages.
        // Prepare at the final clamped offset as well in that case.
        let top_after = self.project_y(self.scroll).0;
        if (top_after - top).abs() > self.viewport_height {
            self.scroll += self.engine.prepare_viewport(
                &self.index,
                top_after,
                self.viewport_height,
                self.caret.offset,
                self.selection.anchor.offset,
            );
            if pinned {
                self.scroll = self.max_scroll();
            }
            self.clamp_scroll();
        }
        self.blank = self.blank_paragraph();
    }

    fn sync_empty_rows(&mut self) {
        self.empty_rows
            .sync(&self.index, self.engine.metrics().document_layout());
        self.blank = self.blank_paragraph();
    }

    fn paragraph_geometry(&self) -> (f32, f32) {
        let metrics = self.metrics();
        metrics.line_geometry(
            metrics.line_height(),
            kern_layout::ShapeStyle::REGULAR,
            !self.index.is_source(),
            0,
        )
    }

    fn blank_paragraph(&self) -> Option<BlankParagraph> {
        self.blank_at(self.caret.offset)
    }

    fn blank_at(&self, offset: usize) -> Option<BlankParagraph> {
        let (row, block) = self.empty_rows.at_source(&self.index, offset)?;
        let (step, baseline) = self.paragraph_geometry();
        let (origin, next) = self.layout().block_origin(block);
        let top = origin + step * row as f32;
        let y = top + baseline - self.metrics().ascent();
        Some(BlankParagraph {
            next,
            top,
            caret: Rect::new(self.inset, y, 1.0, self.metrics().line_height()),
        })
    }

    /// The caret of an empty paragraph which has no layout line of its own.
    pub fn blank_caret(&self) -> Option<Rect> {
        self.blank.map(|blank| blank.caret)
    }

    /// Document origin of a real layout line, including empty paragraphs.
    pub fn line_y(&self, y: f32) -> f32 {
        let rows = self.empty_rows.before_y(&self.layout(), y);
        y + rows as f32 * self.paragraph_geometry().0
    }

    fn project_y(&self, y: f32) -> (f32, Option<usize>) {
        self.empty_rows
            .at_y(&self.index, &self.layout(), self.paragraph_geometry().0, y)
    }

    /// Document y to layout y, or None inside an empty paragraph.
    pub fn layout_y(&self, y: f32) -> Option<f32> {
        let (y, offset) = self.project_y(y);
        offset.is_none().then_some(y)
    }

    /// Insertion position of an empty paragraph at this document y.
    pub fn blank_offset_at(&self, y: f32) -> Option<usize> {
        self.project_y(y).1
    }

    /// Scrollable document height, including empty paragraphs.
    pub fn document_height(&self) -> f32 {
        self.engine.total_height() + self.empty_rows.count() as f32 * self.paragraph_geometry().0
    }

    /// The visible viewport at the current scroll offset.
    pub fn viewport(&self) -> Viewport {
        let layout = self.layout();
        if self.empty_rows.count() == 0 {
            return layout.viewport(self.scroll, self.viewport_height);
        }
        let top = self.project_y(self.scroll).0;
        let bottom = self.project_y(self.scroll + self.viewport_height).0;
        Viewport {
            top: self.scroll,
            height: self.viewport_height,
            ..layout.viewport(top, bottom - top)
        }
    }

    /// The caret stops of visual line `line` in the current layout.
    ///
    /// The walk hit testing uses, exposed so the shell's paint plan derives
    /// text-run widths, find spans and composition geometry from the layout's
    /// own shaped clusters instead of re-measuring per char.
    pub fn line_stops(&self, line: usize) -> Option<LineStops> {
        self.layout().line_stops(line)
    }

    /// The block containing `source`, clamped like the layout: offsets in a
    /// gap between blocks belong to the block before them.
    pub fn block_at_source(&self, source: usize) -> Option<usize> {
        self.block_containing(source)
    }

    /// The link, image or autolink whose source span encloses `offset`.
    ///
    /// The nearest enclosing construct wins: emphasis inside a link's label
    /// still resolves the link, while an image inside a link's label is
    /// smaller and resolves the image. Inline links, reference links resolved
    /// against the document's definitions and autolinks all come from the same
    /// inline parse, so a reference the document does not define resolves
    /// nothing (the parse produces no link for it).
    ///
    /// The offset is an absolute source byte offset, the caret's coordinate
    /// system. The link range is half-open: an offset exactly at its end is
    /// outside it. The containing block's links are cached until the document
    /// revision or the block changes, so pointer feedback (a hand cursor over
    /// a link) parses each block once, not once per mouse move. An offset no
    /// block contains is clamped by the layout to the nearest block, so it
    /// still resolves nothing unless a link span there encloses it.
    pub fn link_at(&self, offset: usize) -> Option<LinkInfo> {
        let block = self.block_containing(offset)?;
        let revision = self.index.revision();
        let mut cache = self.link_cache.borrow_mut();
        let stale = cache.as_ref().map_or(true, |entry| {
            entry.revision != revision || entry.block != block
        });
        if stale {
            // The retained map is authoritative while it is valid; after an
            // edit that may have changed a definition the index's rebuilt map
            // is.
            let definitions = if self.definitions_valid {
                &self.definitions
            } else {
                self.index.definitions()
            };
            let mut inline = InlineCache::with_capacity(1);
            let parse = inline.parse_tree_with(&self.index, block, definitions);
            *cache = Some(LinkCacheEntry {
                revision,
                block,
                links: parse.links.clone(),
            });
        }
        let links = &cache.as_ref().expect("filled above").links;
        links
            .iter()
            .filter(|link| link.range.start <= offset && offset < link.range.end)
            .min_by_key(|link| link.range.end - link.range.start)
            .cloned()
    }

    // -- external position setters ----------------------------------------

    /// Place the caret (collapsing the selection), normalized to a legal
    /// caret position.
    pub fn set_caret(&mut self, caret: Caret) {
        self.typing.clear();
        self.engine.prepare_position(&self.index, caret.offset);
        let caret = self.normalize_caret(caret);
        self.caret = caret;
        self.selection = Selection::caret(caret);
        self.desired_x = None;
        self.history.seal();
        self.settle();
    }

    /// Place a selection, normalizing both ends.
    ///
    /// The head is normalized and installed first so the layout is revealed at
    /// the final caret, then both ends are normalized again against that
    /// layout: moving the caret can turn a revealed widget back into an atomic
    /// one, which can leave the other end inside it (F-AR-005).
    pub fn set_selection(&mut self, selection: Selection) {
        self.typing.clear();
        self.engine
            .prepare_position(&self.index, selection.head.offset);
        self.engine
            .prepare_position(&self.index, selection.anchor.offset);
        self.caret = self.normalize_caret(selection.head);
        self.selection = Selection::new(selection.anchor, self.caret);
        self.desired_x = None;
        self.history.seal();
        self.settle();
        let anchor = self.normalize_caret(self.selection.anchor);
        let head = self.normalize_caret(self.selection.head);
        self.selection = Selection::new(anchor, head);
        self.caret = head;
        self.settle();
    }

    /// Place a selection from `anchor` to `head`: the two-caret form of
    /// [`set_selection`](Self::set_selection).
    pub fn set_selection_ends(&mut self, anchor: Caret, head: Caret) {
        self.set_selection(Selection::new(anchor, head));
    }

    /// Whether to show local Markdown when editing outside source mode.
    pub fn reveal_syntax(&self) -> bool {
        self.reveal_syntax
    }

    /// Reveal state of the active presentation.
    pub fn reveal(&self) -> Reveal {
        if self.reveal_syntax && !self.index.is_source() {
            Reveal::caret(self.caret.offset)
        } else {
            Reveal::NONE
        }
    }

    /// Switch from rendered to hybrid editing or back. The document,
    /// history and raw source offsets belong to both modes.
    pub fn set_reveal_syntax(&mut self, reveal: bool) -> EditOutcome {
        if self.reveal_syntax == reveal {
            return EditOutcome::default();
        }
        self.reveal_syntax = reveal;
        self.refresh_presentation()
    }

    /// Update Markdown presentation without re-indexing or changing history.
    /// Retained alternate layouts notice the new option set on their next sync.
    pub fn set_document_options(&mut self, options: kern_core::DocumentOptions) -> EditOutcome {
        if self.index.options() == options {
            return EditOutcome::default();
        }
        self.search_history = None;
        self.write_index().set_options(options);
        if let Some(other) = &mut self.alternate {
            Arc::make_mut(&mut other.index).set_options(options);
        }
        if let Some(nav) = &mut self.navigation {
            Arc::make_mut(&mut nav.index).set_options(options);
        }
        self.refresh_presentation()
    }

    fn refresh_presentation(&mut self) -> EditOutcome {
        let mut outcome = EditOutcome::default();
        self.typing.clear();
        if self.index.is_source() {
            return outcome;
        }
        let selection = self.selection;
        let scroll = self.scroll;
        let follow = self
            .caret_rect()
            .is_some_and(|r| r.bottom() > scroll && r.y < scroll + self.viewport_height);
        self.history.seal();
        self.desired_x = None;
        self.rebuild_layout(&mut outcome);
        self.normalize_after_toggle();
        if follow {
            self.follow_caret();
        }
        self.prepare_viewport();
        outcome.viewport_changed |= scroll != self.scroll;
        outcome.selection_changed = selection != self.selection;
        outcome
    }

    fn normalize_after_toggle(&mut self) {
        self.selection = self.selection_with_atomic_anchor(self.selection);
        let old = self.selection;
        let head = self.normalize_caret_fixed(old.head);
        let anchor = if old.is_collapsed() {
            head
        } else {
            self.normalize_caret_fixed(old.anchor)
        };
        self.caret = head;
        self.selection = Selection::new(anchor, head);
        if self.reveal().caret.is_some() && self.revealed_caret != self.caret.offset {
            self.rebuild_layout(&mut EditOutcome::default());
        }
    }

    /// Switch the projection of the same document. The history and IME
    /// composition refer to source offsets so both survive re-indexing.
    pub fn set_source_mode(&mut self, source: bool) -> EditOutcome {
        if self.index.is_source() == source {
            return EditOutcome::default();
        }
        let selection = self.selection;
        let scroll = self.scroll;
        // A reader may have scrolled far away from the insertion point.
        // Re-anchor by source position because line numbers, heights and
        // wrapping all change when the markers appear or disappear.
        let follow = self
            .caret_rect()
            .is_some_and(|r| r.bottom() > scroll && r.y < scroll + self.viewport_height);
        let layout = self.layout();
        let (top, blank) = self.project_y(scroll);
        let anchor = blank.map(|offset| (offset, 0.0)).or_else(|| {
            let line = layout.line(layout.line_at_y(top)?)?;
            Some((line.source.start, top - line.y))
        });
        self.typing.clear();
        let mut projection = self.project_mode(source);
        debug_assert_eq!(projection.index.is_source(), source);
        debug_assert_eq!(projection.index.revision(), self.index.revision());
        self.retire_search();
        self.search_history = None;
        std::mem::swap(&mut self.index, &mut projection.index);
        std::mem::swap(&mut self.engine, &mut projection.engine);
        std::mem::swap(&mut self.definitions, &mut projection.definitions);
        std::mem::swap(&mut self.empty_rows, &mut projection.empty_rows);
        self.engine.set_inset(self.inset);
        // Keep only sparse layouts. Bound the retained block metadata and
        // never retain an index whose references still need to be refreshed.
        if self.definitions_valid
            && projection.engine.is_windowed()
            && projection.index.blocks().len() <= 300_000
            && projection.engine.resident_blocks() <= 384
        {
            self.alternate = Some(projection);
        } else if self.definitions_valid && self.track_navigation && self.index.is_source() {
            self.navigation = Some(navigation::Navigation::from_rendered(
                projection.index,
                projection.definitions,
            ));
        }
        self.definitions_valid = true;
        self.link_cache.get_mut().take();
        self.history.clear_trace();
        // Reveal at the old head *before* normalizing. A caret inside
        // image or math syntax must not jump out of its widget.
        self.layout_dirty = true;
        self.rebuild_layout(&mut EditOutcome::default());
        self.history.seal();
        self.desired_x = None;
        self.normalize_after_toggle();
        if let Some((offset, dy)) = anchor {
            self.engine.prepare_position(&self.index, offset);
            let layout = self.layout();
            if let Some(line) = layout.line_at_source(offset).and_then(|i| layout.line(i)) {
                self.scroll = self.line_y(line.y) + dy.min(line.height);
                self.clamp_scroll();
                if follow {
                    self.follow_caret();
                }
            }
        }
        self.prepare_viewport();
        EditOutcome {
            layout_rebuilt: true,
            viewport_changed: scroll != self.scroll,
            selection_changed: selection != self.selection,
            ..EditOutcome::default()
        }
    }

    /// Scroll to `scroll_y`, clamped to the document.
    ///
    /// Equivalent to [`Command::ScrollTo`]; the caret does not follow (an
    /// explicit scroll may take it off screen until the next motion).
    pub fn scroll_to(&mut self, scroll_y: f32) {
        self.apply(Command::ScrollTo(scroll_y));
    }

    /// Change the viewport height, re-clamp the scroll and keep the caret in
    /// view.
    ///
    /// Equivalent to [`Command::SetViewportHeight`].
    pub fn set_viewport_height(&mut self, height: f32) {
        self.apply(Command::SetViewportHeight(height));
    }

    /// Change the full layout width, rewrap (recentering a readable column)
    /// and keep the caret in view.
    ///
    /// Equivalent to [`Command::SetWidth`].
    pub fn set_width(&mut self, width: f32) {
        self.apply(Command::SetWidth(width));
    }

    /// Set (or clear) the readable column width, re-wrap and keep the caret
    /// in view.
    ///
    /// The width is in layout pixels - a host holding a logical (96 DPI)
    /// setting scales it by its DPI before calling. The column is centered in
    /// the current width, so a later [`set_width`](Self::set_width) re-derives
    /// the inset. A non-finite or non-positive value clears it (full width),
    /// like the config's normalization. Equivalent to
    /// [`Command::SetReadableWidth`].
    pub fn set_readable_width(&mut self, readable: Option<f32>) {
        self.apply(Command::SetReadableWidth(readable));
    }

    /// Replace the text metrics (a DPI change) and re-lay out the document.
    ///
    /// The document is untouched: every block is re-measured with the new
    /// metrics, the caret keeps its source offset unless the new geometry
    /// makes it illegal (it is re-normalized like any external setter), the
    /// selection ends are clamped the same way, and the scroll offset is
    /// re-clamped with the caret brought back into view.
    pub fn set_metrics(&mut self, metrics: M) -> EditOutcome {
        self.reconfigure(Some(metrics), self.readable_width)
    }

    /// Apply new image or diagram dimensions without sealing an undo group,
    /// revealing syntax, moving the selection or scrolling back to the caret.
    pub fn refresh_widgets(&mut self, changed: impl Fn(&kern_core::WidgetKind) -> bool) {
        let pinned = self.scroll > 0.0 && self.scroll >= self.max_scroll();
        let top = self.project_y(self.scroll).0;
        self.scroll += self.engine.refresh_widgets(&self.index, top, &changed);
        if let Some(other) = &mut self.alternate {
            other.engine.refresh_widgets(&other.index, 0.0, &changed);
        }
        if pinned {
            self.scroll = self.max_scroll();
        }
        self.desired_x = None;
        self.clamp_scroll();
        self.prepare_viewport();
    }

    /// Apply a metrics change and/or a readable-width change with one layout.
    ///
    /// `metrics` replaces the text metrics when `Some`; `readable` is the
    /// desired readable width (`None` is full width) and is applied only when
    /// it differs. Both are staged on the engine before the single sync, so a
    /// settings change that touches font size and readable width together
    /// re-wraps once instead of twice. The caret/selection handling is
    /// [`set_metrics`](Self::set_metrics)'s.
    pub fn reconfigure(&mut self, metrics: Option<M>, readable: Option<f32>) -> EditOutcome {
        let mut outcome = EditOutcome::default();
        let readable = readable.filter(|width| width.is_finite() && *width > 0.0);
        let readable_changed = readable != self.readable_width;
        let metrics_changed = metrics.is_some();
        if let Some(metrics) = metrics {
            self.release_alternate();
            self.engine.set_metrics(metrics);
        }
        if readable_changed || metrics_changed {
            self.readable_width = readable;
            self.refresh_inset();
        }
        if !metrics_changed && !readable_changed {
            return outcome;
        }
        // A layout-input change ends the open undo run, exactly like the
        // `SetWidth`/`SetReadableWidth` commands do.
        self.history.seal();
        // The document did not change, so the retained definitions stay
        // valid; the engine's metrics/inset flags defeat its idle early-outs.
        self.rebuild_layout(&mut outcome);
        // Neither metrics nor the inset change the display map, so caret and
        // anchor stay legal; normalizing is defensive (a stored position can
        // still be a non-fixed point) and any move is reported, never silent.
        let caret = self.normalize_caret_fixed(self.caret);
        let caret_moved = caret != self.caret;
        if caret_moved {
            self.caret = caret;
            outcome.selection_changed = true;
        }
        self.selection.head = self.caret;
        let anchor = self.normalize_caret_fixed(self.selection.anchor);
        if anchor != self.selection.anchor {
            self.selection.anchor = anchor;
            outcome.selection_changed = true;
        }
        self.desired_x = None;
        // The caret may have moved to a different reveal: settle the layout
        // at its final position so the state stays "fresh" for the next read.
        if caret_moved {
            self.sync_layout(&mut outcome);
        }
        let scroll_before = self.scroll;
        self.follow_caret();
        self.prepare_viewport();
        if self.scroll != scroll_before {
            outcome.viewport_changed = true;
        }
        outcome
    }

    // -- command interpreter ----------------------------------------------

    /// Apply one command and return what it changed.
    pub fn apply(&mut self, command: Command) -> EditOutcome {
        let mut outcome = EditOutcome::default();
        self.history.clear_trace();
        if matches!(
            command,
            Command::Move(_)
                | Command::Select(_)
                | Command::SelectAll
                | Command::ReplaceRange { .. }
                | Command::ReplaceBatch { .. }
                | Command::ReplaceAll { .. }
                | Command::Undo
                | Command::Redo
                | Command::Join
                | Command::Enter
                | Command::Indent
                | Command::Outdent
                | Command::Backspace
                | Command::Delete
                | Command::DeleteSelection
                | Command::DeleteWordBackward
                | Command::DeleteWordForward
                | Command::ToggleTask(_)
        ) {
            self.typing.clear();
        }
        // Preserve legal undo positions verbatim. Normalizing an anchor
        // again at hidden syntax can drift it (F-AR-002).
        let restoring = matches!(command, Command::Undo);
        let redoing = matches!(command, Command::Redo);
        let edit = matches!(
            command,
            Command::Insert(_)
                | Command::InsertPaste(_)
                | Command::ToggleFormat(_)
                | Command::ToggleTask(_)
                | Command::Backspace
                | Command::Delete
                | Command::DeleteSelection
                | Command::DeleteWordBackward
                | Command::DeleteWordForward
                | Command::Enter
                | Command::Join
                | Command::Indent
                | Command::Outdent
                | Command::ReplaceRange { .. }
                | Command::ReplaceBatch { .. }
                | Command::ReplaceAll { .. }
        );
        let follow = matches!(
            command,
            Command::Move(_)
                | Command::Select(_)
                | Command::SelectAll
                | Command::Insert(_)
                | Command::InsertPaste(_)
                | Command::ToggleFormat(_)
                | Command::Backspace
                | Command::Delete
                | Command::DeleteSelection
                | Command::DeleteWordBackward
                | Command::DeleteWordForward
                | Command::Enter
                | Command::Join
                | Command::Indent
                | Command::Outdent
                | Command::ReplaceRange { .. }
                | Command::ReplaceBatch { .. }
                | Command::ReplaceAll { .. }
                | Command::CommitComposition(_)
                | Command::Undo
                | Command::Redo
                | Command::SetWidth(_)
                | Command::SetReadableWidth(_)
                | Command::SetViewportHeight(_)
        );
        match command {
            Command::Move(motion) => self.move_caret(motion, false, &mut outcome),
            Command::Select(motion) => self.move_caret(motion, true, &mut outcome),
            Command::SelectAll => {
                self.caret = Caret::after(self.doc_end());
                self.selection = Selection::new(Caret::before(0), self.caret);
                self.desired_x = None;
                outcome.selection_changed = true;
            }
            Command::ToggleTask(offset) => {
                self.engine.prepare_position(&self.index, offset);
                let layout = self.layout();
                let task = layout
                    .block_at_source(offset)
                    .and_then(|block| layout.block_display_map(block))
                    .and_then(|map| {
                        let entry = map.entries().get(map.entry_at_source(offset)?)?;
                        if map.block().start + entry.source.start + 1 != offset {
                            return None;
                        }
                        match entry.kind.block_marker() {
                            Some(kern_core::BlockMarkerRole::TaskBox { checked }) => Some(checked),
                            _ => None,
                        }
                    });
                if let Some(checked) = task {
                    let buffer = self.index.text_buffer();
                    let compact = buffer.char_at(buffer.byte_to_char(offset)) == Some(']');
                    let mut selection = self.selection;
                    if compact {
                        // Expanding [] to [x] inserts one byte before the
                        // closing bracket. Keep both endpoints on their text.
                        for endpoint in [&mut selection.anchor, &mut selection.head] {
                            if endpoint.offset >= offset {
                                endpoint.offset += 1;
                            }
                        }
                    }
                    self.replace_source_parked(
                        offset..offset + usize::from(!compact),
                        if checked { " " } else { "x" },
                        GroupKind::None,
                        Some(selection),
                        &mut outcome,
                    );
                }
            }
            Command::ToggleFormat(format) => {
                self.toggle_format(format, &mut outcome);
                if outcome.format_unavailable {
                    return outcome;
                }
            }
            Command::Insert(text) => self.insert_text(&text, &mut outcome),
            Command::InsertPaste(text) => self.insert_paste(&text, &mut outcome),
            Command::Backspace => self.backspace(&mut outcome),
            Command::Delete => self.delete_forward(&mut outcome),
            Command::DeleteSelection => self.delete_selection(&mut outcome),
            Command::DeleteWordBackward => self.delete_word(false, &mut outcome),
            Command::DeleteWordForward => self.delete_word(true, &mut outcome),
            Command::Enter => self.enter(&mut outcome),
            Command::Join => self.join(&mut outcome),
            Command::Indent => self.indent(false, &mut outcome),
            Command::Outdent => self.indent(true, &mut outcome),
            Command::ReplaceRange { range, text } => {
                self.replace_source(range, &text, GroupKind::None, &mut outcome);
            }
            Command::ReplaceBatch { range, text } => {
                let unchanged = text.len() == range.len()
                    && self
                        .index
                        .text_buffer()
                        .snapshot()
                        .get_byte_slice(range.clone())
                        .is_some_and(|s| s == text.as_str());
                if !unchanged {
                    let at = range.start;
                    self.replace_source_parked(
                        range,
                        &text,
                        GroupKind::None,
                        Some(Selection::caret(Caret::before(at))),
                        &mut outcome,
                    );
                }
            }
            Command::ReplaceAll { query, replacement } => {
                self.replace_all(&query, &replacement, &mut outcome)
            }
            Command::Undo => self.restore_step(true, &mut outcome),
            Command::Redo => self.restore_step(false, &mut outcome),
            Command::SealHistory => {}
            Command::Scroll(delta) => {
                let before = self.scroll;
                self.scroll += if delta.is_nan() { 0.0 } else { delta };
                self.clamp_scroll();
                outcome.viewport_changed = self.scroll != before;
            }
            Command::ScrollTo(y) => {
                let before = self.scroll;
                self.scroll = if y.is_nan() { 0.0 } else { y };
                self.clamp_scroll();
                outcome.viewport_changed = self.scroll != before;
            }
            Command::SetViewportHeight(height) => {
                let before_height = self.viewport_height;
                let before_scroll = self.scroll;
                self.viewport_height = if height.is_nan() {
                    0.0
                } else {
                    height.max(0.0)
                };
                self.clamp_scroll();
                outcome.viewport_changed =
                    self.viewport_height != before_height || self.scroll != before_scroll;
            }
            Command::SetWidth(width) => {
                self.width = width;
                self.layout_dirty = true;
                self.refresh_inset();
            }
            Command::SetReadableWidth(readable) => {
                let readable = readable.filter(|width| width.is_finite() && *width > 0.0);
                if readable != self.readable_width {
                    self.readable_width = readable;
                    self.refresh_inset();
                }
            }
            Command::SetComposition(composition) => {
                self.set_composition_in(composition, &mut outcome)
            }
            Command::UpdateComposition(text) => self.update_composition_in(&text, &mut outcome),
            Command::CommitComposition(text) => {
                self.commit_composition_in(text.as_deref(), &mut outcome)
            }
            Command::CancelComposition => self.cancel_composition_in(&mut outcome),
        }
        if !edit {
            self.history.seal();
        }
        self.sync_layout(&mut outcome);
        // Undo can restore an anchor recorded in the other view. The head
        // already controls the reveal, but the anchor might now be hidden.
        if restoring && outcome.document_changed {
            if self.rendered() {
                self.normalize_after_toggle();
            } else {
                self.selection = self.selection_with_atomic_anchor(self.selection);
            }
        } else if outcome.needs_repaint() {
            // Redo records the post-edit state before the normal selection
            // pass. Re-run that pass, including its direction affinity.
            if redoing && self.rendered() {
                self.normalize_after_toggle();
            }
            self.settle_selection();
        }
        if follow && self.follow_caret() {
            outcome.viewport_changed = true;
        }
        if outcome.needs_repaint() || outcome.document_changed {
            let before = self.scroll;
            self.prepare_viewport();
            outcome.viewport_changed |= before != self.scroll;
        }
        outcome
    }

    // -- layout synchronization -------------------------------------------

    /// Keep the retained definitions map in the document's current
    /// coordinates after one primitive edit.
    ///
    /// The index knows whether the edit is isolated from definitions.
    /// Keep using the rebased map even for Enter and bracket keystrokes
    /// in unrelated paragraphs.
    fn note_edit(&mut self) {
        self.update_navigation();
        if !self.index.is_source() && self.definitions_valid {
            self.definitions_valid = Arc::make_mut(&mut self.definitions).rebase_index(&self.index);
        }
        crate::find::SearchHistory::record(
            &mut self.search_history,
            &self.index,
            self.definitions_valid,
        );
    }

    /// Sync the layout with the caret revealed.
    fn rebuild_layout(&mut self, outcome: &mut EditOutcome) {
        if !self.definitions_valid {
            self.definitions = Arc::new(self.index.definitions().clone());
            self.definitions_valid = true;
        }
        let scroll_before = self.scroll;
        let stats = self.engine.sync_with_definitions(
            &self.index,
            self.width,
            self.reveal(),
            &self.definitions,
        );
        if stats.definitions_changed {
            // The engine rebuilt the map from the index; take its copy.
            self.definitions = Arc::new(self.index.definitions().clone());
        }
        self.revealed_caret = self.caret.offset;
        self.layout_dirty = false;
        self.prepare_selection();
        self.sync_empty_rows();
        self.clamp_scroll();
        if self.scroll != scroll_before {
            outcome.viewport_changed = true;
        }
        // `layout_rebuilt` keeps its name for the shell; it now means "layout
        // work happened", which is exactly a non-empty sync.
        outcome.layout_rebuilt = !stats.is_empty();
    }

    /// Rebuild when the layout no longer matches the document, the width or
    /// the revealed caret.
    fn sync_layout(&mut self, outcome: &mut EditOutcome) {
        if self.layout_dirty
            || (self.reveal().caret.is_some() && self.caret.offset != self.revealed_caret)
        {
            self.rebuild_layout(outcome);
        } else if self.caret.offset != self.revealed_caret {
            self.prepare_selection();
            self.revealed_caret = self.caret.offset;
            self.blank = self.blank_paragraph();
        }
    }

    /// Re-derive the content inset from the width and the readable width.
    ///
    /// The engine keeps the inset as part of its layout state: changing it
    /// re-wraps every block (like a width change) on the next sync. A readable
    /// width that does not fit the window is no margin, never a negative one.
    fn refresh_inset(&mut self) {
        let inset = self
            .metrics()
            .document_inset(self.width, self.readable_width);
        if inset != self.inset {
            self.inset = inset;
            self.engine.set_inset(inset);
            self.layout_dirty = true;
            // `desired_x` is an absolute client column captured for a run of
            // vertical motions. The text origin just moved, so the stored x no
            // longer names the same text column: drop it and let the next
            // motion re-capture from the caret (the same reason `set_metrics`
            // clears it). F-TR-001/F-AR-001.
            self.desired_x = None;
        }
    }

    /// Sync the layout and keep the caret in view (for positional setters).
    fn settle(&mut self) {
        let mut outcome = EditOutcome::default();
        self.sync_layout(&mut outcome);
        self.follow_caret();
        self.prepare_viewport();
    }

    /// A selection made in source view can start inside an image, formula
    /// or diagram that the rendered view now shows as one object. Include
    /// the entire object, matching selection extension. All other source
    /// positions and affinities stay exact, including adjacent hidden runs.
    fn selection_with_atomic_anchor(&self, selection: Selection) -> Selection {
        let at = selection.anchor.offset;
        if selection.is_collapsed() || self.index.is_source() {
            return selection;
        }
        let layout = self.layout();
        let Some(map) = self
            .block_containing(at)
            .and_then(|block| layout.block_display_map(block))
        else {
            return selection;
        };
        let Some(entry) = map.entry_at_source(at).map(|i| &map.entries()[i]) else {
            return selection;
        };
        // Entry lookup clamps to the nearest block, even in paragraph
        // gaps. Require a position strictly inside the object.
        let offset = at.saturating_sub(map.block().start);
        if !matches!(
            entry.kind,
            DisplayKind::Widget { .. } | DisplayKind::Math { .. }
        ) || offset <= entry.source.start
            || offset >= entry.source.end
        {
            return selection;
        }
        let affinity = if at < selection.head.offset {
            Affinity::Before
        } else {
            Affinity::After
        };
        Selection::new(
            Self::normalize_in_block_map(&map, at, affinity),
            selection.head,
        )
    }

    /// Re-normalize the selection anchor against the current layout.
    ///
    /// Moving the caret changes which Markdown is revealed and with it whether
    /// a widget is atomic: an anchor that was legal text while the widget was
    /// revealed can end up strictly inside the hidden widget (F-AR-005). The
    /// head is the caret, which the reveal is computed at, so it is already
    /// legal; only the anchor needs re-checking. The anchor's affinity is
    /// pointed toward the head, so a range that crosses the widget keeps it on
    /// the selected side instead of collapsing at an arbitrary edge.
    fn settle_selection(&mut self) {
        if self.selection.is_collapsed() {
            return;
        }
        let head = self.caret;
        let anchor = self.selection.anchor;
        let anchor = if anchor.offset <= head.offset {
            Caret::new(anchor.offset, Affinity::Before)
        } else {
            Caret::new(anchor.offset, Affinity::After)
        };
        let anchor = self.normalize_caret(anchor);
        self.selection = Selection::new(anchor, head);
    }

    // -- coordinate helpers ------------------------------------------------

    /// Document length in bytes.
    fn doc_end(&self) -> usize {
        self.index.text_buffer().len_bytes()
    }

    /// Whether `offset` is a char boundary of the document.
    fn is_char_boundary(&self, offset: usize) -> bool {
        let buffer = self.index.text_buffer();
        offset <= buffer.len_bytes() && buffer.char_to_byte(buffer.byte_to_char(offset)) == offset
    }

    /// The char starting at byte `offset`.
    fn char_at(&self, offset: usize) -> Option<char> {
        let buffer = self.index.text_buffer();
        buffer.char_at(buffer.byte_to_char(offset))
    }

    /// Start of the char before byte `offset` (a char boundary).
    fn prev_char_offset(&self, offset: usize) -> usize {
        let buffer = self.index.text_buffer();
        let char_index = buffer.byte_to_char(offset);
        buffer.char_to_byte(char_index.saturating_sub(1))
    }

    /// The block whose source range contains `source`, clamped to the nearest
    /// block (see [`Layout`](kern_layout::Layout::block_at_source)).
    fn block_containing(&self, source: usize) -> Option<usize> {
        self.layout().block_at_source(source)
    }

    /// The index block containing `source`, clamped like the layout.
    ///
    /// Used right after an edit, when the layout's block table is stale and
    /// only the index is authoritative.
    fn index_block_at(&self, source: usize) -> Option<usize> {
        Self::block_in(&self.index, source)
    }

    fn block_in(index: &BlockIndex, source: usize) -> Option<usize> {
        let blocks = index.blocks();
        if blocks.is_empty() {
            return None;
        }
        let char_offset = index.text_buffer().byte_to_char(source);
        Some(
            blocks
                .partition_point(|block| block.range.start <= char_offset)
                .saturating_sub(1)
                .min(blocks.len() - 1),
        )
    }

    /// Start of the block after `block`, if any.
    fn next_block_start(&self, block: usize) -> Option<usize> {
        self.layout().block(block + 1).map(|next| next.source.start)
    }

    /// The last caret stop strictly inside `block`'s display.
    ///
    /// Used when moving left across a block boundary: landing exactly on the
    /// next block's start would keep the caret owned by the next block (the
    /// layout assigns a shared boundary to the later block), so the move has
    /// to stop one caret position earlier.
    fn last_stop_before(&self, block: usize) -> Caret {
        let layout = self.layout();
        let Some(map) = layout.block_display_map(block) else {
            let start = layout
                .block_source_range(block)
                .map_or(0, |range| range.start);
            return Caret::before(start);
        };
        let mut display = map.display().end;
        while display > map.display().start {
            display -= 1;
            if map.is_caret_position(display) {
                return Caret::new(
                    map.display_to_source_with(display, Affinity::Before),
                    Affinity::Before,
                );
            }
        }
        Caret::before(map.block().start)
    }

    /// x of the caret in the current layout.
    fn caret_x(&self, caret: Caret) -> f32 {
        self.rect_of(caret).map_or(0.0, |rect| rect.x)
    }

    /// The caret rectangle for a position in the current layout.
    fn rect_of(&self, caret: Caret) -> Option<Rect> {
        if let Some(blank) = self.blank.filter(|_| self.caret.offset == caret.offset) {
            return Some(blank.caret);
        }
        // The code header is chrome in the rendered view. Paint where
        // text will be inserted without changing the raw selection offset.
        let mut caret = caret;
        if self.rendered()
            && self
                .block_containing(caret.offset)
                .is_some_and(|i| self.index.blocks()[i].semantic_leaf() == BlockKind::FencedCode)
        {
            let pos = self.after_prefix(caret.offset);
            if pos != caret.offset {
                caret = Caret::after(pos);
            }
        }
        let mut rect = self
            .layout()
            .caret_rect_with(caret.offset, caret.affinity)?;
        rect.y = self.line_y(rect.y);
        Some(rect)
    }

    /// The visual line the caret is painted on.
    ///
    /// This is the layout's own ownership rule (a source offset shared by two
    /// lines belongs to the line the caret is drawn on, which depends on the
    /// affinity), derived from the painted rectangle so it can never drift
    /// from [`LayoutView::caret_rect_with`].
    fn painted_line(&self, caret: Caret) -> Option<usize> {
        let rect = self.rect_of(caret)?;
        self.layout().line_at_y(self.layout_y(rect.y)?)
    }

    /// The caret at `source` with the affinity that paints on `line`,
    /// preferring `preferred` when both do.
    ///
    /// At a shared visual-line boundary one affinity paints on each line
    /// (`Before` on the earlier, `After` on the later); everywhere else both
    /// agree. This is how a motion names the line it lands on instead of
    /// letting the default affinity decide.
    fn caret_on_line(&self, source: usize, line: usize, preferred: Affinity) -> Caret {
        let preferred = Caret::new(source, preferred);
        if self.painted_line(preferred) == Some(line) {
            return preferred;
        }
        let flipped = Caret::new(
            source,
            match preferred.affinity {
                Affinity::Before => Affinity::After,
                Affinity::After => Affinity::Before,
            },
        );
        if self.painted_line(flipped) == Some(line) {
            return flipped;
        }
        preferred
    }

    /// Normalize a caret inside one display map: snap the display offset to a
    /// legal caret position and map it back to source.
    fn normalize_in_map(map: &DisplayMap, offset: usize, affinity: Affinity) -> Caret {
        let display = map.normalize_caret_position(map.source_to_display(offset, affinity));
        Caret::new(map.display_to_source_with(display, affinity), affinity)
    }

    /// [`normalize_in_map`](Self::normalize_in_map) over a rebased block map.
    fn normalize_in_block_map(
        map: &kern_layout::BlockMap<'_>,
        offset: usize,
        affinity: Affinity,
    ) -> Caret {
        let display = map.normalize_caret_position(map.source_to_display(offset, affinity));
        Caret::new(map.display_to_source_with(display, affinity), affinity)
    }

    /// Display map of `block` at `reveal`, from the retained definitions map
    /// when it is valid.
    ///
    /// Falls back to the index's own (rebuilt) map when the retained one is
    /// stale, so a keystroke never pays a full definition parse on the common
    /// path.
    fn block_map(&self, block: usize, reveal: Reveal) -> Option<DisplayMap> {
        self.index.blocks().get(block)?;
        Some(DisplayMap::build_with_definitions(
            &mut InlineCache::with_capacity(1),
            &self.index,
            block,
            reveal,
            0,
            self.metrics().document_layout(),
            self.definitions_valid.then_some(&self.definitions),
        ))
    }

    /// Snap a caret to a legal position: char boundary, outside widgets, never
    /// between the units of a surrogate pair or CRLF break.
    fn normalize_caret(&self, caret: Caret) -> Caret {
        let offset = caret.offset.min(self.doc_end());
        let buffer = self.index.text_buffer();
        let offset = buffer.char_to_byte(buffer.byte_to_char(offset));
        let Some(block) = self.block_containing(offset) else {
            return Caret::new(offset, caret.affinity);
        };
        let layout = self.layout();
        let Some(range) = layout.block_source_range(block) else {
            return Caret::new(offset, caret.affinity);
        };
        if offset < range.start || offset > range.end {
            return Caret::new(offset, caret.affinity);
        }
        let Some(map) = layout.block_display_map(block) else {
            return Caret::new(offset, caret.affinity);
        };
        // Several source positions can share a pixel. Respect a command's
        // exact boundary (e.g. the inside edge of a bold marker) so a
        // subsequent replacement does not eat the delimiter.
        if self.rendered()
            && map.entry_at_source(offset).is_some_and(|i| {
                let entry = &map.entries()[i];
                let local = offset - range.start;
                local == entry.source.start || local == entry.source.end
            })
        {
            return Caret::new(offset, caret.affinity);
        }
        Self::normalize_in_block_map(&map, offset, caret.affinity)
    }

    /// Normalize to a fixed point.
    ///
    /// [`normalize_caret`](Self::normalize_caret) is not idempotent at hidden
    /// runs (one pass can land on a position a second pass moves again), so
    /// callers that re-validate a stored position iterate a bounded number of
    /// times instead of trusting a single pass.
    fn normalize_caret_fixed(&self, caret: Caret) -> Caret {
        let mut current = caret;
        for _ in 0..4 {
            let next = self.normalize_caret(current);
            if next == current {
                break;
            }
            current = next;
        }
        current
    }

    /// [`normalize_caret`](Self::normalize_caret) right after an edit, when the
    /// layout is stale: only the edited block's map is built (with the caret
    /// revealed, like the layout that follows).
    fn normalize_caret_fresh(&self, caret: Caret) -> Caret {
        let offset = caret.offset.min(self.doc_end());
        let buffer = self.index.text_buffer();
        let offset = buffer.char_to_byte(buffer.byte_to_char(offset));
        let Some(block) = self.index_block_at(offset) else {
            return Caret::new(offset, caret.affinity);
        };
        let Some(range) = self.index.block_byte_range(block) else {
            return Caret::new(offset, caret.affinity);
        };
        if offset < range.start || offset > range.end {
            return Caret::new(offset, caret.affinity);
        }
        let Some(map) = self.block_map(block, Reveal::caret(offset)) else {
            return Caret::new(offset, caret.affinity);
        };
        Self::normalize_in_map(&map, offset, caret.affinity)
    }

    // -- scrolling ---------------------------------------------------------

    /// Largest scroll offset: the document minus one viewport.
    fn max_scroll(&self) -> f32 {
        (self.document_height() - self.viewport_height).max(0.0)
    }

    /// Clamp the scroll offset into `[0, total - viewport]`.
    fn clamp_scroll(&mut self) {
        self.scroll = if self.scroll.is_nan() {
            0.0
        } else {
            self.scroll.clamp(0.0, self.max_scroll())
        };
    }

    /// Scroll the minimum amount that brings the caret back into view;
    /// returns whether the scroll offset changed.
    fn follow_caret(&mut self) -> bool {
        let before = self.scroll;
        let mut panned = false;
        if let Some(rect) = self.rect_of(self.caret) {
            panned = self.reveal_table_position(self.caret.offset, rect);
            if rect.y < self.scroll {
                self.scroll = rect.y;
            } else if rect.bottom() > self.scroll + self.viewport_height {
                self.scroll = rect.bottom() - self.viewport_height;
            }
        }
        self.clamp_scroll();
        panned || self.scroll != before
    }

    fn reveal_table_position(&mut self, offset: usize, rect: Rect) -> bool {
        if self.index.options().horizontal_tables {
            if let Some(block) = self.layout().block_at_source(offset) {
                if let Some(view) = self.layout().table_viewport(block) {
                    let margin = self.metrics().line_height().min(view.width * 0.2);
                    let delta = if rect.x < view.left {
                        rect.x - view.left - margin
                    } else if rect.x + rect.width > view.right() {
                        rect.x + rect.width - view.right() + margin
                    } else {
                        0.
                    };
                    if delta != 0. {
                        return self.pan_table(block, delta);
                    }
                }
            }
        }
        false
    }

    /// Vertically align a source range for a reader without moving the
    /// insertion point, changing selection, or expanding hidden syntax.
    /// A soft wrap belongs to the following line at the start of a range
    /// and the preceding line at its end.
    pub fn scroll_range_into_view(&mut self, range: Range<usize>, top: bool) {
        let offset = if top { range.start } else { range.end }.min(self.doc_end());
        let affinity = if range.is_empty() && offset == self.caret.offset {
            self.caret.affinity
        } else if top || range.is_empty() {
            Affinity::After
        } else {
            Affinity::Before
        };
        // Preparing a sparse page can refine preceding height estimates.
        // Realign against the final viewport after loading its neighbors.
        for _ in 0..2 {
            self.engine.prepare_position(&self.index, offset);
            let caret = self.normalize_caret(Caret::new(offset, affinity));
            let Some(rect) = self
                .blank_at(caret.offset)
                .map(|p| p.caret)
                .or_else(|| self.rect_of(caret))
            else {
                break;
            };
            self.reveal_table_position(caret.offset, rect);
            let next = if top {
                rect.y
            } else {
                rect.bottom() - self.viewport_height
            };
            self.scroll = next;
            self.clamp_scroll();
            self.prepare_viewport();
        }
    }

    /// Pan one overflowing table independently from vertical scrolling.
    pub fn pan_table(&mut self, block: usize, delta: f32) -> bool {
        self.engine.pan_table(&self.index, block, delta)
    }

    // -- motions -----------------------------------------------------------

    /// A document paragraph separator is one horizontal step. The parser
    /// leaves the second newline and extra empty paragraphs out of its block
    /// maps, so use the same row offsets as vertical motion and mouse hits.
    fn horizontal_step(&self, caret: Caret, forward: bool) -> Caret {
        let normal = || {
            if forward {
                self.step_right(caret)
            } else {
                self.step_left(caret)
            }
        };
        if !self.metrics().document_layout() {
            return normal();
        }
        let layout = self.layout();
        if let Some(blank) = self.blank {
            let adjacent =
                blank.top + self.paragraph_geometry().0 * if forward { 1.5 } else { -0.5 };
            if let Some(offset) = self.blank_offset_at(adjacent) {
                return Caret::before(offset);
            }
            return if forward {
                Caret::before(
                    layout
                        .line(blank.next)
                        .map_or(self.doc_end(), |line| line.source.start),
                )
            } else {
                blank
                    .next
                    .checked_sub(1)
                    .and_then(|line| layout.line(line))
                    .map_or(Caret::before(0), |line| self.last_stop_before(line.block))
            };
        }
        let Some(block) = layout.block_at_source(caret.offset) else {
            return normal();
        };
        let Some(range) = layout.block_source_range(block) else {
            return normal();
        };
        if !forward && caret.offset == range.start {
            if let Some(offset) = self.empty_rows.boundary(&self.index, block, false) {
                return Caret::before(offset);
            }
        }
        let mut target = normal();
        target.offset = self
            .index
            .text_buffer()
            .grapheme_boundary(target.offset, forward, true);
        if forward && target.offset >= range.end && caret.offset < range.end {
            if let Some(offset) = self.empty_rows.boundary(&self.index, block + 1, true) {
                return Caret::before(offset);
            }
            if let Some(offset) = self.next_block_start(block) {
                return Caret::before(offset);
            }
        }
        target
    }

    /// The next caret stop to the right of `caret`.
    fn step_right(&self, caret: Caret) -> Caret {
        let end = self.doc_end();
        if caret.offset >= end {
            return Caret::new(end, Affinity::Before);
        }
        let Some(block) = self.block_containing(caret.offset) else {
            return Caret::new(end, Affinity::Before);
        };
        let Some(range) = self.layout().block_source_range(block) else {
            return Caret::new(end, Affinity::Before);
        };
        if caret.offset < range.start {
            return Caret::new(range.start, Affinity::Before);
        }
        if caret.offset > range.end {
            return Caret::new(
                self.next_block_start(block).unwrap_or(end),
                Affinity::Before,
            );
        }
        if caret.offset == range.end {
            if let Some(map) = self.layout().block_display_map(block) {
                let after = map.display_to_source_with(map.display().end, Affinity::After);
                if after > caret.offset {
                    return Caret::new(after, Affinity::After);
                }
            }
            return Caret::new(
                self.next_block_start(block).unwrap_or(end),
                Affinity::Before,
            );
        }
        let layout = self.layout();
        let Some(map) = layout.block_display_map(block) else {
            return Caret::new(range.end, Affinity::After);
        };
        let display =
            map.normalize_caret_position(map.source_to_display(caret.offset, caret.affinity));
        let mut next = display + 1;
        while next <= map.display().end {
            if map.is_caret_position(next) {
                return Caret::new(
                    map.display_to_source_with(next, Affinity::After),
                    Affinity::After,
                );
            }
            next += 1;
        }
        let after = map.display_to_source_with(map.display().end, Affinity::After);
        if after > caret.offset {
            return Caret::new(after, Affinity::After);
        }
        Caret::new(
            self.next_block_start(block).unwrap_or(end),
            Affinity::Before,
        )
    }

    /// The next caret stop to the left of `caret`.
    fn step_left(&self, caret: Caret) -> Caret {
        if caret.offset == 0 {
            return Caret::new(0, Affinity::Before);
        }
        let Some(block) = self.block_containing(caret.offset) else {
            return Caret::new(0, Affinity::Before);
        };
        let Some(range) = self.layout().block_source_range(block) else {
            return Caret::new(0, Affinity::Before);
        };
        if caret.offset > range.end {
            return Caret::new(range.end, Affinity::After);
        }
        if caret.offset <= range.start {
            if block > 0 {
                return self.last_stop_before(block - 1);
            }
            if let Some(map) = self.layout().block_display_map(block) {
                let before = map.display_to_source_with(map.display().start, Affinity::Before);
                if before < caret.offset {
                    return Caret::new(before, Affinity::Before);
                }
            }
            return Caret::new(0, Affinity::Before);
        }
        let layout = self.layout();
        let Some(map) = layout.block_display_map(block) else {
            return Caret::new(range.start, Affinity::Before);
        };
        let display =
            map.normalize_caret_position(map.source_to_display(caret.offset, caret.affinity));
        let mut previous = display;
        while previous > map.display().start {
            previous -= 1;
            if map.is_caret_position(previous) {
                return Caret::new(
                    map.display_to_source_with(previous, Affinity::Before),
                    Affinity::Before,
                );
            }
        }
        let before = map.display_to_source_with(map.display().start, Affinity::Before);
        if before < caret.offset {
            return Caret::new(before, Affinity::Before);
        }
        if block > 0 {
            self.last_stop_before(block - 1)
        } else {
            Caret::new(0, Affinity::Before)
        }
    }

    /// One visual line up or down, keeping the desired column.
    ///
    /// The line the caret is *painted* on is the anchor (not the line its
    /// source offset belongs to by containment), so a caret at a soft-wrap
    /// boundary moves relative to what the user sees. The result's affinity is
    /// chosen so it paints on the target line.
    fn move_line(&self, caret: Caret, down: bool) -> Caret {
        let desired = self.desired_x.unwrap_or_else(|| self.caret_x(caret));
        let target = if let Some(blank) = self.blank {
            let adjacent = blank.top + self.paragraph_geometry().0 * if down { 1.5 } else { -0.5 };
            if let Some(offset) = self.blank_offset_at(adjacent) {
                return Caret::before(offset);
            }
            if down {
                blank.next
            } else if let Some(prev) = blank.next.checked_sub(1) {
                prev
            } else {
                return Caret::before(0);
            }
        } else {
            let Some(line_index) = self.painted_line(caret) else {
                return Caret::before(if down { self.doc_end() } else { 0 });
            };
            let layout = self.layout();
            if let Some(cell) = layout.cell_at(line_index, caret.offset, caret.affinity) {
                let y = if down {
                    cell.line.bottom() + 0.5
                } else {
                    cell.line.y - 0.5
                };
                if layout.line_at_y(y) == Some(line_index) {
                    let point = Point::new(desired, y);
                    if let Some(source) = layout.offset_at_point_with(point, Affinity::Before) {
                        let next = self
                            .directional_hit(line_index, source, point)
                            .unwrap_or_else(|| self.caret_in_cell(line_index, source, y));
                        let current = cell.line.source;
                        if layout
                            .cell_at(line_index, next.offset, next.affinity)
                            .is_some_and(|c| c.line.source != current)
                        {
                            return next;
                        }
                    }
                }
            }
            if self.empty_rows.count() > 0 {
                let top = self.line_y(layout.y_for_line(line_index));
                let adjacent = if down {
                    top + (layout.y_for_line(line_index + 1) - layout.y_for_line(line_index)) + 0.5
                } else {
                    top - 0.5
                };
                if let Some(offset) = self.blank_offset_at(adjacent) {
                    return Caret::before(offset);
                }
            }
            if down {
                line_index + 1
            } else if line_index == 0 {
                return Caret::before(0);
            } else {
                line_index - 1
            }
        };
        if target >= self.engine.line_count() {
            return Caret::after(self.doc_end());
        }
        let layout = self.layout();
        let mut line = layout.line(target).expect("target line exists");
        let mut target = target;
        if self.rendered()
            && layout.table_width(line.block).is_some()
            && line.line == 1
            && self.index.blocks()[line.block].starts_block()
        {
            let other = if down { target + 1 } else { target - 1 };
            if let Some(neighbor) = layout.line(other) {
                target = other;
                line = neighbor;
            }
        }
        let y = if down {
            line.y + 0.5
        } else {
            line.bottom() - 0.5
        };
        let point = Point::new(desired, y);
        let Some(source) = layout.offset_at_point_with(point, Affinity::Before) else {
            return caret;
        };
        if let Some(caret) = self.directional_hit(target, source, point) {
            return caret;
        }
        if layout.cell_at(target, source, Affinity::Before).is_some() {
            return self.caret_in_cell(target, source, y);
        }
        self.caret_on_line(
            source,
            target,
            if down {
                Affinity::After
            } else {
                Affinity::Before
            },
        )
    }

    /// At a soft cell wrap, a single source offset has two possible
    /// baselines within the row. Use the side containing the pointer.
    pub fn caret_in_cell(&self, row: usize, source: usize, y: f32) -> Caret {
        if self
            .layout()
            .cell_at(row, source, Affinity::After)
            .is_some_and(|cell| cell.line.source.start == source && y >= cell.line.y)
        {
            Caret::after(source)
        } else {
            Caret::before(source)
        }
    }

    /// One page up or down: a viewport minus one line of overlap.
    fn move_page(&self, caret: Caret, down: bool) -> Caret {
        let Some(rect) = self.rect_of(caret) else {
            return Caret::before(if down { self.doc_end() } else { 0 });
        };
        let line_height = self.engine.metrics().line_height().max(1.0);
        let page = (self.viewport_height - line_height).max(line_height);
        let desired = self.desired_x.unwrap_or(rect.x);
        let y = if down {
            rect.y + page
        } else {
            (rect.y - page).max(0.0)
        };
        let (y, blank) = self.project_y(y);
        if let Some(offset) = blank {
            return Caret::before(offset);
        }
        let point = Point::new(desired, y + line_height / 2.0);
        let Some(source) = self.layout().offset_at_point_with(point, Affinity::Before) else {
            return caret;
        };
        let Some(line) = self.layout().line_at_y(y) else {
            return Caret::new(source, Affinity::Before);
        };
        if let Some(caret) = self.directional_hit(line, source, point) {
            return caret;
        }
        self.caret_on_line(
            source,
            line,
            if down {
                Affinity::After
            } else {
                Affinity::Before
            },
        )
    }

    /// Skip words then separators forward and separators then words back.
    /// A combining mark or joiner never changes class inside a cluster.
    fn word_boundary(&self, offset: usize, forward: bool) -> usize {
        if self.rendered() {
            return self.rendered_word_step(offset, forward, false).0;
        }
        let buffer = self.index.text_buffer();
        let mut pos = buffer.grapheme_boundary(offset, !forward, true);
        let mut second = false;
        for (next, ch) in buffer.grapheme_heads_from_byte(pos, forward) {
            let next_phase = (char_class(ch) == CharClass::Word) != forward;
            if second && !next_phase {
                break;
            }
            second = next_phase;
            pos = next;
        }
        pos
    }

    /// A normalized caret at `source`, painted on the line `source` belongs to
    /// by source containment (the later line at a shared boundary).
    fn caret_at_source(&self, source: usize) -> Caret {
        let normalized = self.normalize_caret(Caret::before(source));
        match self.layout().line_at_source(normalized.offset) {
            Some(line) => self.caret_on_line(normalized.offset, line, Affinity::After),
            None => normalized,
        }
    }

    /// Start or end of the caret's soft (visual) or hard (source) line.
    ///
    /// The affinity is chosen so the caret paints on the intended line: a
    /// soft-wrapped continuation's start is a shared boundary where
    /// `Affinity::Before` would paint at the previous line's end (and
    /// `After` at the next line's start for an end), so the two edges use the
    /// opposite affinity exactly there. Hidden-marker edges keep
    /// `Before`/`After`.
    fn line_edge(&self, caret: Caret, hard: bool, end: bool) -> Caret {
        if self.blank.is_some() && self.caret.offset == caret.offset {
            return caret;
        }
        let fallback = if end { self.doc_end() } else { 0 };
        let preferred = if end {
            Affinity::After
        } else {
            Affinity::Before
        };
        if hard {
            // A literal page can be a fragment of one physical line.
            // Its other end may have no resident map at all.
            if self
                .index_block_at(caret.offset)
                .is_some_and(|at| self.index.blocks()[at].leaf.is_page())
            {
                let buffer = self.index.text_buffer();
                let number = buffer.char_to_line(buffer.byte_to_char(caret.offset));
                if let Some(range) = buffer.line_range(number) {
                    return Caret::new(
                        buffer.char_to_byte(if end { range.end } else { range.start }),
                        preferred,
                    );
                }
            }
            let layout = self.layout();
            let Some(line_index) = layout.line_at_source(caret.offset) else {
                return Caret::before(fallback);
            };
            let block = layout.line(line_index).expect("line exists").block;
            let Some(map) = layout.block_display_map(block) else {
                return Caret::before(fallback);
            };
            let Some(display_line) = map
                .line_of_source(caret.offset.clamp(map.block().start, map.block().end))
                .and_then(|index| map.lines().get(index))
            else {
                return Caret::before(fallback);
            };
            // `DisplayLine` ranges are block-relative, so the edges are built
            // in source coordinates: mixing a block-relative display offset
            // into the absolute `display_to_source_with` was F-TR-001.
            let block_start = map.block().start;
            return if end {
                Caret::after(block_start + display_line.content_source.end)
            } else {
                Caret::before(block_start + display_line.source.start)
            };
        }
        let Some(painted) = self.painted_line(caret) else {
            return Caret::before(fallback);
        };
        let layout = self.layout();
        let line = layout.line(painted).expect("painted line exists");
        if let Some(cell) = layout.cell_at(painted, caret.offset, caret.affinity) {
            return if end {
                Caret::before(cell.line.content_source.end)
            } else {
                Caret::after(cell.line.content_source.start)
            };
        }
        let Some(map) = layout.block_display_map(line.block) else {
            return Caret::before(fallback);
        };
        let display = if end {
            line.content_display.end
        } else {
            line.content_display.start
        };
        let source = map.display_to_source_with(display, preferred);
        self.caret_on_line(source, painted, preferred)
    }

    /// Move (or extend the selection) with `motion`.
    fn move_caret(&mut self, motion: Motion, extend: bool, outcome: &mut EditOutcome) {
        // A plain move with a live selection collapses it first; no motion is
        // applied on that press.
        if !extend && !self.selection.is_collapsed() {
            let target = match motion {
                Motion::Left | Motion::WordLeft => self
                    .collapse_visually(false)
                    .unwrap_or_else(|| self.selection.start()),
                Motion::Right | Motion::WordRight => self
                    .collapse_visually(true)
                    .unwrap_or_else(|| self.selection.end()),
                Motion::LineStart
                | Motion::HardLineStart
                | Motion::DocumentStart
                | Motion::PageUp
                | Motion::Up => self.selection.start(),
                _ => self.selection.end(),
            };
            self.caret = target;
            self.selection = Selection::caret(target);
            self.desired_x = None;
            outcome.selection_changed = true;
            return;
        }

        // The user can scroll away from the caret, evicting its adjacent
        // pages. A Page key still moves relative to the insertion point.
        if self.engine.is_windowed() && matches!(motion, Motion::PageUp | Motion::PageDown) {
            if let Some(rect) = self.caret_rect() {
                let y = self.project_y(rect.y).0;
                self.engine.prepare_viewport(
                    &self.index,
                    y,
                    self.viewport_height,
                    self.caret.offset,
                    self.selection.anchor.offset,
                );
                self.blank = self.blank_paragraph();
            }
        }
        let previous = self.caret;
        let vertical = matches!(
            motion,
            Motion::Up | Motion::Down | Motion::PageUp | Motion::PageDown
        );
        if vertical {
            if self.desired_x.is_none() {
                self.desired_x = self.rect_of(previous).map(|rect| rect.x);
            }
        } else {
            self.desired_x = None;
        }

        let target = match motion {
            Motion::Left => self
                .visual_step(previous, false, false)
                .unwrap_or_else(|| self.horizontal_step(previous, false)),
            Motion::Right => self
                .visual_step(previous, true, false)
                .unwrap_or_else(|| self.horizontal_step(previous, true)),
            Motion::Up => self.move_line(previous, false),
            Motion::Down => self.move_line(previous, true),
            Motion::WordLeft => self.visual_step(previous, false, true).unwrap_or_else(|| {
                self.caret_at_source(self.word_boundary(previous.offset, false))
            }),
            Motion::WordRight => self
                .visual_step(previous, true, true)
                .unwrap_or_else(|| self.caret_at_source(self.word_boundary(previous.offset, true))),
            Motion::LineStart => self.line_edge(previous, false, false),
            Motion::LineEnd => self.line_edge(previous, false, true),
            Motion::HardLineStart => self.line_edge(previous, true, false),
            Motion::HardLineEnd => self.line_edge(previous, true, true),
            Motion::DocumentStart => Caret::before(0),
            Motion::DocumentEnd => Caret::before(self.doc_end()),
            Motion::PageUp => self.move_page(previous, false),
            Motion::PageDown => self.move_page(previous, true),
        };

        self.caret = target;
        if extend {
            if self.selection.is_collapsed() {
                self.selection.anchor = previous;
            }
            self.selection.head = target;
        } else {
            self.selection = Selection::caret(target);
        }
        if target != previous {
            outcome.selection_changed = true;
        }
        // Viewport follow happens after the layout sync in `apply`.
    }

    // -- selection and word/line ranges ------------------------------------

    /// The word at `offset`: the maximal run of one character class around
    /// it, or a whole widget.
    ///
    /// `offset` is snapped to a char boundary and the result stays inside the
    /// document. The class is that of the char starting at `offset` (the char
    /// before it at the document end): a word run (`is_alphanumeric` or `_`,
    /// the motion class), a whitespace run or a run of anything else - the
    /// Windows convention for double-click, where clicking whitespace or
    /// punctuation selects that run. An inline widget is one atomic word: an
    /// offset at or inside it selects its whole source range, consistently
    /// whether or not the caret currently reveals it as text.
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        self.word_range(offset, true)
    }

    /// Hit-testing a painted character disambiguates a shared edge. A
    /// space immediately following an image belongs to the space.
    pub fn word_at_character(&self, offset: usize) -> Range<usize> {
        self.word_range(offset, false)
    }

    fn word_range(&self, offset: usize, caret: bool) -> Range<usize> {
        let buffer = self.index.text_buffer();
        let offset = buffer.grapheme_boundary(offset, false, true);
        if !self.rendered() || caret {
            if let Some(widget) = self.widget_at(offset, caret) {
                return widget;
            }
        }
        if self.rendered() {
            if let Some(word) = self.rendered_word_range(offset) {
                return word;
            }
        }
        let Some(class) = self
            .char_at(offset)
            .or_else(|| {
                buffer
                    .grapheme_heads_from_byte(offset, false)
                    .next()
                    .map(|(_, ch)| ch)
            })
            .map(char_class)
        else {
            return offset..offset;
        };
        let edge = |forward| {
            buffer
                .grapheme_heads_from_byte(offset, forward)
                .take_while(|&(_, ch)| char_class(ch) == class)
                .last()
                .map_or(offset, |(at, _)| at)
        };
        edge(false)..edge(true)
    }

    /// Use the resident layout for ordinary mouse moves. Only an evicted
    /// block or one revealing syntax needs a fresh, unrevealed projection.
    fn widget_at(&self, offset: usize, caret: bool) -> Option<Range<usize>> {
        if self.index.is_source() {
            return None;
        }
        let block = self.block_containing(offset)?;
        let layout = self.layout();
        let resident = layout.block_display_map(block).filter(|map| {
            self.reveal()
                .caret
                .map_or(true, |c| !map.block().contains(&c) && c != map.block().end)
        });
        let fresh = resident
            .is_none()
            .then(|| self.block_map(block, Reveal::NONE))
            .flatten();
        let widget = |probe: usize| -> Option<Range<usize>> {
            // Layout stores block-relative entries. A standalone map has
            // absolute entries even when the block is far from the start.
            let (entry, base) = if let Some(map) = &resident {
                (
                    &map.entries()[map.entry_at_source(probe)?],
                    map.block().start,
                )
            } else {
                let map = fresh.as_ref()?;
                (&map.entries()[map.entry_at_source(probe)?], 0)
            };
            matches!(entry.kind, DisplayKind::Widget { .. })
                .then(|| base + entry.source.start..base + entry.source.end)
        };
        let hit = widget(offset);
        if hit.as_ref().is_some_and(|r| r.contains(&offset)) {
            return hit;
        }
        if !caret {
            return None;
        }
        offset
            .checked_sub(1)
            .and_then(widget)
            .filter(|r| r.end == offset)
    }

    /// The source line at `offset`, its line break included (the last line
    /// without a break ends at the document end).
    pub fn line_range_at(&self, offset: usize) -> Range<usize> {
        let caret = self.caret_at_source(offset.min(self.doc_end()));
        let start = self.line_edge(caret, true, false).offset;
        let end = self.line_edge(caret, true, true).offset;
        let end = self.next_char_range(end).end;
        start..end
    }

    /// Select the word at `offset` (see [`word_range_at`](Self::word_range_at)).
    pub fn select_word(&mut self, offset: usize) {
        let range = self.word_range_at(offset);
        self.set_selection(Selection::new(
            Caret::before(range.start),
            Caret::before(range.end),
        ));
    }

    /// Select the source line at `offset` (see
    /// [`line_range_at`](Self::line_range_at)), the trailing break included.
    pub fn select_line(&mut self, offset: usize) {
        let range = self.line_range_at(offset);
        self.set_selection(Selection::new(
            Caret::before(range.start),
            Caret::after(range.end),
        ));
    }

    /// The selection sliced per visual line, for the lines in `lines`.
    ///
    /// Lines appear in source order. A table row can include a separate
    /// span per cell fragment. A line where the selection starts is highlighted
    /// from the selection start's caret x to the line end, a fully covered
    /// line from 0 to its width, a line where it ends from 0 to the end's
    /// caret x. Soft-wrap boundaries are owned by exactly one line each (the
    /// later one for a start, the earlier one for an end), hidden runs paint
    /// through, and a covered empty line still paints a one-space sliver.
    /// Widgets are atomic: a widget inside the selection is highlighted whole,
    /// one merely touched at its edge is not. A collapsed selection returns
    /// nothing.
    pub fn selection_lines(&self, lines: Range<usize>) -> Vec<LineSelection> {
        let range = self.selection.range();
        if range.is_empty() {
            return Vec::new();
        }
        self.range_lines(range, lines)
    }

    /// The highlight geometry of an arbitrary ordered source `range` sliced
    /// per visual line, for the lines in `lines`.
    ///
    /// The same geometry [`selection_lines`](Self::selection_lines) defines for
    /// the selection - a range that starts mid-line is highlighted from its
    /// caret x to the line end, a line it fully covers from 0 to its width, and
    /// soft wraps tile without a gap - used by find hit spans as well. An
    /// unordered or empty range is normalized/ignored; ends are clamped to the
    /// document.
    pub fn range_lines(&self, range: Range<usize>, lines: Range<usize>) -> Vec<LineSelection> {
        let range = range.start.min(range.end)..range.start.max(range.end);
        let end = self.doc_end();
        let range = range.start.min(end)..range.end.min(end);
        if range.is_empty() {
            return Vec::new();
        }
        let layout = self.layout();
        let count = layout.line_count();
        let lines = lines.start.min(count)..lines.end.min(count);
        let mut out = Vec::new();
        for index in lines {
            let Some(line) = layout.line(index) else {
                continue;
            };
            let covered = range.start < line.source.end && range.end > line.source.start;
            // A zero-length line strictly inside the selection has no source
            // overlap to test, but it is still selected.
            let empty_inside = line.source.is_empty()
                && range.start < line.source.start
                && range.end > line.source.start;
            if !covered && !empty_inside {
                continue;
            }
            if let Some(cells) = layout.cell_lines(index) {
                let Some(map) = layout.block_display_map(line.block) else {
                    continue;
                };
                for cell in cells {
                    let source = range.start.max(cell.line.source.start)
                        ..range.end.min(cell.line.source.end);
                    if source.is_empty() {
                        continue;
                    }
                    let display = map.source_range_to_display(source.clone(), Affinity::After);
                    if cell.stops.is_bidirectional() {
                        for x in cell.stops.display_spans(display) {
                            out.push(LineSelection {
                                line: index,
                                source: source.clone(),
                                x: cell.line.x - line.x + x.start,
                                width: x.end - x.start,
                            });
                        }
                        continue;
                    }
                    let x0 = cell.stops.x_at(display.start);
                    let x1 = cell.stops.x_at_with(display.end, Affinity::After);
                    if x1 > x0 {
                        out.push(LineSelection {
                            line: index,
                            source,
                            x: cell.line.x - line.x + x0,
                            width: x1 - x0,
                        });
                    }
                }
                continue;
            }
            if layout.is_bidirectional(index) {
                if let Some(stops) = layout.line_stops(index) {
                    let source = range.start.max(line.source.start)..range.end.min(line.source.end);
                    for x in LineStops::source_spans(stops.stops(), source.clone()) {
                        out.push(LineSelection {
                            line: index,
                            source: source.clone(),
                            x: x.start,
                            width: x.end - x.start,
                        });
                    }
                }
                continue;
            }
            let x0 = if range.start <= line.source.start {
                0.0
            } else {
                // Caret geometry is absolute in the block; `LineSelection.x`
                // is line-relative (F-TR-003).
                self.selection_start_x(&layout, &line, range.start) - line.x
            };
            let x1 = if range.end >= line.source.end {
                line.width
            } else {
                self.selection_end_x(&layout, &line, range.start, range.end) - line.x
            };
            // A malformed metrics must not make the clamp panic: the upper
            // bound is the line width, never negative.
            let max_x = line.width.max(0.0);
            let x0 = x0.clamp(0.0, max_x);
            let x1 = x1.clamp(0.0, max_x);
            let (x, width) = if x1 > x0 {
                (x0, x1 - x0)
            } else if max_x == 0.0 {
                // A fully hidden or empty line: a one-space sliver at the left
                // marks the selection without leaving the line.
                (0.0, self.metrics().advance(' ').max(1.0))
            } else {
                // Only a line break is selected: it has no visible extent, and
                // painting past the line (F-AR-006) is worse than nothing.
                continue;
            };
            out.push(LineSelection {
                line: index,
                source: range.start.max(line.source.start)..range.end.min(line.source.end),
                x,
                width,
            });
        }
        out
    }

    /// x of a selection start on `line`.
    ///
    /// At a widget's end the widget is behind the selection, so the caret uses
    /// its after side (the widget's right edge); anywhere else the before side
    /// is the smallest preimage and keeps the widget out of the highlight.
    fn selection_start_x(
        &self,
        layout: &LayoutView<'_, M>,
        line: &kern_layout::LineBox,
        start: usize,
    ) -> f32 {
        let affinity = if self.widget_ending_at(layout, line.block, start).is_some() {
            Affinity::After
        } else {
            Affinity::Before
        };
        layout
            .caret_rect_with(start, affinity)
            .map_or(0.0, |rect| rect.x)
    }

    /// x of a selection end on `line`: `After` at the end of a range, so a
    /// range ending inside a shaped cluster covers the whole cluster (the
    /// caret can never sit inside one), and after a widget the selection
    /// covers whole.
    fn selection_end_x(
        &self,
        layout: &LayoutView<'_, M>,
        line: &kern_layout::LineBox,
        start: usize,
        end: usize,
    ) -> f32 {
        let affinity = match self.widget_containing(layout, line.block, end) {
            // The widget is covered whole: include its right edge.
            Some(widget) if end == widget.end && start <= widget.start => Affinity::After,
            // Merely touched (or entered): widgets are atomic, keep it out.
            Some(_) => Affinity::Before,
            // A range end covers the cluster it ends in; the caret cannot sit
            // inside one, so Before would paint short.
            None => Affinity::After,
        };
        layout
            .caret_rect_with(end, affinity)
            .map_or(line.width, |rect| rect.x)
    }

    /// Source range of the widget entry a boundary at `offset` touches: the
    /// widget `offset - 1` is in, so `offset` is at its end or inside it.
    fn widget_containing(
        &self,
        layout: &LayoutView<'_, M>,
        block: usize,
        offset: usize,
    ) -> Option<Range<usize>> {
        if offset == 0 {
            return None;
        }
        let map = layout.block_display_map(block)?;
        let entry = &map.entries()[map.entry_at_source(offset - 1)?];
        if !matches!(entry.kind, DisplayKind::Widget { .. }) {
            return None;
        }
        let start = map.block().start + entry.source.start;
        let end = map.block().start + entry.source.end;
        (offset <= end).then_some(start..end)
    }

    /// Source range of the widget entry ending exactly at `offset`, if any.
    fn widget_ending_at(
        &self,
        layout: &LayoutView<'_, M>,
        block: usize,
        offset: usize,
    ) -> Option<Range<usize>> {
        if offset == 0 {
            return None;
        }
        let map = layout.block_display_map(block)?;
        let entry = &map.entries()[map.entry_at_source(offset - 1)?];
        if !matches!(entry.kind, DisplayKind::Widget { .. }) {
            return None;
        }
        let start = map.block().start + entry.source.start;
        let end = map.block().start + entry.source.end;
        (end == offset).then_some(start..end)
    }

    // -- composition -------------------------------------------------------

    /// Clamp a composition range into the document and normalize both ends to
    /// legal caret positions.
    ///
    /// A raw source range could split a CRLF pair or sit inside an atomic
    /// widget; an IME anchor never should. Normalization snaps such ends to
    /// the nearest caret position and re-orders the result.
    fn normalize_composition_range(&self, range: Range<usize>) -> Range<usize> {
        let end = self.doc_end();
        let buffer = self.index.text_buffer();
        let start = range.start.min(end);
        let stop = range.end.min(end).max(start);
        let start = buffer.char_to_byte(buffer.byte_to_char(start));
        let stop = buffer.char_to_byte(buffer.byte_to_char(stop));
        let start = self.normalize_caret(Caret::before(start)).offset;
        let stop = self.normalize_caret(Caret::before(stop)).offset;
        start.min(stop)..start.max(stop)
    }

    /// Store (or clear) the composition, reporting whether the painted
    /// composition changed.
    fn set_composition_in(&mut self, composition: Option<Composition>, outcome: &mut EditOutcome) {
        let next = composition.map(|mut composition| {
            composition.range = self.normalize_composition_range(composition.range);
            composition
        });
        if next != self.composition {
            outcome.composition_changed = true;
        }
        self.composition = next;
    }

    /// Replace the composition text, if there is a composition.
    fn update_composition_in(&mut self, text: &str, outcome: &mut EditOutcome) {
        if let Some(composition) = &mut self.composition {
            if composition.text != text {
                composition.text.clear();
                composition.text.push_str(text);
                outcome.composition_changed = true;
            }
        }
    }

    /// Insert the final IME string (or the provisional one) over the
    /// composition range and clear the composition.
    fn commit_composition_in(&mut self, final_text: Option<&str>, outcome: &mut EditOutcome) {
        let Some(composition) = self.composition.take() else {
            return;
        };
        // The anchor can have become illegal since it was set (a motion
        // changes what is revealed): re-normalize against the current layout.
        let range = self.normalize_composition_range(composition.range);
        let text = final_text.unwrap_or(&composition.text);
        if text.is_empty() && !range.is_empty() {
            // An empty result carries no text: treat it as a cancel instead
            // of silently deleting the anchored selection.
            outcome.composition_changed = true;
            return;
        }
        if !range.is_empty() || !text.is_empty() {
            self.replace_visible(range, text, GroupKind::None, outcome);
        }
        // `replace_source` already cleared it, but an identity commit (the
        // document already holds the text) returns early: commit clears the
        // composition either way.
        self.composition = None;
        outcome.composition_changed = true;
    }

    /// Drop the composition without touching the document.
    fn cancel_composition_in(&mut self, outcome: &mut EditOutcome) {
        if self.composition.take().is_some() {
            outcome.composition_changed = true;
        }
    }

    // -- edits -------------------------------------------------------------

    /// Replace source `range` with `replacement`, recording one history edit.
    fn replace_source(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        group: GroupKind,
        outcome: &mut EditOutcome,
    ) -> Option<Range<usize>> {
        self.replace_source_parked(range, replacement, group, None, outcome)
    }

    /// [`replace_source`](Self::replace_source) with an optional caret override
    /// for the recorded post-edit position (`park`): redo restores it, so a
    /// whole-document edit can park where the user should continue instead of
    /// at the document end.
    fn replace_source_parked(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        group: GroupKind,
        park: Option<Selection>,
        outcome: &mut EditOutcome,
    ) -> Option<Range<usize>> {
        let end = self.doc_end();
        let buffer = self.index.text_buffer();
        let start = range.start.min(end);
        let stop = range.end.min(end).max(start);
        let start = buffer.char_to_byte(buffer.byte_to_char(start));
        let stop = buffer.char_to_byte(buffer.byte_to_char(stop));
        let char_range = buffer.byte_to_char(start)..buffer.byte_to_char(stop);
        let removed = buffer.slice(char_range.clone());
        if removed == replacement {
            // Typing over a selection can replace it with identical text: the
            // document stays the same, but the selection is still consumed
            // and the caret lands at the end of what was typed.
            if !char_range.is_empty() {
                // The edit consumed the anchored range even though the text
                // did not change: the composition must not survive it and
                // later overwrite the edit's result.
                if self.composition.take().is_some() {
                    outcome.composition_changed = true;
                }
                let caret = self.normalize_caret(Caret::before(
                    self.index.text_buffer().char_to_byte(char_range.end),
                ));
                self.caret = caret;
                self.selection = Selection::caret(caret);
                outcome.selection_changed = true;
            }
            return None;
        }

        let caret_before = self.caret;
        let selection_before = self.selection;
        self.write_index()
            .apply_edit(char_range.clone(), replacement);
        self.note_edit();
        if self.composition.take().is_some() {
            outcome.composition_changed = true;
        }

        let inserted = replacement.chars().count();
        let raw_caret = match park {
            Some(selection) => selection.head,
            None => Caret::before(
                self.index
                    .text_buffer()
                    .char_to_byte(char_range.start + inserted),
            ),
        };
        // A rendered or literal layout is independent of the head. Use
        // its new map directly, avoiding a second parse per keystroke.
        let fixed = self.reveal().caret.is_none();
        let caret = if fixed {
            self.caret = raw_caret;
            self.selection = park.unwrap_or_else(|| Selection::caret(raw_caret));
            self.rebuild_layout(outcome);
            self.normalize_caret_fixed(raw_caret)
        } else {
            self.normalize_caret_fresh(raw_caret)
        };
        self.caret = caret;
        self.selection = Selection::new(park.map_or(caret, |s| s.anchor), caret);
        self.desired_x = None;

        let record = EditRecord {
            start: char_range.start,
            removed,
            inserted: replacement.to_string(),
            caret_before,
            selection_before,
            caret_after: caret,
            selection_after: self.selection,
        };

        self.history.record(record, group);
        if !fixed {
            self.layout_dirty = true;
            self.rebuild_layout(outcome);
        }

        outcome.document_changed = true;
        outcome.selection_changed = true;
        Some(start..start + replacement.len())
    }

    /// The range an insertion replaces: the selection, or an empty range at
    /// the caret.
    fn insert_range(&self) -> Range<usize> {
        if self.selection.is_collapsed() {
            self.caret.offset..self.caret.offset
        } else {
            self.selection.range()
        }
    }

    /// Insert `text`, replacing the selection.
    fn insert_text(&mut self, text: &str, outcome: &mut EditOutcome) {
        if text.is_empty() {
            return;
        }
        let range = self.insert_range();
        let single_char = text.chars().count() == 1 && !text.contains('\n');
        let group = if single_char && self.selection.is_collapsed() {
            GroupKind::Insert
        } else {
            GroupKind::None
        };
        self.replace_visible(range, text, group, outcome);
    }

    /// Insert pasted `text`, replacing the selection, as its own undo step.
    ///
    /// Unlike typing, a paste never extends or starts a grouped run: one paste
    /// is one undoable edit.
    fn insert_paste(&mut self, text: &str, outcome: &mut EditOutcome) {
        if text.is_empty() {
            return;
        }
        let range = self.insert_range();
        self.replace_visible(range, text, GroupKind::None, outcome);
    }

    /// The atomic unit before `offset`, when it is a hidden marker entry or a
    /// widget.
    ///
    /// The unit comes from a display map built with `Reveal::NONE`: the caret
    /// reveal turns a widget or a marker into editable text, but deleting it
    /// still removes the whole construct (the policy is "markers and widgets
    /// are atomic for deletion, editable for insertion"). Costs one block map
    /// per call, not the document.
    fn unit_before(&self, offset: usize) -> Option<Range<usize>> {
        let probe = offset.checked_sub(1)?;
        let block = self.block_containing(probe)?;
        let range = self.layout().block_source_range(block)?;
        if probe < range.start || probe >= range.end {
            return None;
        }
        let map = self.block_map(block, Reveal::NONE)?;
        let entry = &map.entries()[map.entry_at_source(probe)?];
        match &entry.kind {
            DisplayKind::Hidden(_) | DisplayKind::Widget { .. } => {
                if entry.source.end == offset {
                    Some(entry.source.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The atomic unit after `offset`, when it is a hidden marker entry or a
    /// widget (same unrevealed-map policy as [`unit_before`](Self::unit_before)).
    fn unit_after(&self, offset: usize) -> Option<Range<usize>> {
        if offset >= self.doc_end() {
            return None;
        }
        let block = self.block_containing(offset)?;
        let range = self.layout().block_source_range(block)?;
        if offset < range.start || offset >= range.end {
            return None;
        }
        let map = self.block_map(block, Reveal::NONE)?;
        let entry = &map.entries()[map.entry_at_source(offset)?];
        match &entry.kind {
            DisplayKind::Hidden(_) | DisplayKind::Widget { .. } => {
                if offset <= entry.source.start {
                    Some(entry.source.clone())
                } else if offset < entry.source.end {
                    Some(offset..entry.source.end)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The char (or CRLF pair) before `offset`.
    fn prev_char_range(&self, offset: usize) -> Range<usize> {
        if offset == 0 {
            return 0..0;
        }
        if self.metrics().document_layout() {
            return self
                .index
                .text_buffer()
                .grapheme_boundary(offset, false, false)..offset;
        }
        let mut start = self.prev_char_offset(offset);
        if self.char_at(start) == Some('\n') && start > 0 {
            let before = self.prev_char_offset(start);
            if self.char_at(before) == Some('\r') {
                start = before;
            }
        }
        start..offset
    }

    /// The char (or CRLF pair) after `offset`.
    fn next_char_range(&self, offset: usize) -> Range<usize> {
        let end = self.doc_end();
        if offset >= end {
            return offset..offset;
        }
        if self.metrics().document_layout() {
            return offset
                ..self
                    .index
                    .text_buffer()
                    .grapheme_boundary(offset, true, false);
        }
        let first = self.char_at(offset).map_or(0, char::len_utf8);
        let mut stop = offset + first;
        if self.char_at(offset) == Some('\r') && self.char_at(stop) == Some('\n') {
            stop += 1;
        }
        offset..stop
    }

    /// Enter creates a two-LF paragraph boundary. Delete it in one press
    /// only when a horizontal step crosses precisely those two LFs. In
    /// fenced code and at hard line breaks, each newline is its own step.
    fn deletion_range(&self, forward: bool) -> Range<usize> {
        let offset = self.caret.offset;
        let unit = if self.rendered() {
            self.visible_unit(forward)
        } else if forward {
            self.unit_after(offset)
                .unwrap_or_else(|| self.next_char_range(offset))
        } else {
            self.unit_before(offset)
                .unwrap_or_else(|| self.prev_char_range(offset))
        };
        if self.metrics().document_layout()
            && !self.index.is_source()
            && unit.len() == 1
            && self.char_at(unit.start) == Some('\n')
        {
            let target = self.horizontal_step(self.caret, forward).offset;
            if target.abs_diff(offset) == 2 {
                let range = target.min(offset)..target.max(offset);
                if self
                    .index
                    .text_buffer()
                    .slice_bytes(range.clone())
                    .as_deref()
                    == Some("\n\n")
                {
                    return range;
                }
            }
        }
        unit
    }

    /// Delete the selection or the unit before the caret.
    fn backspace(&mut self, outcome: &mut EditOutcome) {
        if !self.selection.is_collapsed() {
            let range = self.selection.range();
            self.replace_visible(range, "", GroupKind::None, outcome);
            return;
        }
        if self.caret.offset == 0 && !self.rendered() {
            return;
        }
        let range = self.deletion_range(false);
        if self.skip_grid_rule(&range, false, outcome) {
            return;
        }
        self.replace_visible(range, "", GroupKind::Backspace, outcome);
    }

    /// Delete the selection or the unit after the caret.
    fn delete_forward(&mut self, outcome: &mut EditOutcome) {
        if !self.selection.is_collapsed() {
            let range = self.selection.range();
            self.replace_visible(range, "", GroupKind::None, outcome);
            return;
        }
        let range = self.deletion_range(true);
        if self.skip_grid_rule(&range, true, outcome) {
            return;
        }
        if range.is_empty() {
            return;
        }
        // Delete keeps the caret at the start of the removed unit, which is
        // where `replace_source` leaves it.
        self.replace_visible(range, "", GroupKind::Delete, outcome);
    }

    /// Delete the selection as one undoable edit (no-op when collapsed).
    fn delete_selection(&mut self, outcome: &mut EditOutcome) {
        if self.selection.is_collapsed() {
            return;
        }
        let range = self.selection.range();
        self.replace_visible(range, "", GroupKind::None, outcome);
    }

    /// Whether the caret is inside a code block.
    fn code_at(index: &BlockIndex, offset: usize) -> bool {
        Self::block_in(index, offset).is_some_and(|block| {
            matches!(
                index.blocks()[block].semantic_leaf(),
                BlockKind::FencedCode | BlockKind::IndentedCode
            )
        })
    }

    /// Split at the caret: a blank line between paragraphs, a plain break in
    /// code.
    fn enter(&mut self, outcome: &mut EditOutcome) {
        if self.table_key(false, true, outcome) {
            return;
        }
        let mut range = self.selection.range();
        if self.rendered() && range.is_empty() {
            let at = self.after_prefix(range.start);
            range = at..at;
        }
        if self.index.is_source() {
            self.replace_source(range, "\n", GroupKind::None, outcome);
            return;
        }
        if range.is_empty() {
            if let Some((prefix, replacement)) = self.block_containing(range.start).and_then(|i| {
                let layout = self.layout();
                crate::line_edit::continuation(
                    &self.index,
                    &self.index.blocks()[i],
                    range.start,
                    if self.metrics().document_layout() {
                        layout.block_display_map(i)
                    } else {
                        None
                    },
                )
            }) {
                self.replace_source(prefix, &replacement, GroupKind::None, outcome);
                return;
            }
        }
        let text = if Self::code_at(&self.index, self.caret.offset) {
            "\n"
        } else {
            "\n\n"
        };
        self.replace_visible(range, text, GroupKind::None, outcome);
    }

    /// Join the caret's visual line with the next one.
    fn join(&mut self, outcome: &mut EditOutcome) {
        if !self.selection.is_collapsed() {
            let range = self.selection.range();
            self.replace_source(range, "", GroupKind::None, outcome);
            return;
        }
        let Some(line_index) = self.layout().line_at_source(self.caret.offset) else {
            return;
        };
        let line = self.layout().line(line_index).expect("line exists");
        let range = self.next_char_range(line.content_source.end);
        if range.is_empty() {
            return;
        }
        let buffer = self.index.text_buffer();
        let text = buffer.slice(buffer.byte_to_char(range.start)..buffer.byte_to_char(range.end));
        if !text.chars().all(|ch| matches!(ch, '\n' | '\r')) {
            return;
        }
        self.replace_source(range, "", GroupKind::None, outcome);
    }

    /// Delete the word before or after the caret (or the selection).
    fn delete_word(&mut self, forward: bool, outcome: &mut EditOutcome) {
        if !self.selection.is_collapsed() {
            let range = self.selection.range();
            self.replace_visible(range, "", GroupKind::None, outcome);
            return;
        }
        let offset = self.caret.offset;
        let range = if self.rendered() {
            let (_, word) = self.rendered_word_step(offset, forward, true);
            if word.is_empty() {
                // At a line boundary or table rule keep the same joining
                // and navigation behavior as ordinary Delete/Backspace.
                let edge = self.deletion_range(forward);
                if self.skip_grid_rule(&edge, forward, outcome) {
                    return;
                }
                edge
            } else {
                word
            }
        } else if forward {
            offset..self.word_boundary(offset, true)
        } else {
            self.word_boundary(offset, false)..offset
        };
        if range.start < range.end {
            self.replace_visible(range, "", GroupKind::None, outcome);
        }
    }

    /// Replace every match of `query` with `replacement` as one undoable edit.
    ///
    /// Matches are computed on the document as it is now
    /// ([`DEFAULT_MATCH_CAP`](crate::DEFAULT_MATCH_CAP) bounds them), so the
    /// replacement never re-matches its own output. The edit replaces the
    /// whole document in one primitive edit: one undo step restores the exact
    /// original text and selection, redo restores the caret parked at the
    /// first match. A match list that would be truncated is refused (no edit),
    /// and an identity replacement is a no-op that keeps the selection.
    fn replace_all(&mut self, query: &FindQuery, replacement: &str, outcome: &mut EditOutcome) {
        let text = self.text();
        let result =
            crate::find::replace_all(&text, query, replacement, crate::find::DEFAULT_MATCH_CAP);
        if result.replaced == 0 || result.truncated || result.text == text {
            return;
        }
        let first = crate::find::find_matches(&text, query, 1)
            .first()
            .map_or(0, |range| range.start);
        let end = self.doc_end();
        self.replace_source_parked(
            0..end,
            &result.text,
            GroupKind::None,
            Some(Selection::caret(Caret::before(first))),
            outcome,
        );
    }

    /// Change indentation for every selected source line as one undo step.
    fn indent(&mut self, remove: bool, outcome: &mut EditOutcome) {
        if self.table_key(remove, false, outcome) {
            return;
        }
        if let Some((range, text, after)) = crate::line_edit::indentation(
            self.index.text_buffer(),
            self.selection,
            self.metrics().indent_columns(),
            remove,
        ) {
            self.replace_source_parked(range, &text, GroupKind::None, Some(after), outcome);
        }
    }

    // -- undo / redo -------------------------------------------------------

    /// Undo or redo a single run, preserving the original trace and
    /// caret. Most runs have one contiguous replacement in both directions.
    fn restore_step(&mut self, undo: bool, outcome: &mut EditOutcome) {
        let step = if undo {
            self.history.begin_undo()
        } else {
            self.history.begin_redo()
        };
        let Some(step) = step else { return };
        if let Some((range, text)) = step.combined(undo) {
            self.write_index().apply_edit(range, &text);
            self.note_edit();
        } else {
            // A protected marker can turn the first deletion into a
            // replacement. Replay such a run in its recorded order.
            let mut changes = step.changes();
            while let Some(edit) = if undo {
                changes.next_back()
            } else {
                changes.next()
            } {
                let (range, text) = edit.operation(undo);
                self.write_index().apply_edit(range, text);
                self.note_edit();
            }
        }
        if undo {
            self.caret = step.record.caret_before;
            self.selection = step.record.selection_before;
            self.history.finish_undo(step);
        } else {
            self.caret = step.record.caret_after;
            self.selection = step.record.selection_after;
            self.history.finish_redo(step);
        }
        self.layout_dirty = true;
        if self.composition.take().is_some() {
            outcome.composition_changed = true;
        }
        self.desired_x = None;
        outcome.document_changed = true;
        outcome.selection_changed = true;
    }

    // -- invariants --------------------------------------------------------

    /// Every structural invariant, as human-readable violations (empty when
    /// the state is consistent).
    ///
    /// Checked: caret and selection ends are in bounds and on char
    /// boundaries; they are legal caret positions of the display map (never
    /// inside a widget or a surrogate pair); the selection range is ordered;
    /// the layout covers the same blocks as the index with identical source
    /// ranges; the scroll offset is inside the document.
    pub fn invariant_violations(&self) -> Vec<String> {
        let mut out = Vec::new();
        let end = self.doc_end();
        for (name, caret) in [
            ("caret", self.caret),
            ("anchor", self.selection.anchor),
            ("head", self.selection.head),
        ] {
            if caret.offset > end {
                out.push(format!(
                    "{name} offset {} is past the document end {end}",
                    caret.offset
                ));
                continue;
            }
            if !self.is_char_boundary(caret.offset) {
                out.push(format!(
                    "{name} offset {} is not a char boundary",
                    caret.offset
                ));
                continue;
            }
            let Some(block) = self.block_containing(caret.offset) else {
                continue;
            };
            let layout = self.layout();
            let Some(map) = layout.block_display_map(block) else {
                continue;
            };
            let range = map.block();
            if caret.offset < range.start || caret.offset > range.end {
                continue;
            }
            let display = map.source_to_display(caret.offset, caret.affinity);
            if !map.is_caret_position(display) {
                out.push(format!(
                    "{name} offset {} maps to display {display}, not a caret position",
                    caret.offset
                ));
            }
            if let Some(entry) = map
                .entry_at_source(caret.offset)
                .map(|index| &map.entries()[index])
            {
                // Entries are block-relative; the caret is absolute.
                let source = range.start + entry.source.start..range.start + entry.source.end;
                if matches!(entry.kind, DisplayKind::Widget { .. })
                    && source.start < caret.offset
                    && caret.offset < source.end
                {
                    out.push(format!(
                        "{name} offset {} is inside widget {source:?}",
                        caret.offset
                    ));
                }
            }
        }
        let range = self.selection.range();
        if range.start > range.end {
            out.push(format!("selection is not ordered: {range:?}"));
        }
        if self.caret != self.selection.head {
            out.push(format!(
                "caret {:?} is not the selection head {:?}",
                self.caret, self.selection.head
            ));
        }
        if self.engine.block_count() != self.index.blocks().len() {
            out.push(format!(
                "layout has {} blocks, index has {}",
                self.engine.block_count(),
                self.index.blocks().len()
            ));
        }
        for (position, (laid, _indexed)) in
            self.layout().blocks().zip(self.index.blocks()).enumerate()
        {
            let expected = self
                .index
                .block_byte_range(position)
                .expect("parallel block exists");
            if laid.source != expected {
                out.push(format!(
                    "block {position} source {:?} differs from index {expected:?}",
                    laid.source
                ));
            }
        }
        // The inset is derived state: it must always be the centered column
        // of the current width, and the synced layout must carry it. (While
        // the layout is dirty the engine may still hold the previous inset:
        // the contract is about the synced state.)
        let expected_inset = self
            .metrics()
            .document_inset(self.width, self.readable_width);
        if self.inset != expected_inset {
            out.push(format!(
                "inset {} is not centered_inset({}, {:?}) = {expected_inset}",
                self.inset, self.width, self.readable_width
            ));
        }
        if !self.layout_dirty {
            let synced = self.layout().inset();
            if synced != self.inset {
                out.push(format!(
                    "layout inset {synced} differs from state inset {}",
                    self.inset
                ));
            }
        }
        if !(0.0..=self.max_scroll()).contains(&self.scroll) {
            out.push(format!(
                "scroll {} outside [0, {}]",
                self.scroll,
                self.max_scroll()
            ));
        }
        let total = self.engine.total_height();
        if !total.is_finite() || total < 0.0 {
            out.push(format!("total height {total} is not a finite non-negative"));
        }
        out
    }

    /// Panic when any invariant is violated (test and debug helper).
    pub fn assert_invariants(&self) {
        let violations = self.invariant_violations();
        assert!(
            violations.is_empty(),
            "editor state invariants violated: {violations:?}"
        );
    }
}

/// The destination of `link`, whichever way it was written.
///
/// Inline links and autolinks carry it directly; reference links carry the
/// destination their definition resolved to at parse time.
pub fn link_url(link: &LinkInfo) -> &str {
    match &link.target {
        LinkTarget::Inline { destination, .. } | LinkTarget::Reference { destination, .. } => {
            destination
        }
    }
}

/// The character class word selection treats as one run: word chars (the
/// motion class), whitespace, everything else.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Other,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Other
    }
}
