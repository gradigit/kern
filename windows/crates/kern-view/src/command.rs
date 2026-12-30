//! Commands the view model executes and the outcome of one.

use std::ops::Range;

use crate::find::FindQuery;

/// One caret motion.
///
/// Motions never edit the document; they move the caret (and, through
/// [`Command::Select`], extend the selection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Motion {
    /// One caret stop left: a hidden marker run is crossed in one press and a
    /// widget or surrogate pair is never entered.
    Left,
    /// One caret stop right (see [`Motion::Left`]).
    Right,
    /// One visual line up, keeping the desired column where the line allows.
    Up,
    /// One visual line down, keeping the desired column.
    Down,
    /// Start of the previous word (see the word class in [`crate::EditorState`]).
    WordLeft,
    /// Start of the next word.
    WordRight,
    /// Start of the current soft-wrapped visual line.
    LineStart,
    /// End of the current soft-wrapped visual line.
    LineEnd,
    /// Start of the current source line.
    HardLineStart,
    /// End of the current source line.
    HardLineEnd,
    /// Start of the document.
    DocumentStart,
    /// End of the document, as [`Caret::after`](crate::Caret::after): a
    /// trailing hidden marker stays behind the caret, so typing appends.
    DocumentEnd,
    /// One viewport up (a page minus one line of overlap).
    PageUp,
    /// One viewport down.
    PageDown,
}

/// Which flavor a copy takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CopyFlavor {
    /// What the reader sees: the visible display text of the selection.
    ///
    /// This is the product default for Copy: hidden Markdown markers, hidden
    /// line breaks and widgets contribute nothing (a widget contributes its
    /// `U+FFFC` placeholder, as the display map defines it).
    Plain,
    /// The Markdown source of the selection ("Copy as Markdown").
    Markdown,
}

/// Provisional IME composition over a source range.
///
/// The view stores it as policy only: it never touches the document.
/// [`crate::EditorState::composition_paint`] exposes the underlined piece a
/// shell paints, and the IME's final string is inserted once by
/// [`Command::CommitComposition`]; any document edit clears it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composition {
    /// Source byte range the composition replaces when committed: the
    /// selection at the time the composition started, or the caret.
    pub range: Range<usize>,
    /// The provisional text.
    pub text: String,
}

/// One command applied by [`EditorState::apply`](crate::EditorState::apply).
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Move the caret; a non-empty selection collapses first.
    Move(Motion),
    /// Extend the selection with `motion` (Shift+move).
    Select(Motion),
    /// Select the whole document.
    SelectAll,
    /// Wrap the selection in Markdown or remove matching delimiters.
    ToggleFormat(crate::InlineFormat),
    /// Toggle the check byte at this source offset in a hidden task box.
    ToggleTask(usize),
    /// Insert text at the caret, replacing the selection.
    Insert(String),
    /// Insert pasted text at the caret, replacing the selection, as its own
    /// undo step (never grouped with typing).
    InsertPaste(String),
    /// Delete the atomic unit before the caret, or the selection.
    Backspace,
    /// Delete the atomic unit after the caret, or the selection.
    Delete,
    /// Delete the selection as one edit (a no-op when it is collapsed).
    DeleteSelection,
    /// Delete the word before the caret, or the selection.
    DeleteWordBackward,
    /// Delete the word after the caret, or the selection.
    DeleteWordForward,
    /// Continue lists and quotes, otherwise a blank line between paragraphs or a
    /// line break inside code blocks (see [`EditorState::apply`](crate::EditorState::apply)).
    Enter,
    /// Shift+Enter. Insert one rendered line break in the current block.
    LineBreak,
    /// Join the caret's line with the next one.
    Join,
    /// Nest selected rendered list items. Otherwise indent each selected
    /// source line by the configured number of spaces.
    Indent,
    /// Lift selected rendered items or remove their top-level markers.
    /// Otherwise remove one tab or up to one indent per selected line.
    Outdent,
    /// Replace source `range` with `text` as one undoable edit.
    ///
    /// Unlike [`Insert`](Self::Insert) this edits the exact source range: it
    /// does not go through selection normalization, so a range inside an
    /// atomic widget or a CRLF pair is replaced as asked, not widened to the
    /// widget's or line break's edges. `range` is clamped to the document and
    /// snapped to char boundaries; the caret ends after the inserted text.
    ReplaceRange {
        /// Source byte range to replace.
        range: Range<usize>,
        /// What to put there (empty deletes).
        text: String,
    },
    /// A precomputed set of replacements over an unchanged revision.
    /// One undo record, with the new caret parked at the first change.
    ReplaceBatch {
        /// The affected span of the original Markdown.
        range: Range<usize>,
        /// The newly assembled part of the source.
        text: String,
    },
    /// Replace every match of `query` with `replacement` as one undoable edit.
    ///
    /// Matches are computed on the document as it is (never on the output), so
    /// a replacement containing the query does not cascade. The whole document
    /// is one primitive edit: one undo restores the exact original text and
    /// selection, redo restores the parked caret. At most
    /// [`DEFAULT_MATCH_CAP`](crate::DEFAULT_MATCH_CAP) matches are handled; a
    /// match list that would hit the cap is refused (no edit) rather than
    /// partially applied - [`crate::replace_all`] exposes the truncation
    /// signal for a caller that wants to report it.
    ReplaceAll {
        /// What to search for.
        query: FindQuery,
        /// What to put at every match (empty deletes).
        replacement: String,
    },
    /// Undo one grouped step.
    Undo,
    /// Redo one undone step.
    Redo,
    /// Seal the open undo run: the next edit starts a new step.
    SealHistory,
    /// Scroll by a pixel delta (clamped to the document).
    Scroll(f32),
    /// Scroll to an absolute pixel offset (clamped).
    ScrollTo(f32),
    /// Change the viewport height in pixels.
    SetViewportHeight(f32),
    /// Change the full layout width in pixels and rewrap.
    ///
    /// Text wraps at `content_width(width, inset)`: any readable column is
    /// recentered in the new width.
    SetWidth(f32),
    /// Set (or clear) the readable column width in pixels.
    ///
    /// The content is centered: the inset is `(width - readable) / 2`,
    /// clamped to zero when the column does not fit, and re-derived on every
    /// width change. Layout-affecting: it re-wraps and keeps the caret in
    /// view, without touching the document.
    SetReadableWidth(Option<f32>),
    /// Store (or clear) the provisional composition.
    SetComposition(Option<Composition>),
    /// Replace the provisional composition's text, keeping its anchored
    /// range (a no-op without a composition).
    UpdateComposition(String),
    /// Commit the provisional composition: insert the given final IME string
    /// (or the composition's own text when `None`) over its anchored range as
    /// one undoable edit and clear it. A no-op without a composition.
    CommitComposition(Option<String>),
    /// Drop the provisional composition without touching the document.
    CancelComposition,
}

/// What one [`Command`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EditOutcome {
    /// The requested style has no equivalent Markdown for this selection.
    pub format_unavailable: bool,
    /// Further indentation would turn a rendered list item into code.
    pub list_indent_unavailable: bool,
    /// The document text changed (an edit, or undo/redo).
    pub document_changed: bool,
    /// The caret or selection changed.
    pub selection_changed: bool,
    /// The layout did work (the reveal or the document changed). Kept name
    /// from the full-rebuild model: it is `true` exactly when the incremental
    /// sync was not a no-op.
    pub layout_rebuilt: bool,
    /// The scroll offset or the viewport height changed: what is on screen
    /// moved even when no text did.
    pub viewport_changed: bool,
    /// The provisional IME composition was set, updated, committed or
    /// cancelled (or dropped by an edit): the host repaints the composition.
    pub composition_changed: bool,
}

impl EditOutcome {
    /// Whether the shell has to repaint.
    pub fn needs_repaint(&self) -> bool {
        self.format_unavailable
            || self.list_indent_unavailable
            || self.document_changed
            || self.selection_changed
            || self.layout_rebuilt
            || self.viewport_changed
            || self.composition_changed
    }
}
