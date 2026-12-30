//! The headless application state machine: events in, effects and a paint
//! plan out.
//!
//! [`App`] owns the [`EditorState`], the file it was opened from, its dirty
//! flag and the savepoint. It never touches a window or a device context: a
//! host translates its native messages into [`Event`]s, executes the returned
//! [`Effect`]s and draws [`App::paint_plan`]. That keeps every policy decision
//! on this side of the `cfg(windows)` line, where it is tested on any platform.
//!
//! # File lifecycle and the dirty flag
//!
//! The app reads files itself; a save is a request (`Effect::Save`) the host
//! performs. The dirty flag is **derived from the save point** - the document
//! text at the last confirmed save - and recomputed on every document change,
//! so it is never claimed clean optimistically: a failed write ([`Event::SaveFailed`])
//! leaves the document dirty with one error, an edit made while a write is in
//! flight stays dirty after [`Event::Saved`], and undo/redo back to the save
//! point clears it again.
//!
//! Dialogs are effects too: [`Effect::OpenDialog`] / [`Effect::SaveAsDialog`]
//! ask the host for a path, which comes back as [`Event::OpenPath`] /
//! [`Event::SaveAsPath`]. Opening another file while dirty emits
//! [`Effect::ConfirmDiscard`]; closing the window or starting a new document
//! emits [`Effect::ConfirmClose`] / [`Effect::ConfirmNew`] and
//! [`Event::CloseConfirmed`] / [`Event::NewConfirmed`] carries the shared
//! save/discard/cancel answer ([`ConfirmChoice`]). A close or new approved for
//! save happens only once the document is clean, and a Save As chosen while a
//! write is in flight is queued: the document moves to the new path only when
//! the write there succeeds.
//!
//! # Editing input
//!
//! Mouse events arrive in client pixels ([`MouseEvent`]): a click places the
//! caret, a drag extends from the press, Shift+click extends from the
//! selection anchor, a double click selects a word and a triple click a line -
//! hit testing itself is the layout's. Clipboard actions are shell shortcuts:
//! Copy writes the selection via [`Effect::SetClipboard`]. Cut waits for
//! [`Event::CutCopied`] before removing text. Paste asks the host to read it
//! ([`Effect::RequestClipboard`]) and the returned [`Event::Clipboard`] text is
//! normalized to LF and inserted. Focus ([`Event::Focus`]) hides the caret and
//! seals the undo run, and the scrollbar is kept in sync by
//! [`Effect::SetScrollInfo`] whenever the document height, the viewport or the
//! scroll offset changes.
//!
//! # Settings sheet
//!
//! Ctrl+, opens a modal, painted settings sheet over the editor
//! ([`Event::SettingsOpen`]): Up/Down (and Tab) select a row, Left/Right (or
//! `-`/`+`) change the value, Enter advances it and Escape closes. Every
//! change is applied immediately through the same path as
//! [`Event::SettingsChanged`] - palette, metrics and config - and
//! [`Effect::SaveConfig`] is emitted only when the apply succeeded. The
//! document shortcuts (save, save as, open) keep working while it is open;
//! every other editor input is captured.
//!
//! # Pickers: quick open, the outline and the command palette
//!
//! Desktop Ctrl+P asks Windows to choose a file in the current document's
//! folder. The palette's Open recent file command opens the same list
//! as [`Event::QuickOpenRequested`] on hosts without desktop dialogs.
//! Typing filters, Up/Down (and
//! PageUp/PageDown) move, Enter opens the selected path ([`Effect::OpenPath`],
//! answered by [`Event::OpenPath`] so the dirty guard still applies) and
//! Escape closes. The list is the generic
//! [`ListOverlay`](crate::overlay::ListOverlay) over the file names, with the
//! directory as the detail. Recents live in [`Config::recent_files`]
//! ([`MAX_RECENT_FILES`](crate::config::MAX_RECENT_FILES), most recent first,
//! deduped, capped) and are updated on every successful open and save, then
//! persisted with [`Effect::SaveConfig`]. They are a plaintext record of the
//! paths opened; [`Event::ClearRecentFiles`] forgets them.
//!
//! Ctrl+Shift+O opens the outline ([`Event::OutlineRequested`]) over the
//! document's headings ([`crate::outline`]): the same list overlay, the same
//! query and movement keys, and Enter jumps the caret to the selected
//! heading's source offset - [`EditorState::set_caret`] scrolls it into view -
//! instead of opening a file.
//!
//! Ctrl+Shift+P opens the command palette ([`Event::CommandPaletteRequested`]):
//! the commands available in the current context ([`crate::commands`]) in the
//! same list, filtered by label and shortcut detail, and Enter runs the
//! selected one through the same entry points as its shortcut (see
//! [`App::run_command`]). The three are **pages of one overlay slot**, not
//! three overlays: opening one replaces the others (and their query), so
//! there is never a hidden list underneath the visible one.
//!
//! Ctrl+Shift+O used to be an accidental alias of Ctrl+O (both opened the file
//! dialog); it now opens the outline. Ctrl+O still opens the dialog. The
//! [`quick_open`](App::quick_open) accessor reports only the files page -
//! [`picker_open`](App::picker_open) is the "any list open" question.
//!
//! Modal stacking, top to bottom: the settings sheet, the list overlay
//! (quick open, the outline or the command palette), the find strip, the
//! editor. Each layer owns
//! the keyboard over the ones below it: the sheet swallows Ctrl+P,
//! Ctrl+Shift+O and Ctrl+Shift+P, the overlay takes focus from the find bar
//! (which stays open, unfocused), and Ctrl+, opens the sheet above the overlay.
//! The mouse follows the same stack: while the sheet is open it swallows every
//! mouse event, and while a picker is open the picker owns clicks and the
//! wheel - a click selects a row, a click on the selected row (or a double
//! click) accepts it, a click outside the panel cancels, and the wheel moves
//! the selection by whole rows, clamped at both ends. Only when no overlay is
//! open do clicks reach the editor.
//!
//! # Status line and links
//!
//! The bottom row is a status line ([`StatusInfo`]): the file path (or
//! `Untitled`) with a `*` dirty marker, the 1-based caret line and column, the
//! selection's character count, the encoding and line ending the next save
//! writes, and a transient message. It is derived from the live state on
//! every frame, and the editor viewport is the client height minus it (and
//! the find strip when that is open).
//!
//! Ctrl+click follows headings in the live document. The desktop also
//! routes local Markdown and text links to tabs ([`Effect::FollowDocument`]).
//! Only web and mail destinations on the [`ALLOWED_LINK_SCHEMES`] allowlist
//! may reach the operating system through [`Effect::OpenUrl`].

use kern_view::SearchDocument;
use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use kern_core::{BlockKind, BlockMarkerRole, DisplayKind, TextBuffer, WidgetKind};
use kern_layout::ShapeStyle;
use kern_view::{
    keymap, link_url, Affinity, BlockIndex, Caret, Command, Composition, CopyFlavor, EditOutcome,
    EditorState, FindQuery, FindState, Key, KeyEvent, LineStops, LinkInfo, Modifiers, Point,
    Selection, TextMetrics, DEFAULT_MATCH_CAP,
};

use crate::commands::{self, Action, CommandContext};
use crate::config::{
    recent_key, Config, ConfigWarning, LoadedConfig, CONFIG_VERSION, MAX_RECENT_FILES,
};
mod callouts;
mod clipboard;
mod code;
mod controls;
pub use code::CodeTarget;
mod export;
pub use export::{ExportStyle, MarkdownExport};
mod files;
mod links;
mod mouse;
mod navigation;
pub use navigation::DocumentLink;
mod picker_input;
mod save_point;
mod search;
pub(crate) mod spelling;
pub use spelling::Correction;
mod table_scroll;
use crate::encoding::{
    decode_file_owned, decode_text, encode, encode_buffer, normalize_input, DecodedFile, Encoding,
    FileMeta,
};
use crate::image::{placeholder_text, ImageStore};
use crate::latency::{LatencyLog, Phase};
use crate::metrics::ConfigMetrics;
use crate::outline::outline_rows;
use crate::overlay::{ListItem, ListOverlay};
use crate::paint::{
    BlockPaint, DiagramEdgePaint, DiagramLabelPaint, DiagramNodePaint, DiagramPaint, DiagramShape,
    FindStrip, HitSpan, ImagePaint, LinePaint, OverlayPaint, OverlayRowPaint, PaintPlan,
    SelectionSpan, SheetPaint, SheetRowPaint, StatusPaint, Style, TextRun, OVERLAY_TEXT_MARGIN,
};
use crate::settings_sheet::{self, SettingsSheet};
use crate::status::{caret_line_column, range_chars, StatusInfo};
use crate::theme::Palette;
#[cfg(test)]
use crate::theme::ThemeChoice;
use crate::PlatformMetrics;
pub use links::{LinkChange, LinkDraft};

/// The selection a Cut is allowed to remove once the host has successfully
/// transferred its text. Clipboard calls can pump messages, including edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CutTarget {
    generation: u64,
    revision: u64,
    selection: Selection,
}

/// Native accessibility operations. Ranges refer to source UTF-8 bytes
/// after the provider has converted its UTF-16 endpoints.
#[derive(Debug, Clone, PartialEq)]
pub enum AccessibleAction {
    /// Select an exact range, or place the caret for an empty range.
    Select(Range<usize>),
    /// Scroll to the start or end of a range without changing selection.
    Scroll {
        /// Source byte range to bring into view.
        range: Range<usize>,
        /// Align the start at the top, or the end at the bottom.
        top: bool,
    },
    /// Toggle a rendered task at its source byte offset.
    ToggleTask(usize),
    /// Replace the underlying Markdown in a single undo step.
    SetValue(String),
}

/// One input to the app, translated from a host message.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A key press (the host's `WM_KEYDOWN`/`WM_SYSKEYDOWN`).
    Key(KeyEvent),
    /// Trusted text commit (IME, automation, tests): inserted with line
    /// endings normalized to LF, not a key. Pasted clipboard text is
    /// [`Event::Clipboard`], which normalizes the same way.
    Text(String),
    /// A request addressed to the document's UI Automation provider.
    Accessible(AccessibleAction),
    /// Apply an explicitly chosen Windows spelling suggestion.
    CorrectSpelling(Correction),
    /// Copy only the body of a code block selected in the context menu.
    CopyCode(CodeTarget),
    /// An IME composition transition (the host's `WM_IME_*`).
    Composition(CompositionEvent),
    /// The window moved to a monitor with a different DPI (the host's
    /// `WM_DPICHANGED`). The host has already re-created its font and handed
    /// the new metrics to [`App::set_metrics`]; this records the scale and
    /// repaints.
    DpiChanged(u32),
    /// The client area changed size.
    Resize {
        /// Client width in pixels.
        width: f32,
        /// Client height in pixels.
        height: f32,
    },
    /// A wheel scroll in pixels; positive scrolls down.
    Wheel(f32),
    /// Horizontal wheel movement over a table, in client pixels.
    PanTable {
        /// Pointer x within the document window.
        x: f32,
        /// Pointer y within the document window.
        y: f32,
        /// Signed movement, positive toward the right.
        delta: f32,
    },
    /// A mouse event in client coordinates.
    Mouse(MouseEvent),
    /// A click on the source offset `offset` with `modifiers`.
    ///
    /// The Ctrl+click link gesture, already resolved to a document offset by
    /// the host or by [`App`]'s own mouse handling. With the link modifier it
    /// opens the link (or refuses its scheme) under `offset`; without it
    /// nothing happens - caret placement is [`Event::Mouse`]'s job.
    LinkClick {
        /// Source byte offset of the click.
        offset: usize,
        /// Modifier state at the time of the click.
        modifiers: Modifiers,
    },
    /// Apply the user's response to the link or image dialog.
    LinkEdited(Box<LinkDraft>, LinkChange),
    /// Clipboard text for a paste; `None` when the clipboard holds no text.
    Clipboard(Option<String>),
    /// Markdown from Kern and the clipboard sequence number at read time.
    ClipboardMarkdown(String, u32),
    /// The window gained (`true`) or lost keyboard focus.
    Focus(bool),
    /// The vertical scrollbar moved.
    ScrollBar(ScrollBarEvent),
    /// Copy the selection (Ctrl+C, `WM_COPY`).
    Copy,
    /// Cut the selection (Ctrl+X, `WM_CUT`).
    Cut,
    /// A [`Effect::CutToClipboard`] succeeded. Send nothing on failure.
    CutCopied(CutTarget),
    /// A formatted cut transferred all formats at this clipboard sequence.
    FragmentCopied(CutTarget, u32),
    /// Paste from the clipboard (Ctrl+V, `WM_PASTE`): asks the host with
    /// [`Effect::RequestClipboard`], which answers with [`Event::Clipboard`].
    Paste,
    /// Open the find bar (Ctrl+F) and focus its query field.
    FindOpen,
    /// Close the find bar and restore the selection from before it opened
    /// (Escape).
    FindClose,
    /// The native text control for this field received focus.
    FindFocus(FindField),
    /// Replace the find query with this text (the host's edit control changed).
    FindQueryChanged(String),
    /// Show or hide the replacement row and focus it (Ctrl+H).
    FindToggleReplace,
    /// Replace the replacement field with this text (the host's edit control
    /// changed).
    FindReplaceChanged(String),
    /// Replace the active match with the replacement text (Alt+R / Enter in
    /// the replacement field).
    FindReplaceOne,
    /// Replace every match with the replacement text, as one undo step
    /// (Alt+A). Refused with a strip message when the match list is capped.
    FindReplaceAll,
    /// Use an F3 keyboard, Edit menu or command palette action.
    FindCommand(crate::desktop::FindCommand),
    /// Select the next match, wrapping (Enter).
    FindNext,
    /// Select the previous match, wrapping (Shift+Enter).
    FindPrev,
    /// Save the document: write it, or ask for a path first (Ctrl+S).
    Save,
    /// Periodic disk check. The worker performs file reads, encoding
    /// and preparation of autosave writes away from the input thread.
    FileTick,
    /// The image worker has finished one or more visible requests.
    ImagesReady,
    /// Collect a completed search of the latest document snapshot.
    FindReady,
    /// The host wrote the pending save successfully.
    Saved,
    /// The host could not write the pending save.
    SaveFailed(String),
    /// The user declined to overwrite an externally changed file.
    SaveCancelled,
    /// Ask the host for a file to open (Ctrl+O).
    OpenRequested,
    /// The open dialog returned: a path, or `None` when cancelled.
    OpenPath(Option<PathBuf>),
    /// Apply an internal document link to the selected or newly created tab.
    FollowDocument(Box<DocumentLink>),
    /// Open a file directly, asking first when the document is dirty.
    Open(PathBuf),
    /// Open a file, discarding unsaved edits (the confirmed answer).
    OpenDiscarding(PathBuf),
    /// Ask the host for a path to save to (Ctrl+Shift+S, or Save with no path).
    SaveAsRequested,
    /// Ask the host to export a separate Markdown copy.
    ExportRequested,
    /// The save-as dialog returned: a path, or `None` when cancelled.
    SaveAsPath(Option<PathBuf>),
    /// Start a new untitled document (Ctrl+N), asking first when the current
    /// one is dirty.
    New,
    /// The answer to [`Effect::ConfirmNew`].
    NewConfirmed(ConfirmChoice),
    /// The user asked to close the window (the host's `WM_CLOSE`).
    Close,
    /// The answer to [`Effect::ConfirmClose`].
    CloseConfirmed(ConfirmChoice),
    /// Quit now, discarding unsaved edits (the answer once the user has
    /// confirmed).
    Quit,
    /// The user changed settings: apply them (font size through the metrics
    /// seam, palette) and persist them.
    SettingsChanged(Config),
    /// Open the settings sheet (Ctrl+,).
    SettingsOpen,
    /// Close the settings sheet (Escape, or Ctrl+, again).
    SettingsClose,
    /// Move the settings sheet's selection by this many rows (Up/Down/Tab).
    SettingsMove(i32),
    /// Change the selected setting by this many steps (Left/Right, `-`/`+`).
    SettingsAdjust(i32),
    /// Activate the selected setting (Enter): advance its value one step.
    SettingsActivate,
    /// Choose a file in the current document's folder (Ctrl+P).
    QuickOpenRequested,
    /// Open the outline (Ctrl+Shift+O): the document's headings in the same
    /// filterable list.
    OutlineRequested,
    /// Navigate to the source offset of a visible sidebar heading.
    GoToHeading(usize),
    /// Open the command palette (Ctrl+Shift+P): the available commands in the
    /// same filterable list.
    CommandPaletteRequested,
    /// Forget every recent file (a privacy action a host menu can offer).
    ClearRecentFiles,
    /// Replace the list overlay's query with this text (filtering follows).
    OverlayQueryChanged(String),
    /// Move the list overlay's selection by this many rows (wrapping).
    OverlayMove(i32),
    /// Select a filtered row, optionally running the same action as Enter.
    /// A row beyond the current list never activates a different result.
    OverlaySelect {
        /// Zero-based position in the current filtered list.
        position: usize,
        /// Also run the selected row, as for Enter.
        activate: bool,
    },
    /// Accept the selected row: open the file (quick open), jump to the
    /// heading (outline) or run the command (command palette).
    OverlayAccept,
    /// Close the list overlay without accepting anything (Escape).
    OverlayCancel,
}

impl Event {
    /// Static name of this event, for the latency log (and diagnostics).
    ///
    /// One fixed word per variant, so the log's `event` column can only ever
    /// hold this vocabulary - never document text, a path or a query.
    fn name(&self) -> &'static str {
        match self {
            Event::Key(_) => "key",
            Event::Text(_) => "text",
            Event::Accessible(_) => "accessible",
            Event::CorrectSpelling(_) => "spelling",
            Event::CopyCode(_) => "copy_code",
            Event::Composition(_) => "composition",
            Event::DpiChanged(_) => "dpi_changed",
            Event::Resize { .. } => "resize",
            Event::Wheel(_) => "wheel",
            Event::PanTable { .. } => "pan_table",
            Event::Mouse(_) => "mouse",
            Event::LinkClick { .. } => "link_click",
            Event::Clipboard(_) | Event::ClipboardMarkdown(..) => "clipboard",
            Event::Focus(_) => "focus",
            Event::ScrollBar(_) => "scrollbar",
            Event::Copy => "copy",
            Event::Cut => "cut",
            Event::CutCopied(_) | Event::FragmentCopied(..) => "cut-copied",
            Event::Paste => "paste",
            Event::FindOpen => "find_open",
            Event::FindClose => "find_close",
            Event::FindFocus(_) => "find_focus",
            Event::FindQueryChanged(_) => "find_query_changed",
            Event::FindToggleReplace => "find_toggle_replace",
            Event::FindReplaceChanged(_) => "find_replace_changed",
            Event::FindReplaceOne => "find_replace_one",
            Event::FindReplaceAll => "find_replace_all",
            Event::FindCommand(_) => "find_command",
            Event::FindNext => "find_next",
            Event::FindPrev => "find_prev",
            Event::Save => "save",
            Event::LinkEdited(_, _) => "link_edited",
            Event::FileTick => "file_tick",
            Event::ImagesReady => "images_ready",
            Event::FindReady => "find_ready",
            Event::Saved => "saved",
            Event::SaveFailed(_) => "save_failed",
            Event::SaveCancelled => "save_cancelled",
            Event::OpenRequested => "open_requested",
            Event::OpenPath(_) => "open_path",
            Event::FollowDocument(_) => "follow_document",
            Event::Open(_) => "open",
            Event::OpenDiscarding(_) => "open_discarding",
            Event::SaveAsRequested => "save_as_requested",
            Event::ExportRequested => "export_requested",
            Event::SaveAsPath(_) => "save_as_path",
            Event::New => "new",
            Event::NewConfirmed(_) => "new_confirmed",
            Event::Close => "close",
            Event::CloseConfirmed(_) => "close_confirmed",
            Event::Quit => "quit",
            Event::SettingsChanged(_) => "settings_changed",
            Event::SettingsOpen => "settings_open",
            Event::SettingsClose => "settings_close",
            Event::SettingsMove(_) => "settings_move",
            Event::SettingsAdjust(_) => "settings_adjust",
            Event::SettingsActivate => "settings_activate",
            Event::QuickOpenRequested => "quick_open_requested",
            Event::OutlineRequested => "outline_requested",
            Event::GoToHeading(_) => "go_to_heading",
            Event::CommandPaletteRequested => "command_palette_requested",
            Event::ClearRecentFiles => "clear_recent_files",
            Event::OverlayQueryChanged(_) => "overlay_query_changed",
            Event::OverlayMove(_) => "overlay_move",
            Event::OverlaySelect { .. } => "overlay_select",
            Event::OverlayAccept => "overlay_accept",
            Event::OverlayCancel => "overlay_cancel",
        }
    }

    /// Whether this is one of the list overlay's dedicated events (not editor
    /// input and not file lifecycle).
    ///
    /// Kept next to the enum so a new overlay event is visible here: the
    /// exhaustiveness of the app's match keeps the handler total, and
    /// [`modal_target`] is the one routing table that reads this.
    fn is_overlay_event(&self) -> bool {
        matches!(
            self,
            Event::QuickOpenRequested
                | Event::OutlineRequested
                | Event::CommandPaletteRequested
                | Event::OverlayQueryChanged(_)
                | Event::OverlayMove(_)
                | Event::OverlaySelect { .. }
                | Event::OverlayAccept
                | Event::OverlayCancel
        )
    }
}

/// One IME composition transition, translated from the host's `WM_IME_*`.
///
/// The provisional string lives in the view's composition state and is never
/// part of the document; only [`Commit`](Self::Commit) inserts text, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompositionEvent {
    /// Composition started (`WM_IME_STARTCOMPOSITION`): anchor at the current
    /// selection (or caret).
    Start,
    /// The provisional string changed (`GCS_COMPSTR`).
    Update(String),
    /// The IME committed `text` (`GCS_RESULTSTR`): insert it once over the
    /// anchored range and clear the composition.
    Commit(String),
    /// The IME cancelled (`WM_IME_ENDCOMPOSITION` without a result): drop the
    /// provisional string, the document is untouched.
    Cancel,
}

/// One mouse event in client coordinates (window pixels, origin top-left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouseEvent {
    /// What happened.
    pub kind: MouseKind,
    /// X in client pixels.
    pub x: f32,
    /// Y in client pixels.
    pub y: f32,
    /// Modifier state at the time of the event.
    pub modifiers: Modifiers,
}

/// What a [`MouseEvent`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseKind {
    /// The primary button went down (first click).
    Down,
    /// Open the context menu at a client point without activating a link or task.
    Context,
    /// The primary button went up.
    Up,
    /// The pointer moved with the primary button held.
    Drag,
    /// The second click of a double click.
    DoubleClick,
    /// The third click of a triple click.
    TripleClick,
}

/// One vertical scrollbar request, the `WM_VSCROLL` codes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollBarEvent {
    /// One line up.
    LineUp,
    /// One line down.
    LineDown,
    /// One page up.
    PageUp,
    /// One page down.
    PageDown,
    /// The thumb was dragged to this pixel offset.
    Thumb(f32),
    /// The top of the document.
    Top,
    /// The bottom of the document.
    Bottom,
}

/// The scrollbar metrics of the current frame, in pixels.
///
/// The host turns them into a native scrollbar: `position` is the thumb
/// position (the scroll offset), `max` the total scrollable extent (the
/// document height) and `page` the visible extent (the viewport height). The
/// Win32 host converts with `nPage = round(page)`,
/// `nMax = round(max - page) + nPage - 1` and `nPos = round(position)`, so the
/// thumb's largest position is exactly the app's maximum scroll offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollMetrics {
    /// Thumb position: the scroll offset.
    pub position: f32,
    /// Total extent: the document height.
    pub max: f32,
    /// Visible extent: the viewport height.
    pub page: f32,
}

/// What the user chose when asked about unsaved work.
///
/// One answer vocabulary for every prompt that would discard a document - the
/// window close ([`Effect::ConfirmClose`]) and the new document
/// ([`Effect::ConfirmNew`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmChoice {
    /// Save first, then continue.
    Save,
    /// Continue and lose the changes.
    Discard,
    /// Keep editing.
    Cancel,
}

/// Unsaved work a confirmation would discard.
#[derive(Debug, Clone, PartialEq)]
pub enum Discard {
    /// Open this file instead.
    Open(PathBuf),
}

/// What a save requested from an unsaved-work prompt does once it confirms.
///
/// The pending action behind the shared prompt: a close and a new document
/// both ask the same save/discard/cancel question, and both wait for a clean
/// document before acting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterSave {
    /// Close the window.
    Close,
    /// Replace the document with a new untitled one.
    New,
}

/// When a settings change is written to the config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveTiming {
    /// `SaveConfig` is part of this event's effects.
    Immediate,
    /// The save is coalesced and emitted when the settings sheet closes.
    OnSheetClose,
}

/// How often the read-only settings warning is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadOnlyWarning {
    /// On every change (a settings change from outside the sheet).
    Always,
    /// Once per sheet session: the sheet's adjustments are key presses and
    /// the host shows warnings as modal boxes.
    OncePerSheet,
}

/// Which field of the find bar owns typing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FindField {
    /// The search query.
    Query,
    /// The replacement text.
    Replace,
}

/// The find bar's headless state: query, replacement, matches, active match,
/// field focus and the optional selection to restore when it closes.
///
/// Native controls send whole-field changes. The keyboard path also works
/// headlessly and provides a fallback if a control cannot be created.
#[derive(Debug, Clone, PartialEq)]
pub struct FindBar {
    state: FindState,
    pending: Option<search::Pending>,
    /// The standalone headless API restores the opening selection on
    /// Escape. The desktop keeps the current match selected for editing.
    restore_on_close: Option<(u64, Selection)>,
    /// A selected hidden marker temporarily reveals its enclosing syntax.
    reveal_match: bool,
    /// Whether the find bar owns the keyboard (the editor does not).
    focused: bool,
    /// Which field typing goes to while the bar is focused.
    field: FindField,
    /// The native EDIT selects a seeded query. Mirror that selection
    /// for typing or Backspace when running without the controls.
    query_selected: bool,
    /// The replacement text.
    replace: String,
    /// Whether the replacement row is shown (Ctrl+H toggles it).
    replace_visible: bool,
    /// A one-line message shown by the strip (e.g. a refused replace-all).
    status: Option<String>,
    /// The source range the last replace-one inserted, so a following
    /// replace never wraps into its own output.
    last_replacement: Option<Range<usize>>,
    /// Document text snapshot cached across keystrokes; refilled only when
    /// stale. A rope snapshot is O(1) to clone, so find never flattens the
    /// document into a new string just to search it.
    haystack: Arc<SearchDocument>,
    /// The cached text no longer matches the document.
    haystack_stale: bool,
    /// The next next/prev starts from the caret instead of the active index
    /// (set by a query change).
    anchor_pending: bool,
}

impl FindBar {
    /// Whether this query is awaiting a complete result.
    pub fn searching(&self) -> bool {
        self.pending.is_some()
    }

    /// The matching and navigation state.
    pub fn state(&self) -> &FindState {
        &self.state
    }

    /// The query text.
    pub fn query(&self) -> &str {
        &self.state.query().text
    }

    /// The replacement text.
    pub fn replace(&self) -> &str {
        &self.replace
    }

    /// Whether the replacement row is shown.
    pub fn replace_visible(&self) -> bool {
        self.replace_visible
    }

    /// The field typing goes to while the bar is focused.
    pub fn field(&self) -> FindField {
        self.field
    }

    /// The strip's status message, if one is set.
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    /// Number of matches of the current query (capped).
    pub fn match_count(&self) -> usize {
        self.state.match_count()
    }

    /// Whether the match list hit the cap (so the count is a lower bound).
    pub fn truncated(&self) -> bool {
        self.state.truncated()
    }

    /// Zero-based index of the active match, if any.
    pub fn active_index(&self) -> Option<usize> {
        self.state.active_index()
    }

    /// Whether the find bar owns the keyboard.
    pub fn is_focused(&self) -> bool {
        self.focused
    }
}

/// One thing the host must do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Ask a multi-document host to operate on the window containing this editor.
    Window(crate::desktop::WindowCommand),
    /// Edit the label and target of a link or local image.
    EditLink(Box<LinkDraft>),
    /// Open the native desktop preferences window.
    Preferences,
    /// Open the system font chooser for document text.
    ChooseFont,
    /// Repaint the client area.
    Repaint,
    /// Show (`true`) or hide (`false`) the find strip; the host repaints.
    SetFindStrip(bool),
    /// Write the document to the path; the host confirms with
    /// [`Event::Saved`] or [`Event::SaveFailed`].
    Save {
        /// Where to write.
        path: PathBuf,
        /// The document in the file's own encoding and line endings.
        contents: Vec<u8>,
    },
    /// Show the open dialog; the host returns [`Event::OpenPath`].
    OpenDialog,
    /// Show the single-file chooser in this folder. Untitled documents
    /// leave its initial location up to the host.
    QuickOpenDialog(Option<PathBuf>),
    /// Show the save-as dialog; the host returns [`Event::SaveAsPath`].
    SaveAsDialog,
    /// Pick a new destination for an immutable, converted snapshot.
    ExportDialog,
    /// Set the window title.
    SetTitle(String),
    /// Show a message to the user.
    ShowError(String),
    /// Warn the user before a save that cannot preserve the original bytes.
    ShowWarning(String),
    /// Put `text` on the clipboard as plain Unicode text (the host owns the
    /// OS clipboard).
    SetClipboard(String),
    /// Report successful publication with [App::code_copied].
    SetCodeClipboard {
        /// The code without its Markdown containers.
        text: String,
        /// Which button receives feedback.
        target: CodeTarget,
    },
    /// Publish the Markdown and a Unicode fallback as one operation.
    SetMarkdownClipboard(String),
    /// Publish a formatted selection and a Unicode fallback.
    SetRichClipboard {
        /// Text for plain editors.
        text: String,
        /// Markdown for the same selection, including attachment sources.
        markdown: String,
        /// UTF-8 HTML Format payload with byte offsets.
        html: Vec<u8>,
        /// When cutting, remove this selection only after transfer.
        cut: Option<CutTarget>,
    },
    /// Write the selection, returning [`Event::CutCopied`] only on success.
    CutToClipboard {
        /// Plain text for the system clipboard.
        text: String,
        /// Identifies the exact selection that was copied.
        target: CutTarget,
    },
    /// Open `url` with the operating system's default handler (the host owns
    /// the shell call). Only emitted after the scheme allowlist accepted it.
    OpenUrl(String),
    /// Select the target's tab or create one, then send it [`Event::FollowDocument`].
    FollowDocument(Box<DocumentLink>),
    /// Read the clipboard; the host answers with [`Event::Clipboard`].
    RequestClipboard,
    /// Read only the plain Unicode format, bypassing rich conversion.
    RequestPlainClipboard,
    /// Update the window's vertical scrollbar.
    SetScrollInfo(ScrollMetrics),
    /// The app palette changed: the host rebuilds whatever it retained from
    /// the old one (the GDI brushes). Emitted for every applied palette
    /// change, saved or not.
    SetPalette(Palette),
    /// Ask the user before discarding unsaved work; on yes the host sends
    /// [`Event::OpenDiscarding`].
    ConfirmDiscard(Discard),
    /// Ask save/discard/cancel before closing; the host sends
    /// [`Event::CloseConfirmed`] with the answer.
    ConfirmClose,
    /// Ask save/discard/cancel before starting a new document; the host sends
    /// [`Event::NewConfirmed`] with the answer.
    ConfirmNew,
    /// Close the window now.
    Close,
    /// Write the settings to the config file (the host owns the path and the
    /// disk; a failed save is the host's to report).
    SaveConfig(Config),
    /// Open the file at this path (a quick-open accept). The host answers
    /// with [`Event::OpenPath`], the same round trip as the open dialog, so
    /// the dirty guard and the title keep working.
    OpenPath(PathBuf),
}

enum BlockAction {
    ToggleTask(usize),
    CopyCode(CodeTarget),
}

/// The editor application: document, caret, scroll, file and window size.
///
/// `M` is the text metrics: [`PlatformMetrics`] (GDI on Windows, mock on the
/// host) by default; tests instantiate it with
/// [`MockMetrics`](kern_view::MockMetrics).
pub struct App<M: TextMetrics = PlatformMetrics> {
    desktop: bool,
    control_font: controls::ControlFont<M>,
    search: search::Queue,
    code: code::Controls,
    syntax: Cell<crate::syntax::Highlight>,
    callouts: std::cell::RefCell<callouts::Cache>,
    anchors: crate::outline::Anchors,
    /// Where the last private clipboard cut left this document.
    cut_location: Option<(CutTarget, u32)>,
    state: EditorState<M>,
    path: Option<PathBuf>,
    dirty: bool,
    error: Option<String>,
    /// The title last reported to the host, so effects carry only changes.
    reported_title: String,
    /// The write the host has not confirmed yet.
    pending_save: Option<PendingSave>,
    /// How the open file is stored (encoding and line ending): a save writes
    /// it back in this form. Defaults to UTF-8/LF for an untitled document.
    file_meta: FileMeta,
    /// The exact bytes on disk, kept only when re-encoding the text would not
    /// reproduce them (mixed endings, a repaired decode, a misdetected
    /// encoding, binary content): a clean save writes them unchanged.
    original_bytes: Option<std::sync::Arc<Vec<u8>>>,
    disk: files::Tracking,
    /// The open bytes were malformed and repaired for display: saving edited
    /// text writes the repair.
    repaired: bool,
    /// The repair warning was already shown for this open.
    repair_warned: bool,
    /// The document text at the last confirmed save (the save point).
    ///
    /// A rope snapshot shares its untouched chunks with the live buffer, so
    /// the exact dirty comparison after a cancelled edit stays local instead
    /// of rescanning the document.
    saved: save_point::SavePoint,
    /// What a save requested from a prompt does once it confirms: close the
    /// window or start a new document. `None` when no prompt is waiting.
    after_save: Option<AfterSave>,
    /// The document generation: bumped whenever the document is replaced (a
    /// new document or an open). Answers to an unsaved-work prompt carry no
    /// token, so this is what tells an answer about the old document from one
    /// about the current document.
    generation: u64,
    /// The generation the last prompt described, while its answers may still
    /// apply. `None` once the document was replaced or the prompt's outcome
    /// was settled by a failure.
    prompt_generation: Option<u64>,
    /// Whether the window has keyboard focus: the caret is painted only then.
    /// The app starts focused; the host reports focus changes.
    focused: bool,
    /// The window DPI last reported by the host (96 until it says otherwise).
    dpi: u32,
    /// The full client height in pixels, the last size the host reported.
    ///
    /// The editor viewport is derived from it: client minus the status line
    /// and (when open) the find strip. Storing the client height instead of
    /// the viewport keeps every consumer correct when a chrome height changes
    /// (font size, find row toggled, status line added).
    client_height: f32,
    /// A transient status-line message (a refused link, a warning).
    status_message: Option<String>,
    /// A declined Markdown edit occupies the status row for four timer ticks.
    edit_notice: Option<(&'static str, u8)>,
    /// Cached "the buffer still fits Latin-1" answer, keyed by document
    /// revision: the encoding scan is O(document) and the status line asks
    /// every frame.
    latin1_fits: Cell<Option<(u64, bool)>>,
    /// The selection anchor a drag extends from; set by a mouse press.
    drag_anchor: Option<kern_view::Caret>,
    selected_unit: Option<mouse::UnitSelection>,
    table_drag: Option<table_scroll::Drag>,
    /// The scrollbar metrics last reported to the host, so an effect carries
    /// only changes.
    reported_scroll: Option<ScrollMetrics>,
    /// The find bar, when open.
    find: Option<FindBar>,
    /// In-memory query for the current document while the strip is closed.
    last_query: String,
    /// The settings sheet, when open.
    sheet: Option<SettingsSheet>,
    /// The one list-overlay slot: quick open, the outline or the command
    /// palette (its own `open` flag inside the overlay).
    picker: Picker,
    /// A settings change made through the sheet that is not on disk yet: the
    /// save is coalesced and emitted when the sheet closes (or the window
    /// does), so holding a key does not fsync per step.
    pending_config_save: Option<Config>,
    /// The original composition target lost focus. Discard its remaining
    /// results, including a commit and update in the same Windows message.
    dropped_composition: bool,
    /// Uncommitted input belongs to exactly one search field. It is only
    /// displayed there, never used to change matches or edit the document.
    find_composition: Option<(FindField, String)>,
    /// The settings in use.
    config: Config,
    /// The settings file was written by a newer Kern: apply in memory, never
    /// save over it.
    config_read_only: bool,
    /// The colors the paint plan resolves from.
    palette: Palette,
    /// The palette a host installed ([`App::set_palette`]); only
    /// [`ThemeChoice::Custom`](crate::ThemeChoice::Custom) uses it, and without
    /// one that choice falls back to the dark palette.
    custom_palette: Option<Palette>,
    system_palette: Palette,
    /// The opt-in latency log (`KERN_LATENCY_LOG`): `None` is the default and
    /// costs one branch per instrumented phase.
    latency: Option<LatencyLog>,
    /// A picker gesture ended by accepting or dismissing: the remaining mouse
    /// messages Windows derives from it (the button-up, and the next
    /// double-click for a triple click) must not reach the editor behind the
    /// closed overlay. Cleared by the next press, which starts a new gesture.
    suppress_gesture: bool,
    /// The image store the paint plan reads decoded images from. The layout's
    /// metrics share it (the host wires one store into both), so a widget is
    /// decoded once and painted at the size it reserved. `None` in tests and
    /// deployments without image support: widgets stay placeholders.
    image_store: Option<ImageStore>,
}

/// Vertical padding of the find strip around one line of text.
const FIND_STRIP_PADDING: f32 = 8.0;

/// Vertical padding of the status line around its one row of text.
const STATUS_PADDING: f32 = 4.0;
const FORMAT_NOTICE: &str = "Markdown can’t format this selection. Text unchanged.";
const LIST_NOTICE: &str = "Indenting this list would turn it into code. List unchanged.";

/// Margin between the settings sheet panel and the client edges.
const SHEET_MARGIN: f32 = 16.0;

/// Maximum width of the settings sheet panel.
const SHEET_MAX_WIDTH: f32 = 560.0;

/// The hint line under the settings rows.
const SHEET_FOOTER: &str = "Tab to move    ← → to adjust    Esc to close";

/// Horizontal margin between the list overlay panel and the client edges.
const OVERLAY_MARGIN: f32 = 16.0;

/// Padding inside the list overlay panel.
const OVERLAY_PADDING: f32 = 10.0;

/// Gap between list overlay rows (and under the query row).
const OVERLAY_ROW_GAP: f32 = 2.0;

/// Maximum width of the list overlay panel.
const OVERLAY_MAX_WIDTH: f32 = 560.0;

/// Maximum number of item rows the list overlay shows (it scrolls).
const OVERLAY_MAX_ROWS: usize = 10;

/// Share of the row width the detail text may take before the label loses.
const OVERLAY_DETAIL_SHARE: f32 = 0.5;

/// How far a derived double click may land from its press and still count as
/// the same gesture, in pixels. Windows only synthesizes the double click for
/// a second click at (nearly) the first point, so this only tolerates rounding
/// between the two messages.
const DOUBLE_CLICK_SLOP: f32 = 4.0;

/// The quick-open hint line.
const OVERLAY_FOOTER: &str = "Up/Down | Enter open | Esc close";

/// The outline hint line.
const OUTLINE_FOOTER: &str = "Up/Down | Enter jump | Esc close";

/// The command palette hint line.
const COMMANDS_FOOTER: &str = "Up/Down | Enter run | Esc close";

/// Which page the list overlay shows.
///
/// Quick open, the outline and the command palette are pages of one overlay
/// slot, never several overlays: [`Picker::overlay`] is the only list, and the
/// page decides what an accept does and which texts the paint plan uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerPage {
    /// Quick open: the recent files; accept asks the host to open a path.
    Files,
    /// The outline: the document's headings; accept moves the caret.
    Outline,
    /// The command palette: the available commands; accept runs one.
    Commands,
}

impl PickerPage {
    /// The message shown when the list has no rows at all or none match.
    pub(crate) fn empty_message(self, has_query: bool) -> &'static str {
        match (self, has_query) {
            (Self::Files, false) => "No recent files",
            (Self::Files, true) => "No matching files",
            (Self::Outline, false) => "No headings",
            (Self::Outline, true) => "No matching headings",
            (Self::Commands, false) => "No commands",
            (Self::Commands, true) => "No matching commands",
        }
    }

    /// The hint line under the rows.
    fn footer(self) -> &'static str {
        match self {
            Self::Files => OVERLAY_FOOTER,
            Self::Outline => OUTLINE_FOOTER,
            Self::Commands => COMMANDS_FOOTER,
        }
    }
}

/// The single list-overlay slot: a [`ListOverlay`] and which page it is.
///
/// The overlay's own `open` flag is the lifecycle; `kind` only says what the
/// open list is (and is stale, harmlessly, while it is closed).
struct Picker {
    kind: PickerPage,
    overlay: ListOverlay,
    /// Provisional text stays out of filtering and the UIA value until commit.
    preedit: Option<String>,
    #[cfg(all(windows, feature = "uia"))]
    invoked: Option<usize>,
    /// The row the last mouse press landed on: a release on a row that was
    /// already selected accepts it, and a derived double click belongs to it
    /// (the press is kept across a non-accepting release).
    press: Option<OverlayPress>,
    /// Fractional wheel rows carried to the next wheel event (a precision
    /// touchpad sends deltas smaller than one row).
    wheel_rows: f32,
}

/// One mouse press on an overlay row.
#[derive(Debug, Clone, Copy, PartialEq)]
struct OverlayPress {
    /// The filtered position pressed.
    position: usize,
    /// Whether it was already the selected row when it was pressed: only then
    /// does the release accept (one click selects, the next accepts).
    was_selected: bool,
    /// Where the press happened: a derived double click is only the same
    /// gesture when it lands at (nearly) the same point.
    x: f32,
    y: f32,
}

impl Default for Picker {
    fn default() -> Self {
        Self {
            kind: PickerPage::Files,
            overlay: ListOverlay::default(),
            preedit: None,
            #[cfg(all(windows, feature = "uia"))]
            invoked: None,
            press: None,
            wheel_rows: 0.0,
        }
    }
}

/// What accepting the selected row does, decided by the open page.
///
/// The action is typed at the picker boundary instead of being re-derived from
/// the row's string id in the app: the outline's jump offset cannot silently
/// fail to parse (it is asserted), a command row maps back to its action, and
/// a fourth page adds an arm here.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AcceptAction {
    /// Quick open: ask the host to open this path.
    OpenPath(PathBuf),
    /// The outline: move the caret to this source offset.
    Jump(usize),
    /// The command palette: run this command.
    Run(Action),
}

impl Picker {
    /// The action of accepting `item` on the open page.
    fn accept_action(&self, item: &ListItem) -> AcceptAction {
        match self.kind {
            PickerPage::Files => AcceptAction::OpenPath(PathBuf::from(&item.id)),
            PickerPage::Outline => AcceptAction::Jump(
                item.id
                    .parse()
                    .expect("outline row ids are decimal source offsets"),
            ),
            PickerPage::Commands => AcceptAction::Run(
                Action::from_id(&item.id).expect("command row ids are Action::id()"),
            ),
        }
    }
}

/// The list overlay panel's geometry for one frame.
struct OverlayLayout {
    padding: f32,
    text_margin: f32,
    /// The panel rectangle in window pixels.
    rect: kern_view::Rect,
    /// Height of the query row.
    header_height: f32,
    /// Height of one item row.
    row_height: f32,
    /// How many item rows fit (0 in a degenerate window).
    capacity: usize,
    /// How many item rows are painted: the matching rows up to the capacity,
    /// or one row for the empty message.
    visible_rows: usize,
}

/// A write the host has not confirmed yet.
struct PendingSave {
    /// The document text being written: on success it becomes the save point.
    text: TextBuffer,
    /// Where the host is writing. Committed to [`App`]'s path on success.
    path: PathBuf,
    /// A Save As path chosen while this write was in flight: written after
    /// this one confirms.
    next_path: Option<PathBuf>,
    /// The encoding the host wrote: committed to the file's meta on success
    /// (Latin-1 may have upgraded to UTF-8).
    encoding: Encoding,
    /// The write passed the original bytes through: the file on disk is not a
    /// re-encoding, so the meta and the kept bytes stay valid.
    passthrough: bool,
}

impl<M: TextMetrics + Clone> App<M> {
    /// An empty untitled document at `width` x `height`, measured with
    /// `metrics`.
    pub fn new(metrics: M, width: f32, height: f32) -> Self {
        Self::from_text(metrics, "", width, height)
    }

    /// A document over `text` at `width` x `height`, measured with `metrics`.
    ///
    /// `text` is the save point, so the document starts clean (an untitled
    /// buffer with content is assumed to be its own baseline).
    pub fn from_text(metrics: M, text: &str, width: f32, height: f32) -> Self {
        let width = sane(width);
        let height = sane(height);
        // The status line is bottom chrome: the editor starts with the space
        // above it.
        let status_height = metrics.line_height().max(0.0) + STATUS_PADDING;
        let config = Config::default();
        let state = EditorState::new_configured(
            BlockIndex::interactive_for_layout(text, false),
            width,
            (height - status_height).max(0.0),
            metrics,
            None,
            config.reveal_syntax,
        );
        let reported_title = title_for(None, false, false);
        let reported_scroll = Some(scroll_metrics(&state));
        let saved = save_point::SavePoint::clean(state.index());
        Self {
            state,
            path: None,
            dirty: false,
            error: None,
            reported_title,
            pending_save: None,
            file_meta: FileMeta::default(),
            original_bytes: None,
            disk: files::Tracking::default(),
            repaired: false,
            repair_warned: false,
            saved,
            after_save: None,
            desktop: false,
            control_font: controls::ControlFont::default(),
            search: search::Queue::default(),
            code: code::Controls::default(),
            syntax: Cell::default(),
            callouts: Default::default(),
            anchors: crate::outline::Anchors::default(),
            cut_location: None,
            generation: 0,
            prompt_generation: None,
            focused: true,
            dpi: 96,
            client_height: height,
            status_message: None,
            edit_notice: None,
            latin1_fits: Cell::new(None),
            drag_anchor: None,
            selected_unit: None,
            table_drag: None,
            reported_scroll,
            find: None,
            last_query: String::new(),
            sheet: None,
            picker: Picker::default(),
            pending_config_save: None,
            dropped_composition: false,
            find_composition: None,
            config,
            config_read_only: false,
            palette: Palette::default(),
            custom_palette: None,
            system_palette: Palette::default(),
            latency: None,
            suppress_gesture: false,
            image_store: None,
        }
    }

    /// Attach the image store the paint plan reads decoded images from.
    ///
    /// The store must be the one the layout metrics wraps (`ImageMetrics`),
    /// otherwise the painted cell and the decoded pixels can disagree; the
    /// host creates one store and passes it to both.
    pub fn with_image_store(mut self, images: ImageStore) -> Self {
        // An open document roots relative image paths at its directory; an
        // untitled app keeps whatever root the caller gave the store (fresh
        // stores have none).
        if let Some(dir) = self.path.as_deref().and_then(Path::parent) {
            images.set_document_dir(Some(dir.to_path_buf()));
        }
        // The caller owns the store's column: it must set it before the app is
        // built (or the app updates it on open/resize), so layout and paint
        // always decode at the same width.
        images.set_remote_loading(self.config.remote_images);
        if images.configure_diagrams(&self.config, self.palette) {
            self.state
                .refresh_widgets(|widget| matches!(widget, WidgetKind::Mermaid { .. }));
        }
        self.image_store = Some(images);
        self
    }

    /// Open `path` into a fresh app.
    pub fn open(
        metrics: M,
        path: impl AsRef<Path>,
        width: f32,
        height: f32,
    ) -> std::io::Result<Self> {
        let mut app = Self::new(metrics, width, height);
        app.open_path(path)?;
        // A constructor returns a complete app: the caller shows the window
        // with this title, so it counts as already reported.
        app.reported_title = app.title();
        // The host's scrollbar is set up from `scroll_metrics` when the window
        // is created, so no change effect is pending.
        app.reported_scroll = Some(scroll_metrics(&app.state));
        Ok(app)
    }

    /// Replace the document with the contents of `path`.
    ///
    /// The bytes are decoded by the file codec: the buffer gets LF line
    /// endings and the file's encoding and line-ending style are remembered
    /// for the next save (see [`crate::encoding`]). A malformed file still
    /// opens, repaired for display; its original bytes are kept until the
    /// first save of an edit.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let start = self.latency_start();
        let result = self.open_path_inner(path);
        self.latency_record("open_file", Phase::Open, start);
        result
    }

    /// [`open_path`](Self::open_path) without the latency wrapper.
    fn open_path_inner(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        self.finish_autosave();
        let path = path.as_ref();
        let stamp = files::Stamp::read(path).ok();
        let bytes = std::fs::read(path)?;
        self.open_bytes(path.to_path_buf(), bytes, stamp);
        Ok(())
    }

    fn open_bytes(&mut self, path: PathBuf, bytes: Vec<u8>, stamp: Option<files::Stamp>) {
        let (decoded, original) = decode_file_owned(bytes);
        self.open_decoded(path, decoded, original);
        self.disk.observed = stamp;
    }

    /// Replace the document with already-decoded `text`, remembering `path`
    /// as its file.
    ///
    /// The text is taken to be UTF-8 (no BOM): line endings are normalized to
    /// LF and the dominant style is remembered for the save. Use
    /// [`App::open_path`] to read a file in any supported encoding.
    ///
    /// `text` becomes the save point: the document is clean until edited.
    /// This emits no effects and does not update the host's window title - an
    /// embedder calling it directly must repaint and retitle (the next
    /// [`App::handle`] also reports the title and scrollbar changes).
    pub fn open_text(&mut self, path: PathBuf, text: &str) {
        let start = self.latency_start();
        let decoded = decode_text(text, Encoding::Utf8);
        let original = (!decoded.round_trips).then(|| text.as_bytes().to_vec());
        self.open_decoded(path, decoded, original);
        self.latency_record("open_text", Phase::Open, start);
    }

    /// Install a decoded document and the bytes it came from.
    ///
    /// The original bytes are kept only when re-encoding the text would not
    /// reproduce them: then a clean save must write them unchanged instead of
    /// rewriting the file (mixed endings, a repair, a misdetected encoding).
    fn open_decoded(&mut self, path: PathBuf, decoded: DecodedFile, original: Option<Vec<u8>>) {
        self.abandon_input();
        let width = self.state.width();
        // The find bar closes; the status line stays. The new document gets
        // the whole area above the status line.
        let height = (self.client_height - self.status_height()).max(0.0);
        // Image widgets resolve relative destinations against this document's
        // directory and scale to its readable column: update the shared
        // store before the layout that will decode them.
        if let Some(images) = &self.image_store {
            images.set_document_dir(path.parent().map(Path::to_path_buf));
            let inset = self
                .state
                .metrics()
                .document_inset(width, self.readable_width_px(self.config.readable_width));
            images.set_max_width(kern_layout::content_width(width, inset));
        }
        let metrics = self.state.metrics().clone();
        // The readable column is a setting of the app, not of the document:
        // pass it to the constructor so the new document is laid out once at
        // its inset instead of full width and then re-wrapped.
        self.state = EditorState::new_configured(
            self.index_for_window(&decoded.text),
            width,
            height,
            metrics,
            self.readable_width_px(self.config.readable_width),
            self.config.reveal_syntax,
        );
        self.search.close();
        self.find = None;
        self.last_query = String::new();
        // The list-overlay picker's purpose is fulfilled by an open, whoever
        // requested it; a stale overlay must not outlive its document.
        self.picker.overlay.cancel();
        // The cached encoding scan belongs to the document this replaces.
        self.latin1_fits.set(None);
        // A document that opened successfully is a recent file: quick open's
        // list follows every open, however it was requested (dialog, command
        // line, quick open itself). The host persists the list (see
        // `persist_recents`).
        self.config.remember_document(&path);
        self.path = Some(path);
        self.dirty = false;
        self.error = None;
        self.status_message = None;
        self.edit_notice = None;
        self.pending_save = None;
        self.file_meta = decoded.meta;
        self.original_bytes = if decoded.round_trips {
            None
        } else {
            original.map(std::sync::Arc::new)
        };
        self.repaired = decoded.repaired;
        self.repair_warned = false;
        self.saved = save_point::SavePoint::clean(self.state.index());
        self.after_save = None;
        // Any answer to a prompt about the replaced document is stale now.
        self.advance_generation();
        // A press pending from the old document must not extend into the new
        // one (F-AR-012).
        self.drag_anchor = None;
    }

    /// Only a move to a new directory changes relative image destinations.
    /// A previous resize may have advanced the image generation, but it
    /// already measured the new column. Reconfiguring on every save would
    /// reflow it again and scroll the viewport back to the caret.
    fn update_saved_image_directory(&mut self) {
        let Some(images) = &self.image_store else {
            return;
        };
        let old = images.generation();
        images.set_document_dir(
            self.path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_path_buf),
        );
        if old == images.generation() {
            return;
        }
        let Some(metrics) = self.state.metrics().refreshed() else {
            return;
        };
        let readable = self.state.readable_width();
        self.state.reconfigure(Some(metrics), readable);
    }

    // -- accessors ---------------------------------------------------------

    /// The editor state.
    pub fn state(&self) -> &EditorState<M> {
        &self.state
    }

    /// Keep navigation in sync without waiting on an in-flight save.
    #[cfg(windows)]
    pub(crate) fn sync_headings(
        &mut self,
        headings: &mut crate::outline::sidebar::HeadingIndex,
    ) -> bool {
        headings.sync(
            &mut self.state,
            self.generation,
            self.config.heading_outline,
        )
    }

    /// The editor state, for a host that needs a view setter the app does not
    /// wrap (M0: sealing the history on focus loss).
    pub fn state_mut(&mut self) -> &mut EditorState<M> {
        self.finish_autosave();
        self.saved.forget_edits();
        &mut self.state
    }

    /// The document generation: bumped whenever the document is replaced.
    ///
    /// The block index revision restarts at zero for a fresh index, so a
    /// change detector must combine it with this generation to notice an
    /// open/new that replaced the document without edits.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The whole document text.
    pub fn text(&self) -> String {
        self.state.text()
    }

    /// The file the document was opened from, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Check the current file against the exact last save point. Save As to
    /// another name has its own system overwrite prompt. A deleted file is a
    /// conflict too, so a save never silently undoes an external deletion.
    pub fn save_conflicts_with(&self, path: &Path) -> std::io::Result<bool> {
        if self.path() != Some(path) {
            return Ok(false);
        }
        Ok(!files::matches_saved(
            path,
            self.saved.text(),
            &self.file_meta,
            self.original_bytes.as_deref().map(Vec::as_slice),
        )?)
    }

    /// How the open file is stored (encoding and line ending).
    ///
    /// Set when a file is opened and kept across Save As, so a save writes the
    /// document back in the form it was read in. The encoding is the one the
    /// next save will use: a Latin-1 document whose text gained a character
    /// Latin-1 cannot hold reports UTF-8 (the save upgrades rather than loses
    /// it).
    pub fn file_meta(&self) -> FileMeta {
        FileMeta {
            encoding: self.effective_encoding(),
            line_ending: self.file_meta.line_ending,
        }
    }

    /// The encoding the next save uses: Latin-1 upgrades to UTF-8 when the
    /// buffer holds a character it cannot represent.
    ///
    /// The scan is O(document) and the status line asks every frame, so its
    /// answer is cached per document revision.
    fn effective_encoding(&self) -> Encoding {
        if self.file_meta.encoding != Encoding::Latin1 {
            return self.file_meta.encoding;
        }
        let revision = self.state.index().revision();
        let fits = match self.latin1_fits.get() {
            Some((cached, fits)) if cached == revision => fits,
            _ => {
                let fits = self
                    .state
                    .index()
                    .text_buffer()
                    .chars()
                    .all(|ch| u32::from(ch) <= 0xFF);
                self.latin1_fits.set(Some((revision, fits)));
                fits
            }
        };
        if fits {
            Encoding::Latin1
        } else {
            Encoding::Utf8
        }
    }

    /// Whether the document differs from the save point.
    ///
    /// Derived from the saved text on every document change - never claimed by
    /// a save request - so undo back to the save point is clean and an edit
    /// made while a write is in flight stays dirty after it completes.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The last error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The window title: the file name (or `Untitled`), a `*` when dirty and
    /// the app name.
    pub fn title(&self) -> String {
        title_for(
            self.path.as_deref(),
            self.dirty,
            self.state.index().is_source(),
        )
    }

    fn index_for_window(&self, text: &str) -> BlockIndex {
        BlockIndex::interactive_for_layout(text, self.state.index().is_source())
            .with_options(self.config.document_options())
    }

    /// Whether the window has keyboard focus (the caret paints only then).
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// The find bar, when it is open.
    pub fn find(&self) -> Option<&FindBar> {
        self.find.as_ref()
    }

    /// Whether the find bar is open and owns the keyboard.
    pub fn find_focused(&self) -> bool {
        self.find.as_ref().is_some_and(|find| find.focused)
    }

    /// Which find field owns typing while the bar is focused.
    pub fn find_field(&self) -> Option<FindField> {
        self.find.as_ref().map(|find| find.field)
    }

    /// The settings sheet, when it is open.
    pub fn settings_sheet(&self) -> Option<&SettingsSheet> {
        self.sheet.as_ref()
    }

    /// Whether the settings sheet is open (and takes modal input).
    pub fn settings_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// Whether the list overlay is open, whichever page it shows.
    ///
    /// This is the one "is a list open" question for hosts: [`quick_open`],
    /// [`outline`] and [`command_palette`] each report only their own page,
    /// and [`picker`](Self::picker) returns the page with the list.
    ///
    /// [`quick_open`]: Self::quick_open
    /// [`outline`]: Self::outline
    /// [`command_palette`]: Self::command_palette
    pub fn picker_open(&self) -> bool {
        self.picker.overlay.is_open()
    }

    /// Whether a modal layer owns editor input: the settings sheet or
    /// the list overlay ([`picker_open`](Self::picker_open)).
    ///
    /// This blocks document links and typing beneath the overlay. The find
    /// strip can coexist with document input.
    pub fn modal_open(&self) -> bool {
        self.sheet.is_some() || self.picker_open()
    }

    /// Whether any modal layer owns the keyboard:
    /// [`modal_open`](Self::modal_open) plus the find strip.
    pub fn keyboard_modal_open(&self) -> bool {
        self.modal_open() || self.find.is_some()
    }

    /// The open list overlay and which page it shows, if any.
    ///
    /// The one page-aware accessor: [`quick_open`], [`outline`] and
    /// [`command_palette`] are thin filters over it, so a fourth picker page
    /// needs no fourth method.
    ///
    /// [`quick_open`]: Self::quick_open
    /// [`outline`]: Self::outline
    /// [`command_palette`]: Self::command_palette
    pub fn picker(&self) -> Option<(PickerPage, &ListOverlay)> {
        self.picker
            .overlay
            .is_open()
            .then_some((self.picker.kind, &self.picker.overlay))
    }

    /// The open overlay if it shows `page`.
    fn page(&self, page: PickerPage) -> Option<&ListOverlay> {
        self.picker()
            .filter(|(open, _)| *open == page)
            .map(|(_, overlay)| overlay)
    }

    /// The quick-open list overlay, when it is open.
    ///
    /// While it is open it owns the keyboard over the editor and the find
    /// strip (the settings sheet owns it over quick open). `None` while
    /// another page (the outline, the command palette) is the open one - there
    /// is one overlay slot; ask [`picker_open`](Self::picker_open) for "any
    /// list open", or [`picker`](Self::picker) for the page and the list.
    pub fn quick_open(&self) -> Option<&ListOverlay> {
        self.page(PickerPage::Files)
    }

    /// The outline list overlay, when it is open.
    ///
    /// Same slot and keyboard ownership as [`quick_open`](Self::quick_open);
    /// accepting a row jumps the caret instead of opening a file.
    pub fn outline(&self) -> Option<&ListOverlay> {
        self.page(PickerPage::Outline)
    }

    /// The command palette list overlay, when it is open.
    ///
    /// Same slot and keyboard ownership as [`quick_open`](Self::quick_open);
    /// accepting a row runs its command instead.
    pub fn command_palette(&self) -> Option<&ListOverlay> {
        self.page(PickerPage::Commands)
    }

    /// Height of the find strip in pixels: one line of text per row (query,
    /// plus replacement when shown) and padding.
    pub fn find_strip_height(&self) -> f32 {
        self.strip_height(self.find.as_ref().is_some_and(|find| find.replace_visible))
    }

    /// The height the strip would have with `replace_visible` rows.
    fn strip_height(&self, replace_visible: bool) -> f32 {
        let rows = if replace_visible { 2.0 } else { 1.0 };
        self.find_row_height() * rows + FIND_STRIP_PADDING
    }

    fn find_row_height(&self) -> f32 {
        let height = self.control_height();
        if self.state.metrics().document_layout() {
            // Leave room for control borders and space between the two rows.
            (height * 1.5).ceil()
        } else {
            height
        }
    }

    /// The document height in pixels: the scrollable extent.
    pub fn document_height(&self) -> f32 {
        self.state.document_height()
    }

    /// The scrollbar metrics of the current state.
    pub fn scroll_metrics(&self) -> ScrollMetrics {
        scroll_metrics(&self.state)
    }

    /// The window DPI last reported by the host.
    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    /// The full client height in pixels, the last size the host reported.
    pub fn client_height(&self) -> f32 {
        self.client_height
    }

    /// Height of the status line in pixels: one row of text plus padding.
    pub fn status_height(&self) -> f32 {
        self.control_height() + STATUS_PADDING
    }

    /// The status line's content, computed from the live state.
    pub fn status_info(&self) -> StatusInfo {
        let buffer = self.state.index().text_buffer();
        let (line, column) = caret_line_column(buffer, self.state.caret().offset);
        let meta = self.file_meta();
        StatusInfo {
            path: self.path.clone(),
            dirty: self.dirty,
            line,
            column,
            selection_chars: range_chars(buffer, self.state.selection().range()),
            encoding: meta.encoding,
            line_ending: meta.line_ending,
            message: self
                .edit_notice
                .map(|(message, _)| message)
                .or(self.disk.warning)
                .map(str::to_owned)
                .or_else(|| self.status_message.clone()),
        }
    }

    /// The status strip's rectangle: full width, bottom-anchored, never
    /// taller than the client.
    fn status_rect(&self) -> kern_view::Rect {
        let height = self.status_height().min(self.client_height).max(0.0);
        let y = (self.client_height - height).max(0.0);
        kern_view::Rect::new(0.0, y, self.state.width(), height)
    }

    /// The find strip's rectangle when the bar is open: directly above the
    /// status row, clamped to the room that is left.
    ///
    /// Stacking is allocated in priority order from the bottom: the status row
    /// keeps its height first, the find strip gets what remains (it can be
    /// clipped to nothing in a degenerate window), the editor gets the rest.
    /// That is what keeps the two strips from overlapping.
    pub(crate) fn find_rect(&self) -> Option<kern_view::Rect> {
        self.find.as_ref()?;
        let status = self.status_rect();
        let height = self.find_strip_height().min(status.y).max(0.0);
        Some(kern_view::Rect::new(
            0.0,
            (status.y - height).max(0.0),
            self.state.width(),
            height,
        ))
    }

    /// The status line's paint strip, anchored to the bottom of the client.
    fn status_paint(&self) -> StatusPaint {
        StatusPaint {
            rect: self.status_rect(),
            items: if let Some((message, _)) = self.edit_notice {
                vec![("message".into(), message.into())]
            } else {
                self.status_info().items()
            },
        }
    }

    #[cfg(windows)]
    pub(crate) fn needs_file_tick(&self) -> bool {
        self.path.is_some() || self.edit_notice.is_some()
    }

    /// The settings in use.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The colors the paint plan resolves from.
    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Install a custom palette (a host with its own colors).
    ///
    /// It stays in effect while the theme choice is
    /// [`ThemeChoice::Custom`](crate::ThemeChoice::Custom); choosing a
    /// built-in theme replaces it, but
    /// the installed palette is remembered, so returning to `Custom` restores
    /// it. Without one or an imported theme, `Custom` resolves to the dark fallback
    /// ([`Palette::for_choice_with`]). A host with retained drawing resources
    /// (the GDI painter's brushes) must rebuild them from the new palette -
    /// the painter falls back to frame-local brushes when they are stale, but
    /// that is a failure path, not the intended one.
    pub fn set_palette(&mut self, palette: Palette) {
        self.custom_palette = Some(palette);
        // The theme invariant: a built-in choice always paints its own
        // palette. The installed one is remembered for `Custom`, never shown
        // under Light/Dark/High Contrast.
        self.palette = Palette::resolve(&self.config, self.system_palette, Some(palette));
        self.refresh_diagram_theme();
    }

    fn refresh_diagram_theme(&mut self) {
        if let Some(images) = &self.image_store {
            if images.configure_diagrams(&self.config, self.palette) {
                self.state
                    .refresh_widgets(|widget| matches!(widget, WidgetKind::Mermaid { .. }));
            }
        }
    }

    /// Apply an appearance notification without writing settings, moving
    /// the caret or invalidating shaped document geometry.
    pub fn set_system_palette(&mut self, palette: Palette) -> Vec<Effect> {
        self.system_palette = palette;
        let mut effects = Vec::new();
        if self.sync_palette(
            Palette::resolve(&self.config, palette, self.custom_palette),
            &mut effects,
        ) {
            effects.push(Effect::Repaint);
        }
        effects
    }

    /// The host-installed custom palette, if any.
    pub fn custom_palette(&self) -> Option<Palette> {
        self.custom_palette
    }

    /// Re-resolve the painted palette from `config`'s theme and the remembered
    /// host palette; report it to the host when it changed.
    ///
    /// Every path that reports effects resolves through here, so a settings
    /// change and the repair of an unchanged one cannot disagree. Returns
    /// whether the palette changed.
    fn sync_palette(&mut self, palette: Palette, effects: &mut Vec<Effect>) -> bool {
        if palette == self.palette {
            return false;
        }
        self.palette = palette;
        self.refresh_diagram_theme();
        // The host owns retained brushes: it must rebuild them from the new
        // palette even when nothing is saved (read-only config).
        effects.push(Effect::SetPalette(palette));
        true
    }

    // -- latency log -------------------------------------------------------

    /// Attach (or detach) the opt-in latency log.
    ///
    /// The log is a diagnostic instrument: attaching one never changes what
    /// the app does, only what it records (see [`crate::latency`]).
    pub fn with_latency_log(mut self, log: Option<LatencyLog>) -> Self {
        self.latency = log;
        self
    }

    /// Attach or detach the latency log on a live app.
    pub fn set_latency_log(&mut self, log: Option<LatencyLog>) {
        self.latency = log;
    }

    /// The attached latency log, if any.
    pub fn latency_log(&self) -> Option<&LatencyLog> {
        self.latency.as_ref()
    }

    /// Start an instrumented section: `None`, with no clock read, when the
    /// log is disabled.
    fn latency_start(&self) -> Option<Instant> {
        self.latency.as_ref().map(|_| Instant::now())
    }

    /// Record a section unless the log is disabled.
    ///
    /// `start` is the [`Instant`] taken when the section began; rows nest and
    /// are inclusive, so a caller must not sum them across phases.
    fn latency_record(&self, event: &'static str, phase: Phase, start: Option<Instant>) {
        if let (Some(log), Some(start)) = (&self.latency, start) {
            log.record(event, phase, start.elapsed());
        }
    }

    /// Install `config` without saving it: the host loads the file at
    /// startup and applies it here (a user change is
    /// [`Event::SettingsChanged`], which does save).
    ///
    /// The palette follows the theme choice; the metrics are not touched -
    /// the host builds them from the config before constructing the app
    /// (metrics at startup would otherwise be rebuilt twice).
    pub fn with_config(mut self, config: Config) -> Self {
        let (mut config, _warnings) = config.normalized();
        // A constructor open (`App::open`) recorded its file before the host
        // installed the settings: merge instead of dropping it (F-TR-007).
        // The in-memory list is the more recent one, so it goes first; the
        // loaded list follows, deduped by the same key and capped.
        for recent in self.config.recent_files.iter().rev() {
            config
                .recent_files
                .retain(|existing| recent_key(existing) != recent_key(recent));
            config.recent_files.insert(0, recent.clone());
        }
        config.recent_files.truncate(MAX_RECENT_FILES);
        // Custom keeps the host's palette when there is one, and has a defined
        // fallback when there is not - never a silent leftover theme.
        self.palette = Palette::resolve(&config, self.system_palette, self.custom_palette);
        if let Some(images) = &self.image_store {
            if images.configure_diagrams(&config, self.palette) {
                self.state
                    .refresh_widgets(|widget| matches!(widget, WidgetKind::Mermaid { .. }));
            }
            if self.config.remote_images != config.remote_images {
                images.set_remote_loading(config.remote_images);
                self.state.refresh_widgets(crate::image::is_web_widget);
            }
        }
        self.state.set_document_options(config.document_options());
        if config.source_mode != self.config.source_mode {
            self.state.set_source_mode(config.source_mode);
        }
        self.state.set_reveal_syntax(config.reveal_syntax);
        self.config = config;
        // Readable width is layout state, not just a stored value: applying it
        // here centers the column at the current width (a no-op at full
        // width). Later width changes re-derive the inset in the view.
        self.state
            .set_readable_width(self.readable_width_px(self.config.readable_width));
        self
    }

    /// The readable width in layout pixels.
    ///
    /// `readable_width` is persisted in logical pixels at 96 DPI (like
    /// `font_size`), while the layout works in window pixels: scale by the
    /// window DPI so the column keeps its apparent width (and its character
    /// count) across monitors.
    fn readable_width_px(&self, readable: Option<f32>) -> Option<f32> {
        readable.map(|width| width * self.dpi as f32 / 96.0)
    }

    /// Enable commands that need a native multi-document window.
    /// The standalone app keeps its in-place New and Close behavior.
    pub fn with_desktop(mut self) -> Self {
        self.enable_desktop();
        self
    }

    pub(crate) fn enable_desktop(&mut self) {
        self.desktop = true;
    }

    /// Install a loaded settings document: its config, palette and read-only
    /// flag (a file from a newer Kern is applied but never saved over).
    pub fn with_loaded_config(self, loaded: LoadedConfig) -> Self {
        let LoadedConfig {
            config, read_only, ..
        } = loaded;
        let mut app = self.with_config(config);
        app.config_read_only = read_only;
        app
    }

    /// Whether the settings file is read-only (written by a newer Kern).
    pub fn config_read_only(&self) -> bool {
        self.config_read_only
    }

    /// Mark the settings read-only: changes still apply in memory, but they
    /// are never saved over the file.
    pub fn set_config_read_only(&mut self, read_only: bool) {
        self.config_read_only = read_only;
    }

    /// Replace the text metrics after a DPI change and re-lay out.
    ///
    /// The host re-creates its font for the new DPI and hands the new metrics
    /// here; the document, the caret, the selection and the history are
    /// untouched. The status line and the find strip are measured in line
    /// heights, so the editor viewport is re-applied with the new metrics.
    pub fn set_metrics(&mut self, metrics: M) -> EditOutcome {
        let start = self.latency_start();
        let mut outcome = self.state.set_metrics(metrics);
        // The status line and the find strip are measured in line heights:
        // their new heights change how much of the client is the editor.
        let resize = self
            .state
            .apply(Command::SetViewportHeight(self.editor_viewport_height()));
        outcome.layout_rebuilt |= resize.layout_rebuilt;
        outcome.viewport_changed |= resize.viewport_changed;
        self.latency_record("metrics", Phase::Layout, start);
        outcome
    }

    // -- event handling ----------------------------------------------------

    /// Handle one event and return the effects the host must apply.
    ///
    /// The `ConfigMetrics` bound is only for the settings events
    /// ([`Event::SettingsChanged`], [`Event::SettingsAdjust`],
    /// [`Event::SettingsActivate`]): every other event is metrics-agnostic,
    /// and the constructors, painting and accessors stay available for any
    /// metrics (a shaping test double, a replay).
    ///
    /// With a latency log attached this also records one `event` row for the
    /// whole dispatch; it never changes the returned effects. The event row is
    /// inclusive of the phase rows recorded inside it (see
    /// [`crate::latency`]).
    pub fn handle(&mut self, event: Event) -> Vec<Effect>
    where
        M: ConfigMetrics,
    {
        if self.latency.is_none() {
            return self.handle_event(event);
        }
        let name = event.name();
        let start = Instant::now();
        let effects = self.handle_event(event);
        self.latency_record(name, Phase::Event, Some(start));
        effects
    }

    /// [`handle`](Self::handle) without the latency wrapper: the dispatch
    /// itself.
    fn handle_event(&mut self, event: Event) -> Vec<Effect>
    where
        M: ConfigMetrics,
    {
        #[cfg(all(windows, feature = "uia"))]
        {
            self.picker.invoked = None;
        }
        // The remaining messages of a gesture that accepted or dismissed a
        // picker belong to that gesture, not to the editor behind it: after a
        // double click Windows still sends the matching button-up and, for a
        // triple click, another double-click and up. Swallow every mouse event
        // up to the next press (the start of a new gesture).
        if let Event::Mouse(mouse) = &event {
            if self.suppress_gesture {
                if matches!(mouse.kind, MouseKind::Down | MouseKind::Context) {
                    self.suppress_gesture = false;
                } else {
                    return Vec::new();
                }
            }
        }
        let mut effects = Vec::new();
        if let (Event::FileTick, Some((_, ticks))) = (&event, &mut self.edit_notice) {
            *ticks -= 1;
            if *ticks == 0 {
                self.edit_notice = None;
                effects.push(Effect::Repaint);
            }
        }
        if !matches!(
            &event,
            Event::FileTick
                | Event::ImagesReady
                | Event::FindReady
                | Event::Wheel(_)
                | Event::PanTable { .. }
                | Event::ScrollBar(_)
                | Event::Resize { .. }
                | Event::DpiChanged(_)
                | Event::Focus(_)
        ) && self.finish_autosave()
        {
            effects.push(Effect::Repaint);
        }
        self.report_recovery(&mut effects);
        let find_was_open = self.find.is_some();
        let find_was_focused = self.find_focused();
        // One routing table decides which modal layer owns the event (the
        // sheet is topmost, then the list overlay); each layer then handles
        // what it was given and everything else is dropped.
        match modal_target(&event, self.sheet.is_some(), self.picker.overlay.is_open()) {
            Some(ModalLayer::Sheet) => {
                // The settings sheet is modal for editor input: keys are
                // routed to it (document shortcuts still work), everything
                // else is dropped. A composition typed into it is remembered
                // so its commit cannot land in the document after it closes.
                self.track_dropped_composition(&event);
                let resync_scroll = matches!(&event, Event::ScrollBar(_));
                match event {
                    Event::Key(key) => self.handle_sheet_key(key, &mut effects),
                    Event::Mouse(mouse) => self.handle_sheet_mouse(mouse, &mut effects),
                    _ => {}
                }
                if resync_scroll {
                    // The native thumb already moved with the drag this event
                    // reports: put it back where the view actually is.
                    effects.push(Effect::SetScrollInfo(self.scroll_metrics()));
                }
                return self.report_state_changes(find_was_open, find_was_focused, effects);
            }
            Some(ModalLayer::Picker) => {
                let resync_scroll = matches!(&event, Event::ScrollBar(_));
                match event {
                    Event::Key(key) => self.handle_overlay_key(key, &mut effects),
                    Event::Composition(input) => self.handle_composition(input, &mut effects),
                    Event::Text(text) => self.overlay_append_text(&text, &mut effects),
                    Event::Mouse(mouse) => self.handle_overlay_mouse(mouse, &mut effects),
                    Event::Wheel(delta) => self.handle_overlay_wheel(delta, &mut effects),
                    Event::QuickOpenRequested => self.open_quick_open(&mut effects),
                    Event::OutlineRequested => self.open_outline(&mut effects),
                    Event::CommandPaletteRequested => self.open_commands(&mut effects),
                    Event::OverlayQueryChanged(text) => self.overlay_set_query(text, &mut effects),
                    Event::OverlayMove(delta) => self.overlay_move(delta, &mut effects),
                    Event::OverlaySelect { position, activate } => {
                        if self.picker_open() && position < self.picker.overlay.len() {
                            self.picker.press = None;
                            self.picker.overlay.select(position);
                            if activate {
                                self.overlay_accept(&mut effects);
                            } else {
                                effects.push(Effect::Repaint);
                            }
                        }
                    }
                    Event::OverlayAccept => self.overlay_accept(&mut effects),
                    Event::OverlayCancel => self.overlay_cancel(&mut effects),
                    _ => {}
                }
                if resync_scroll {
                    effects.push(Effect::SetScrollInfo(self.scroll_metrics()));
                }
                return self.report_state_changes(find_was_open, find_was_focused, effects);
            }
            None => {}
        }
        match event {
            Event::Key(key) => self.handle_key(key, &mut effects),
            Event::Accessible(action) => self.accessible(action, &mut effects),
            Event::CorrectSpelling(pick) => self.correct_spelling(pick, &mut effects),
            Event::CopyCode(target) => self.copy_code(target, &mut effects),
            Event::Text(text) => {
                if self.find_focused() {
                    self.append_find_text(&text, &mut effects);
                } else {
                    // The buffer convention is LF: an IME or automation commit
                    // with CRLF/CR must not make a clean document disagree with
                    // the file a save writes.
                    let outcome = self.apply_edit(Command::Insert(normalize_input(text)), "text");
                    self.note_outcome(outcome, &mut effects);
                }
            }
            Event::Composition(composition) => {
                self.handle_composition(composition, &mut effects);
            }
            Event::DpiChanged(dpi) => {
                // The host owns the font and already re-laid out through
                // `set_metrics`; the app records the scale and repaints.
                self.dpi = dpi;
                // A readable column is stored in logical pixels: its physical
                // width follows the DPI, so it is re-applied at the new scale
                // (a no-op without a column or when the inset is unchanged).
                // Images scale to that same column, so the store learns it
                // first.
                if let Some(images) = &self.image_store {
                    let width = self.state.width();
                    let inset = self
                        .state
                        .metrics()
                        .document_inset(width, self.readable_width_px(self.config.readable_width));
                    images.set_max_width(kern_layout::content_width(width, inset));
                }
                if self.config.readable_width.is_some() {
                    self.state
                        .set_readable_width(self.readable_width_px(self.config.readable_width));
                }
                effects.push(Effect::Repaint);
            }
            Event::Resize { width, height } => {
                // Images scale to the new column before the re-wrap that
                // consumes the size, so the first frame at a new width is
                // already right.
                if let Some(images) = &self.image_store {
                    if width.is_finite() && width > 0.0 {
                        let inset = self.state.metrics().document_inset(
                            width,
                            self.readable_width_px(self.config.readable_width),
                        );
                        images.set_max_width(kern_layout::content_width(width, inset));
                    }
                }
                // Each dimension is applied independently: a zero height hides
                // everything but does not make the width unknown.
                let mut changed = false;
                if width.is_finite() && width > 0.0 && width != self.state.width() {
                    self.apply_layout(Command::SetWidth(width), "width");
                    changed = true;
                }
                if height.is_finite() && height >= 0.0 && self.set_client_height(height) {
                    changed = true;
                }
                if changed {
                    effects.push(Effect::Repaint);
                }
            }
            Event::PanTable { x, y, delta } => self.pan_at(x, y, delta, &mut effects),
            Event::Wheel(delta) => {
                let outcome = self.state.apply(Command::Scroll(delta));
                self.note_outcome(outcome, &mut effects);
            }
            Event::Mouse(mouse) => self.handle_mouse(mouse, &mut effects),
            Event::LinkClick { offset, modifiers } => {
                self.link_click(offset, modifiers, &mut effects)
            }
            Event::Clipboard(text) => self.handle_clipboard(text, &mut effects),
            Event::ClipboardMarkdown(text, serial) => {
                self.paste_markdown(text, serial, &mut effects)
            }
            Event::Focus(focused) => self.handle_focus(focused, &mut effects),
            Event::ScrollBar(request) => self.handle_scrollbar(request, &mut effects),
            Event::Copy if !self.find_focused() => self.copy(CopyFlavor::Plain, &mut effects),
            Event::Cut if !self.find_focused() => self.cut(&mut effects),
            Event::CutCopied(target) if !self.find_focused() && target == self.cut_target() => {
                self.delete_cut(&mut effects);
            }
            Event::FragmentCopied(target, serial)
                if !self.find_focused() && target == self.cut_target() =>
            {
                self.delete_cut(&mut effects);
                if serial != 0
                    && target.revision.checked_add(1) == Some(self.state.index().revision())
                {
                    self.cut_location = Some((self.cut_target(), serial));
                }
            }
            Event::Copy | Event::Cut | Event::CutCopied(_) | Event::FragmentCopied(..) => {}
            Event::Paste => effects.push(Effect::RequestClipboard),
            Event::FindOpen => self.open_find(&mut effects),
            Event::FindClose => self.close_find(&mut effects),
            Event::FindFocus(field) => {
                if let Some(find) = &mut self.find {
                    if field == FindField::Query || find.replace_visible {
                        find.focused = true;
                        find.field = field;
                        effects.push(Effect::Repaint);
                    }
                }
            }
            Event::FindQueryChanged(text) => self.set_find_query(text, &mut effects),
            Event::FindToggleReplace => self.toggle_replace(&mut effects),
            Event::FindReplaceChanged(text) => self.set_find_replace(text, &mut effects),
            Event::FindReplaceOne => self.replace_one(&mut effects),
            Event::FindReplaceAll => self.replace_all(&mut effects),
            Event::FindCommand(command) => self.find_command(command, &mut effects),
            Event::FindNext => self.find_step(true, &mut effects),
            Event::FindPrev => self.find_step(false, &mut effects),
            Event::GoToHeading(source) => {
                if !self.modal_open() {
                    self.jump_to_heading(source);
                    effects.push(Effect::Repaint);
                }
            }
            Event::Save => self.save(&mut effects),
            Event::LinkEdited(draft, change) => self.commit_link(*draft, change, &mut effects),
            Event::FindReady => {
                self.finish_search(&mut effects);
                if effects.is_empty() {
                    return effects;
                }
            }
            Event::ImagesReady => {
                let Some(images) = &self.image_store else {
                    return effects;
                };
                let (changed, retry) = images.take_changes();
                if !changed.is_empty() {
                    self.state.refresh_widgets(|widget| changed.affects(widget));
                } else if !retry {
                    return effects;
                }
                effects.push(Effect::Repaint);
            }
            Event::FileTick => {
                self.finish_search(&mut effects);
                self.file_tick(&mut effects);
                if effects.is_empty() {
                    return effects;
                }
            }
            Event::Saved => {
                if let Some(pending) = self.pending_save.take() {
                    let recents_before = self.config.recent_files.clone();
                    // A cheap snapshot of the exact revision that was written.
                    // Further typing while the host saved must remain dirty.
                    self.saved = save_point::SavePoint::saved(pending.text);
                    self.disk.reset();
                    self.error = None;
                    if !pending.passthrough {
                        // The encoding actually written becomes the file's:
                        // an upgraded Latin-1 document stays UTF-8, and the
                        // original bytes no longer describe the file on disk.
                        self.file_meta.encoding = pending.encoding;
                        self.original_bytes = None;
                        self.repaired = false;
                    }
                    self.refresh_dirty();
                    // The status row shows the dirty marker, path and
                    // encoding: they change with this save even when the
                    // window title does not.
                    effects.push(Effect::Repaint);
                    // The file that was written is a recent file (Save As
                    // included): persist the list before any close effect.
                    self.config.remember_document(&pending.path);
                    self.persist_recents(recents_before, &mut effects);
                    if let Some(next) = pending.next_path {
                        // A Save As chosen during the write: write there next.
                        // The document keeps its path until that succeeds.
                        self.begin_save(next, &mut effects);
                    } else {
                        // The document is the file that was actually written.
                        self.path = Some(pending.path);
                        // A Save As moves the document: relative images now
                        // resolve against the new directory. Re-measure so the
                        // reserved cells follow the new pixels.
                        self.update_saved_image_directory();
                        // A close or new document approved for save happens
                        // only once the document is clean.
                        if let Some(after) = self.after_save.take() {
                            if self.dirty {
                                // Edits arrived during the write: ask again
                                // instead of closing or replacing them.
                                let effect = match after {
                                    AfterSave::Close => Effect::ConfirmClose,
                                    AfterSave::New => Effect::ConfirmNew,
                                };
                                self.prompt(effect, &mut effects);
                            } else {
                                match after {
                                    AfterSave::Close => effects.push(Effect::Close),
                                    AfterSave::New => self.new_document(&mut effects),
                                }
                            }
                        }
                    }
                }
            }
            Event::SaveCancelled => {
                if self.pending_save.take().is_some() {
                    self.after_save = None;
                    self.prompt_generation = None;
                }
            }
            Event::SaveFailed(message) => {
                // Only the save this failure belongs to may change state; a
                // stale failure is ignored. A queued Save As path is dropped:
                // the document keeps the path whose write failed.
                if self.pending_save.take().is_some() {
                    self.after_save = None;
                    // The prompt's outcome is settled by the failure: a late
                    // duplicate answer must not start another save.
                    self.prompt_generation = None;
                    self.refresh_dirty();
                    self.error = Some(message.clone());
                    effects.push(Effect::ShowError(message));
                }
            }
            Event::OpenRequested => effects.push(Effect::OpenDialog),
            Event::OpenPath(path) => {
                if let Some(path) = path {
                    self.open_or_confirm(path, &mut effects);
                }
            }
            Event::FollowDocument(link) => self.follow_document(*link, &mut effects),
            Event::Open(path) => self.open_or_confirm(path, &mut effects),
            Event::OpenDiscarding(path) => self.load_path(&path, &mut effects),
            Event::SaveAsRequested => effects.push(Effect::SaveAsDialog),
            Event::ExportRequested => effects.push(Effect::ExportDialog),
            Event::SaveAsPath(path) => match path {
                Some(path) => match &mut self.pending_save {
                    // A write is in flight: queue the path. The document never
                    // points at a file it did not save.
                    Some(pending) => pending.next_path = Some(path),
                    None => self.begin_save(path, &mut effects),
                },
                // Cancelled: nothing changes, and a close or new document
                // waiting on the save-as is abandoned with it.
                None => {
                    self.after_save = None;
                    self.prompt_generation = None;
                }
            },
            Event::New => self.request_new(&mut effects),
            Event::NewConfirmed(choice) if self.answer_matches_document() => match choice {
                ConfirmChoice::Save => {
                    self.after_save = Some(AfterSave::New);
                    self.save(&mut effects);
                }
                ConfirmChoice::Discard => {
                    self.after_save = None;
                    self.new_document(&mut effects);
                }
                // The last answer wins: Cancel also abandons a new document
                // an earlier prompt started.
                ConfirmChoice::Cancel => self.after_save = None,
            },
            Event::NewConfirmed(_) => {}
            Event::Close => self.request_close(&mut effects),
            Event::CloseConfirmed(choice) if self.answer_matches_document() => match choice {
                ConfirmChoice::Save => {
                    self.after_save = Some(AfterSave::Close);
                    self.save(&mut effects);
                }
                ConfirmChoice::Discard => {
                    self.after_save = None;
                    effects.push(Effect::Close);
                }
                // The last answer wins: Cancel also abandons a close that an
                // earlier prompt started.
                ConfirmChoice::Cancel => self.after_save = None,
            },
            // An answer to a prompt about a document that no longer exists:
            // ignored, never applied to the current one.
            Event::CloseConfirmed(_) => {}
            Event::Quit => {
                self.flush_config_save(&mut effects);
                effects.push(Effect::Close);
            }
            Event::SettingsChanged(config) => self.apply_settings(config, &mut effects),
            Event::SettingsOpen => self.open_settings(&mut effects),
            Event::SettingsClose => self.close_settings(&mut effects),
            Event::SettingsMove(delta) => self.move_settings(delta, &mut effects),
            Event::SettingsAdjust(delta) => self.adjust_settings(delta, &mut effects),
            Event::SettingsActivate => self.activate_settings(&mut effects),
            // The list overlay's own events are routed by `modal_target`
            // before this match; these arms keep the match exhaustive.
            Event::QuickOpenRequested
            | Event::OutlineRequested
            | Event::CommandPaletteRequested
            | Event::OverlayQueryChanged(_)
            | Event::OverlayMove(_)
            | Event::OverlaySelect { .. }
            | Event::OverlayAccept
            | Event::OverlayCancel => {}
            Event::ClearRecentFiles => self.clear_recents(&mut effects),
        }
        self.report_state_changes(find_was_open, find_was_focused, effects)
    }

    /// Report the state changes every event ends with: the find strip's
    /// visibility, the title and the scrollbar metrics.
    fn report_state_changes(
        &mut self,
        find_was_open: bool,
        find_was_focused: bool,
        mut effects: Vec<Effect>,
    ) -> Vec<Effect> {
        // Cancel on a focus transfer. A settings change, resize or repaint
        // with unchanged focus must keep an existing preedit intact.
        if !find_was_focused && self.find_focused() && self.state.composition().is_some() {
            self.state.cancel_composition();
            self.dropped_composition = true;
            effects.push(Effect::Repaint);
        }
        if self.find_composition.as_ref().is_some_and(|(field, _)| {
            !self.find_focused()
                || self.find_field() != Some(*field)
                || self.modal_open()
                || !self.focused
        }) {
            self.find_composition = None;
            self.dropped_composition = true;
            effects.push(Effect::Repaint);
        }
        if (!self.picker_open() || self.sheet.is_some() || !self.focused)
            && self.drop_picker_input()
        {
            effects.push(Effect::Repaint);
        }
        // The find strip follows whether the bar is open, whoever opened or
        // closed it (an event, Escape, or opening another document).
        if find_was_open != self.find.is_some() {
            effects.push(Effect::SetFindStrip(self.find.is_some()));
        }
        // The title and the scrollbar describe the state right now, and the
        // effects after them can re-enter the app (a save confirmation, a
        // prompt answer) and produce newer ones. Applied first, they can never
        // overwrite those: a nested New reset used to be followed by the outer
        // event's pre-reset scrollbar metrics.
        let mut leading = Vec::new();
        let title = self.title();
        if title != self.reported_title {
            self.reported_title = title.clone();
            leading.push(Effect::SetTitle(title));
        }
        // The scrollbar follows the document height, the viewport and the
        // scroll offset; report only changes so a keystroke does not repaint
        // the chrome.
        let metrics = self.scroll_metrics();
        if self.reported_scroll != Some(metrics) {
            self.reported_scroll = Some(metrics);
            leading.push(Effect::SetScrollInfo(metrics));
        }
        leading.append(&mut effects);
        leading
    }

    /// Apply a settings change: palette, metrics (only for metric-owned
    /// settings) and config, then save it immediately.
    ///
    /// Normalization warnings are surfaced, not dropped. Nothing is committed
    /// when the metrics must be rebuilt and cannot be: the app keeps the old
    /// settings instead of saving a config it does not measure with. A
    /// palette-only change (theme) never touches the metrics, so a backend
    /// that cannot rebuild them cannot block it; a readable-width change is
    /// layout-affecting but not metric-owned - it re-wraps through the view
    /// without rebuilding metrics.
    fn apply_settings(&mut self, config: Config, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        self.apply_settings_with(
            config,
            SaveTiming::Immediate,
            ReadOnlyWarning::Always,
            effects,
        );
    }

    /// [`App::apply_settings`] with an explicit save timing and read-only
    /// warning policy (the sheet coalesces saves and warns once).
    fn apply_settings_with(
        &mut self,
        config: Config,
        timing: SaveTiming,
        read_only_warning: ReadOnlyWarning,
        effects: &mut Vec<Effect>,
    ) where
        M: ConfigMetrics,
    {
        let (mut config, warnings) = config.normalized();
        // The event comes from this build: what it applies is this schema.
        config.version = CONFIG_VERSION;
        if let Some(message) = warning_message(&warnings) {
            effects.push(Effect::ShowWarning(message));
        }
        if config == self.config {
            // Unchanged settings still repair a palette that drifted from the
            // theme invariant (an installed custom palette under a built-in
            // theme, a stale fallback): the sheet label and the paint must
            // agree even when nothing else changes.
            if self.sync_palette(
                Palette::resolve(&config, self.system_palette, self.custom_palette),
                effects,
            ) {
                effects.push(Effect::Repaint);
            }
            return;
        }
        // Only the metric-owned settings rebuild metrics: a theme change is
        // pure app state and must not be blocked by a backend that cannot
        // rebuild them. Readable width is not metric-owned either, but it is
        // layout-affecting: it changes the content inset and the wrap width.
        let metrics_changed = config.font_size != self.config.font_size
            || config.tab_width != self.config.tab_width
            || config.font_family != self.config.font_family
            || config.font_design != self.config.font_design;
        let readable_changed = config.readable_width != self.config.readable_width;
        let metrics = if metrics_changed {
            let Some(metrics) = self.state.metrics().with_config(&config) else {
                effects.push(Effect::ShowWarning(
                    "The text metrics could not be rebuilt; settings were not applied.".to_string(),
                ));
                return;
            };
            Some(metrics)
        } else {
            None
        };
        if metrics.is_some() || readable_changed {
            // Images scale to the readable column this reconfigure lays out at.
            if let Some(images) = &self.image_store {
                let width = self.state.width();
                let inset = metrics
                    .as_ref()
                    .unwrap_or_else(|| self.state.metrics())
                    .document_inset(width, self.readable_width_px(config.readable_width));
                images.set_max_width(kern_layout::content_width(width, inset));
            }
            // One layout: the new metrics and the new inset are staged before
            // the single sync, so a change touching both does not re-wrap
            // twice.
            let start = self.latency_start();
            self.state
                .reconfigure(metrics, self.readable_width_px(config.readable_width));
            self.latency_record("reconfigure", Phase::Layout, start);
        }
        if metrics_changed {
            // The status row and find strip are measured in line heights:
            // re-apply the editor viewport for the new metrics (the
            // reconfigure above did not touch the viewport height).
            self.state
                .apply(Command::SetViewportHeight(self.editor_viewport_height()));
        }
        // A host palette takes priority over an imported Custom theme.
        self.sync_palette(
            Palette::resolve(&config, self.system_palette, self.custom_palette),
            effects,
        );
        if let Some(images) = &self.image_store {
            if images.configure_diagrams(&config, self.palette) {
                self.state
                    .refresh_widgets(|widget| matches!(widget, WidgetKind::Mermaid { .. }));
            }
            if self.config.remote_images != config.remote_images {
                images.set_remote_loading(config.remote_images);
                self.state.refresh_widgets(crate::image::is_web_widget);
            }
        }
        let search_changed = config.document_options() != self.config.document_options()
            || config.source_mode != self.config.source_mode;
        self.state.set_document_options(config.document_options());
        if config.source_mode != self.config.source_mode {
            self.state.set_source_mode(config.source_mode);
        }
        self.state.set_reveal_syntax(config.reveal_syntax);
        self.config = config;
        if self.desktop && search_changed {
            self.refresh_find();
        }
        effects.push(Effect::Repaint);
        if self.config_read_only {
            let show = match read_only_warning {
                ReadOnlyWarning::Always => true,
                ReadOnlyWarning::OncePerSheet => self
                    .sheet
                    .as_mut()
                    .is_some_and(SettingsSheet::take_read_only_warning),
            };
            if show {
                effects.push(Effect::ShowWarning(
                    "The settings file was written by a newer Kern and is read-only; \
                     this change will not be saved."
                        .to_string(),
                ));
            }
        } else {
            match timing {
                SaveTiming::Immediate => {
                    // A coalesced save from an earlier sheet change is now
                    // obsolete: this one carries the newest config.
                    self.pending_config_save = None;
                    effects.push(Effect::SaveConfig(self.config.clone()));
                }
                SaveTiming::OnSheetClose => {
                    self.pending_config_save = Some(self.config.clone());
                }
            }
        }
    }

    /// Open `path`, asking first when the document is dirty.
    fn open_or_confirm(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        if self.dirty {
            effects.push(Effect::ConfirmDiscard(Discard::Open(path)));
        } else {
            self.load_path(&path, effects);
        }
    }

    /// Open `path` through the app, reporting success or failure.
    fn load_path(&mut self, path: &Path, effects: &mut Vec<Effect>) {
        let recents_before = self.config.recent_files.clone();
        match self.open_path(path) {
            // The title effect comes from the reconciliation in `handle`.
            Ok(()) => {
                effects.push(Effect::Repaint);
                // The open recorded the file as recent: persist it now.
                self.persist_recents(recents_before, effects);
            }
            Err(error) => self.open_failed(path, error, effects),
        }
    }

    fn open_failed(&mut self, path: &Path, error: std::io::Error, effects: &mut Vec<Effect>) {
        let message = format!("Could not open {}: {error}", path.display());
        self.error = Some(message.clone());
        effects.push(Effect::ShowError(message));
    }

    /// Run one shell shortcut action.
    ///
    /// The one mapping from the key table's vocabulary ([`ShellAction`]) to
    /// app behavior: [`handle_key`](Self::handle_key) runs every shortcut
    /// through it, the find bar, the overlay and the sheet reuse it for the
    /// actions they do not swallow, and
    /// [`run_command`](Self::run_command) delegates the palette actions both
    /// vocabularies share - so a shortcut and its palette row cannot drift.
    fn run_shell_action(&mut self, action: ShellAction, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        match action {
            ShellAction::EditLink | ShellAction::InsertImage => {
                self.begin_link(action == ShellAction::InsertImage, effects);
            }
            ShellAction::ChooseFont => effects.push(Effect::ChooseFont),
            ShellAction::ZoomIn | ShellAction::ZoomOut | ShellAction::ResetZoom => {
                let mut config = self.config.clone();
                if action == ShellAction::ResetZoom {
                    config.font_size = crate::config::DEFAULT_FONT_SIZE;
                } else {
                    let delta = if action == ShellAction::ZoomIn { 1 } else { -1 };
                    settings_sheet::adjust(
                        &mut config,
                        settings_sheet::SettingsRow::FontSize,
                        delta,
                    );
                }
                self.apply_settings(config, effects);
            }
            ShellAction::New => self.request_new(effects),
            ShellAction::Save => self.save(effects),
            ShellAction::SaveAs => effects.push(Effect::SaveAsDialog),
            ShellAction::Open => effects.push(Effect::OpenDialog),
            ShellAction::Reload => {
                if let Some(path) = self.path.clone() {
                    self.open_or_confirm(path, effects);
                }
            }
            ShellAction::ToggleAutosave => {
                self.config.autosave = !self.config.autosave;
                self.disk.last_revision = None;
                self.status_message = Some(
                    if self.config.autosave {
                        "Autosave on"
                    } else {
                        "Autosave off"
                    }
                    .into(),
                );
                effects.push(Effect::Repaint);
                if self.config_read_only {
                    effects.push(Effect::ShowWarning(
                        "This version can only change autosave for the current window.".into(),
                    ));
                } else {
                    effects.push(Effect::SaveConfig(self.config.clone()));
                }
            }
            ShellAction::Copy => self.copy(CopyFlavor::Plain, effects),
            ShellAction::CopyMarkdown => self.copy(CopyFlavor::Markdown, effects),
            ShellAction::Cut => self.cut(effects),
            ShellAction::Paste => effects.push(Effect::RequestClipboard),
            ShellAction::PastePlain => effects.push(Effect::RequestPlainClipboard),
            ShellAction::Find => self.open_find(effects),
            ShellAction::Replace => self.toggle_replace(effects),
            ShellAction::Settings => self.open_settings(effects),
            ShellAction::QuickOpen => self.open_quick_open(effects),
            ShellAction::Outline => self.open_outline(effects),
            ShellAction::ToggleSidebar => {
                let mut config = self.config.clone();
                config.heading_outline = !config.heading_outline;
                self.apply_settings(config, effects);
            }
            ShellAction::ToggleSource => {
                let mut config = self.config.clone();
                config.source_mode = !self.state.index().is_source();
                if config.source_mode == self.config.source_mode {
                    // An embedding host may have switched the view directly.
                    let outcome = self.state.set_source_mode(config.source_mode);
                    self.note_outcome(outcome, effects);
                } else {
                    self.apply_settings(config, effects);
                }
            }
            ShellAction::ToggleReveal => {
                self.config.reveal_syntax = !self.config.reveal_syntax;
                let outcome = self.state.set_reveal_syntax(self.config.reveal_syntax);
                self.note_outcome(outcome, effects);
                if self.state.index().is_source() {
                    self.config.source_mode = false;
                    let outcome = self.state.set_source_mode(false);
                    self.note_outcome(outcome, effects);
                    if self.desktop {
                        self.refresh_find();
                    }
                }
                if self.config_read_only {
                    effects.push(Effect::ShowWarning("The settings file belongs to a newer Kern. This view choice applies to this window only.".into()));
                } else {
                    effects.push(Effect::SaveConfig(self.config.clone()));
                }
            }
            ShellAction::Commands => self.open_commands(effects),
        }
    }

    /// One key press: the shell's own shortcuts first, then the pure keymap.
    fn handle_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        // Escape closes the bar wherever focus is: it is the bar's cancel, not
        // an editor key.
        if self.find.is_some() && key.key == Key::Escape {
            self.close_find(effects);
            return;
        }
        if self.find_focused() {
            self.handle_find_key(key, effects);
            return;
        }
        match shell_shortcut(key) {
            Some(action) => self.run_shell_action(action, effects),
            None => {
                if let Some(command) = keymap(key) {
                    let outcome = self.apply_edit(command, "key");
                    self.note_outcome(outcome, effects);
                }
            }
        }
    }

    /// One key press while the find bar has focus.
    ///
    /// Plain characters and Backspace edit the focused field (query or
    /// replacement), Enter walks the matches (query) or replaces one
    /// (replacement), Tab switches fields, Alt+R replaces one, Alt+A replaces
    /// all, Escape closes the strip. File shortcuts still
    /// work; every other key is swallowed so it cannot edit the document
    /// behind the bar.
    fn handle_find_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        match shell_shortcut(key) {
            // Copy/cut must not affect a selection behind the bar. Paste
            // follows the focused field, including the native menu route.
            Some(ShellAction::Copy | ShellAction::CopyMarkdown | ShellAction::Cut) => return,
            Some(action) => {
                self.run_shell_action(action, effects);
                return;
            }
            None => {}
        }
        match key.key {
            Key::Escape => self.close_find(effects),
            Key::Enter if key.modifiers.shift => self.find_step(false, effects),
            Key::Enter if self.find_field() == Some(FindField::Replace) => {
                self.replace_one(effects)
            }
            Key::Enter => self.find_step(true, effects),
            Key::Tab => self.cycle_find_field(effects),
            Key::Backspace if key.modifiers.ctrl && !key.modifiers.alt => {
                self.pop_find_word(effects);
            }
            Key::Backspace if !key.modifiers.ctrl && !key.modifiers.alt => {
                self.pop_find_field(effects);
            }
            Key::Backspace => {}
            // Alt without Ctrl is the chord; Ctrl+Alt is AltGr text and falls
            // through to the character branch.
            Key::Char('r' | 'R') if key.modifiers.alt && !key.modifiers.ctrl => {
                self.replace_one(effects)
            }
            Key::Char('a' | 'A') if key.modifiers.alt && !key.modifiers.ctrl => {
                self.replace_all(effects)
            }
            Key::Char(ch) => {
                let alt_gr = key.modifiers.ctrl && key.modifiers.alt;
                let plain = !key.modifiers.ctrl && !key.modifiers.alt;
                if !ch.is_control() && (plain || alt_gr) {
                    self.append_find_text(&ch.to_string(), effects);
                }
            }
            _ => {}
        }
    }

    /// One editor command, timed as an `edit` row when the log is enabled.
    fn apply_edit(&mut self, command: Command, event: &'static str) -> EditOutcome {
        let start = self.latency_start();
        let outcome = self.state.apply(command);
        self.latency_record(event, Phase::Edit, start);
        outcome
    }

    /// One explicit layout sync, timed as a `layout` row when the log is
    /// enabled.
    fn apply_layout(&mut self, command: Command, event: &'static str) -> EditOutcome {
        let start = self.latency_start();
        let outcome = self.state.apply(command);
        self.latency_record(event, Phase::Layout, start);
        outcome
    }

    /// Re-derive the dirty flag after a document change and request a repaint
    /// when anything moved.
    fn note_outcome(&mut self, outcome: EditOutcome, effects: &mut Vec<Effect>) {
        if outcome.format_unavailable {
            self.edit_notice = Some((FORMAT_NOTICE, 4));
        } else if outcome.list_indent_unavailable {
            self.edit_notice = Some((LIST_NOTICE, 4));
        } else if outcome.document_changed || outcome.selection_changed {
            self.edit_notice = None;
        }
        if outcome.document_changed {
            // The document moved on: a transient status message (a refused
            // link) describes the old state.
            self.status_message = None;
            self.refresh_dirty();
            self.refresh_find();
        }
        if outcome.needs_repaint() {
            effects.push(Effect::Repaint);
        }
    }

    fn accessible(&mut self, action: AccessibleAction, effects: &mut Vec<Effect>) {
        match action {
            AccessibleAction::Select(range) => {
                if let Some(find) = self.find.as_mut() {
                    find.focused = false;
                    find.last_replacement = None;
                }
                if range.is_empty() {
                    self.state.set_caret(Caret::after(range.start));
                } else {
                    self.state
                        .set_selection_ends(Caret::before(range.start), Caret::after(range.end));
                }
                effects.push(Effect::Repaint);
            }
            AccessibleAction::Scroll { range, top } => {
                self.state.scroll_range_into_view(range, top);
                effects.push(Effect::Repaint);
            }
            AccessibleAction::ToggleTask(offset) => {
                let outcome = self.apply_edit(Command::ToggleTask(offset), "task");
                self.note_outcome(outcome, effects);
            }
            AccessibleAction::SetValue(value) => {
                let text = normalize_input(value);
                let range = 0..self.state.index().text_buffer().len_bytes();
                let outcome =
                    self.apply_edit(Command::ReplaceRange { range, text }, "uia_set_value");
                self.note_outcome(outcome, effects);
            }
        }
    }

    /// One IME composition transition.
    ///
    /// The provisional string lives in the view and never enters the document;
    /// only a commit inserts text, once, over the range anchored when the
    /// composition started (so a selection made before it is replaced even if
    /// the selection moved since).
    fn handle_composition(&mut self, event: CompositionEvent, effects: &mut Vec<Effect>) {
        // A result can be followed immediately by another preedit from the
        // same IME session. Only End (Cancel) or a fresh Start resets ownership.
        if self.dropped_composition {
            match &event {
                CompositionEvent::Start => self.dropped_composition = false,
                _ => {
                    if matches!(event, CompositionEvent::Cancel) {
                        self.dropped_composition = false;
                        effects.push(Effect::Repaint);
                    }
                    // The old result is a cancellation for the document.
                    // Keep its command trace empty even after a later edit.
                    if !self.picker_open() && !self.find_focused() {
                        let outcome = self.state.cancel_composition();
                        self.note_outcome(outcome, effects);
                    }
                    return;
                }
            }
        }
        if self.picker_open() {
            self.picker_composition(event, effects);
            return;
        }
        if self.find_focused() {
            let field = self.find_field().expect("a focused bar has a field");
            match event {
                CompositionEvent::Start => self.find_composition = Some((field, String::new())),
                CompositionEvent::Update(text) => self.find_composition = Some((field, text)),
                CompositionEvent::Commit(text) => {
                    self.find_composition = None;
                    self.append_find_text(&text, effects);
                }
                CompositionEvent::Cancel => self.find_composition = None,
            }
            effects.push(Effect::Repaint);
            return;
        }
        let outcome = match event {
            CompositionEvent::Start => {
                let range = self.state.selection().range();
                self.state.set_composition(Some(Composition {
                    range,
                    text: String::new(),
                }))
            }
            CompositionEvent::Update(text) => {
                let text = normalize_input(text);
                if self.state.composition().is_some() {
                    self.state.update_composition(&text)
                } else {
                    // No start message (some IMEs skip it): begin at the
                    // selection with this first string.
                    let range = self.state.selection().range();
                    self.state
                        .set_composition(Some(Composition { range, text }))
                }
            }
            CompositionEvent::Commit(text) => {
                let text = normalize_input(text);
                if self.state.composition().is_some() {
                    let start = self.latency_start();
                    let outcome = self.state.commit_composition_with(&text);
                    self.latency_record("composition", Phase::Edit, start);
                    outcome
                } else {
                    // A missing or empty result cannot replace a selection.
                    if text.is_empty() {
                        return;
                    }
                    self.apply_edit(Command::InsertPaste(text), "composition")
                }
            }
            CompositionEvent::Cancel => self.state.cancel_composition(),
        };
        self.note_outcome(outcome, effects);
    }

    // -- mouse, clipboard, focus and scrollbar ------------------------------

    /// One mouse event: a click places the caret (Shift extends from the
    /// anchor), a drag extends from the press, a double click selects a word
    /// and a triple click a line.
    fn handle_mouse(&mut self, mouse: MouseEvent, effects: &mut Vec<Effect>) {
        if !matches!(mouse.kind, MouseKind::Drag | MouseKind::Up) {
            self.drag_anchor = None;
            if mouse.kind != MouseKind::Down || !mouse.modifiers.shift {
                self.selected_unit = None;
            }
        }
        if self.table_mouse(mouse, effects) {
            return;
        }
        // Bottom chrome owns its bands, top to bottom: the find strip (when
        // open) and the status row. A click there never reaches the document -
        // hit testing clamps any y to the nearest line, so without this guard a
        // status-row click edits the document and Ctrl+click can open the last
        // line's link. A drag is not a click: dragging into chrome is dragging
        // past the viewport, which the drag arm already turns into scrolling.
        let find = self.find_rect();
        if mouse.kind != MouseKind::Drag {
            if let Some(rect) = find {
                if mouse.y >= rect.y && mouse.y < rect.y + rect.height {
                    let line_height = self.find_row_height();
                    let second_row = mouse.y >= rect.y + line_height + FIND_STRIP_PADDING / 2.0;
                    if let Some(find) = &mut self.find {
                        find.focused = true;
                        find.field = if find.replace_visible && second_row {
                            FindField::Replace
                        } else {
                            FindField::Query
                        };
                    }
                    if mouse.kind == MouseKind::Up {
                        self.drag_anchor = None;
                    }
                    effects.push(Effect::Repaint);
                    return;
                }
            }
            let status = self.status_rect();
            if mouse.y >= status.y {
                // The status row is informational: no caret, no link, no
                // focus.
                if mouse.kind == MouseKind::Up {
                    self.drag_anchor = None;
                }
                return;
            }
        }
        if find.is_some() && matches!(mouse.kind, MouseKind::Down | MouseKind::Context) {
            // A click in the editor moves focus back to it; the bar stays
            // open and Ctrl+F focuses it again.
            if let Some(find) = &mut self.find {
                find.focused = false;
                find.last_replacement = None;
            }
        }
        match mouse.kind {
            MouseKind::Down => {
                if mouse.modifiers == Modifiers::NONE {
                    if let Some(action) = self.block_action_at(mouse.x, mouse.y) {
                        self.drag_anchor = None;
                        match action {
                            BlockAction::ToggleTask(offset) => {
                                let outcome = self.apply_edit(Command::ToggleTask(offset), "task");
                                self.note_outcome(outcome, effects);
                            }
                            BlockAction::CopyCode(target) => self.copy_code(target, effects),
                        }
                        return;
                    }
                }
                if mouse.modifiers.shift && self.extend_unit(mouse.x, mouse.y) {
                    effects.push(Effect::Repaint);
                    return;
                }
                let caret = self.caret_at(mouse.x, mouse.y);
                if link_click_opens(mouse.modifiers) {
                    if let Some(link) = self.link_at_point(mouse.x, mouse.y) {
                        // Ctrl+click on a link opens it instead of moving the
                        // caret (the host took capture on the press; the
                        // button-up releases it). A drag that follows still
                        // selects from here.
                        self.drag_anchor = Some(caret);
                        self.open_link(&link, effects);
                        return;
                    }
                }
                if mouse.modifiers.shift {
                    let anchor = if self.state.selection().is_collapsed() {
                        self.state.caret()
                    } else {
                        self.state.selection().anchor
                    };
                    self.state.set_selection(Selection::new(anchor, caret));
                    self.drag_anchor = Some(anchor);
                } else {
                    self.state.set_caret(caret);
                    self.drag_anchor = Some(caret);
                }
                effects.push(Effect::Repaint);
            }
            MouseKind::Context => {
                self.drag_anchor = None;
                let target = self.caret_at(mouse.x, mouse.y);
                let range = self.state.selection().range();
                if range.is_empty() || target.offset < range.start || target.offset > range.end {
                    self.state.set_caret(target);
                }
                effects.push(Effect::Repaint);
            }
            MouseKind::Drag => {
                let Some(anchor) = self.drag_anchor else {
                    return;
                };
                // A drag past the viewport scrolls by the overshoot so the
                // selection can reach content the pointer cannot touch.
                let height = self.state.viewport_height();
                let overshoot = if mouse.y < 0.0 {
                    mouse.y
                } else if mouse.y > height {
                    mouse.y - height
                } else {
                    0.0
                };
                if overshoot != 0.0 {
                    // Limit each step so moving the pointer far past the
                    // window cannot skip an entire page of text.
                    let limit = (height / 3.).max(1.);
                    self.state
                        .apply(Command::Scroll(overshoot.clamp(-limit, limit)));
                }
                let y = mouse.y.clamp(0.0, height.max(0.0));
                if !self.extend_unit(mouse.x, y) {
                    let head = self.caret_at(mouse.x, y);
                    self.state.set_selection(Selection::new(anchor, head));
                }
                effects.push(Effect::Repaint);
            }
            MouseKind::Up => self.drag_anchor = None,
            MouseKind::DoubleClick | MouseKind::TripleClick => {
                let unit = if mouse.kind == MouseKind::DoubleClick {
                    mouse::Unit::Word
                } else {
                    mouse::Unit::Line
                };
                self.select_unit(unit, mouse.x, mouse.y);
                effects.push(Effect::Repaint);
            }
        }
    }

    /// The source offset nearest to a client point, in layout coordinates.
    fn offset_at(&self, x: f32, y: f32) -> Option<usize> {
        let Some(y) = self.state.layout_y(y + self.state.scroll()) else {
            return self.state.blank_offset_at(y + self.state.scroll());
        };
        let point = Point::new(x, y);
        self.state
            .layout()
            .offset_at_point_with(point, Affinity::Before)
    }

    /// [`offset_at`](Self::offset_at), exposed for callers that need the raw
    /// hit offset without the link geometry rules.
    pub fn source_offset_at(&self, x: f32, y: f32) -> Option<usize> {
        self.offset_at(x, y)
    }

    /// Test the same painted controls for cursor feedback and mouse presses.
    fn block_action_at(&self, x: f32, y: f32) -> Option<BlockAction> {
        if !self.state.metrics().document_layout() {
            return None;
        }
        let layout = self.state.layout();
        let line = layout.line(layout.line_at_y(self.state.layout_y(y + self.state.scroll())?)?)?;
        // A checkbox sits in the margin. Only a code header can be
        // clickable to the right of a line's text origin.
        if x >= line.x
            && !matches!(
                self.state.index().blocks()[line.block].semantic_leaf(),
                BlockKind::FencedCode | BlockKind::IndentedCode
            )
        {
            return None;
        }
        let inside = |rect: kern_view::Rect| {
            (rect.x..rect.right()).contains(&x) && (rect.y..rect.bottom()).contains(&y)
        };
        let mut marker_start = line.x;
        let whole_marker = self.config.checkbox_hit_target == crate::CheckboxHitTarget::Marker;
        self.block_markers(&line, self.state.line_y(line.y) - self.state.scroll())
            .into_iter()
            .find_map(|marker| match marker {
                BlockPaint::List { label, right } if whole_marker => {
                    marker_start = right - self.state.metrics().run_advance(&label);
                    None
                }
                BlockPaint::Task { rect, offset, .. }
                    if inside(rect)
                        || (whole_marker && (marker_start.min(rect.x)..line.x).contains(&x)) =>
                {
                    Some(BlockAction::ToggleTask(offset))
                }
                BlockPaint::CodeHeader { copy, .. } if inside(copy) => {
                    self.code_target(line.block).map(BlockAction::CopyCode)
                }
                _ => None,
            })
    }

    /// Whether this client point warrants the native hand cursor.
    pub fn has_action_at_point(&self, x: f32, y: f32) -> bool {
        !self.modal_open()
            && (0.0..self.state.width()).contains(&x)
            && (0.0..self.state.viewport_height()).contains(&y)
            && (self.block_action_at(x, y).is_some() || self.link_at_point(x, y).is_some())
    }

    /// The link under a client point, if the point is really on it.
    ///
    /// Unlike a bare hit test this rejects a point outside the painted line
    /// box (a gap between blocks, the empty area below the text) and outside
    /// the line's horizontal extent: the layout clamps both, which would
    /// otherwise resolve the nearest link from anywhere in the window.
    ///
    /// A widget is one object over its whole painted span: the line segment
    /// under the pointer decides, so both halves of an image target the image
    /// (and not just the half that happens to resolve its source range).
    pub fn link_at_point(&self, x: f32, y: f32) -> Option<LinkInfo> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let point = Point::new(x, self.state.layout_y(y + self.state.scroll())?);
        let layout = self.state.layout();
        let line_index = layout.line_at_y(point.y)?;
        let line = layout.line(line_index)?;
        if point.y < line.y || point.y >= line.y + line.height {
            return None;
        }
        if point.x < line.x
            || point.x > line.x + line.width
            || layout
                .table_viewport(line.block)
                .is_some_and(|v| point.x < v.left || point.x >= v.right())
        {
            return None;
        }
        if let Some(mut cells) = layout.cell_lines(line_index) {
            let cell = cells.find(|c| {
                point.x >= c.line.x
                    && point.x < c.line.x + c.line.width
                    && point.y >= c.line.y
                    && point.y < c.line.bottom()
            })?;
            let local = point.x - cell.line.x;
            let segment = cell
                .stops
                .segment_iter()
                .find(|s| s.x <= local && local < s.x + s.advance)?;
            return self.state.link_at(segment.source.start);
        }
        let local_x = point.x - line.x;
        if let Some(stops) = layout.line_stops(line_index) {
            let segment = stops.segment_iter().find(|segment| {
                segment.advance > 0.0
                    && segment.x <= local_x
                    && local_x <= segment.x + segment.advance
            });
            if let Some(segment) = segment {
                if let Some(map) = layout.block_display_map(line.block) {
                    if let Some(entry) = map.entry_at_source(segment.source.start) {
                        if matches!(map.entries()[entry].kind, DisplayKind::Widget { .. }) {
                            return self.state.link_at(segment.source.start);
                        }
                    }
                }
            }
        }
        let offset = layout.offset_at_point_with(point, Affinity::Before)?;
        self.state.link_at(offset)
    }

    fn jump_to_heading(&mut self, target: usize) {
        let text = self.state.index().text_buffer();
        if target > text.len_bytes() || text.char_to_byte(text.byte_to_char(target)) != target {
            return;
        }
        self.status_message = None;
        self.drag_anchor = None;
        self.state.set_caret(if target == 0 {
            Caret::before(0)
        } else {
            Caret::after(target)
        });
        if let Some(rect) = self.state.caret_rect() {
            self.state
                .scroll_to(rect.y - self.state.metrics().line_height());
        }
    }

    /// Open a resolved link, or refuse its destination with a status message.
    fn open_link(&mut self, link: &LinkInfo, effects: &mut Vec<Effect>) {
        let url = open_url_for(link);
        if let Some(fragment) = url.strip_prefix('#') {
            self.follow_heading(fragment, effects);
            return;
        }
        let url = if self.desktop {
            match navigation::destination(self.path(), url) {
                Ok(navigation::Target::Document(link)) => {
                    if self.status_message.take().is_some() {
                        effects.push(Effect::Repaint);
                    }
                    effects.push(Effect::FollowDocument(link));
                    return;
                }
                Ok(navigation::Target::External(address)) => address,
                Err(message) => {
                    self.status_message = Some(message);
                    effects.push(Effect::Repaint);
                    return;
                }
            }
        } else {
            url
        };
        let policy = link_policy(&url);
        if let Some(message) = refusal_message(&url, policy) {
            self.status_message = Some(message);
            effects.push(Effect::Repaint);
        } else {
            // A refusal message from an earlier click is stale now.
            if self.status_message.take().is_some() {
                effects.push(Effect::Repaint);
            }
            effects.push(Effect::OpenUrl(url));
        }
    }

    /// The Ctrl+click link gesture on a source offset ([`Event::LinkClick`]):
    /// resolve the link there and open it.
    ///
    /// Without the link modifier nothing happens - a plain click is a caret
    /// placement, handled by [`Event::Mouse`]. A modifier-bearing click that
    /// is not on a link is ignored too.
    fn link_click(&mut self, offset: usize, modifiers: Modifiers, effects: &mut Vec<Effect>) {
        if !link_click_opens(modifiers) {
            return;
        }
        if let Some(link) = self.state.link_at(offset) {
            self.open_link(&link, effects);
        }
    }

    /// The caret nearest to a client point (or the current caret when the
    /// layout has no lines).
    ///
    /// At a soft-wrap boundary the hit offset is the start of the clicked
    /// line, where [`Affinity::Before`] would paint the caret at the end of
    /// the previous line: the affinity is flipped to `After` exactly there
    /// (F-TR-002).
    fn caret_at(&self, x: f32, y: f32) -> kern_view::Caret {
        let Some(y) = self.state.layout_y(y + self.state.scroll()) else {
            return self
                .state
                .blank_offset_at(y + self.state.scroll())
                .map(Caret::before)
                .unwrap_or(self.state.caret());
        };
        let point = Point::new(x, y);
        let layout = self.state.layout();
        let Some(offset) = layout.offset_at_point_with(point, Affinity::Before) else {
            return self.state.caret();
        };
        let row = layout.line_at_y(point.y);
        if let Some(caret) = row.and_then(|r| self.state.directional_hit(r, offset, point)) {
            return caret;
        }
        if let Some(row) =
            row.filter(|&row| layout.cell_at(row, offset, Affinity::Before).is_some())
        {
            return self.state.caret_in_cell(row, offset, point.y);
        }
        let at_line_start = row
            .and_then(|index| layout.line(index))
            // After selects the lower side of a soft wrap. On a collapsed
            // block marker it instead jumps over the whole hidden line
            // (including its LF), preventing a click from revealing it.
            .is_some_and(|line| {
                line.source.start == offset && offset > 0 && !line.content_display.is_empty()
            });
        kern_view::Caret::new(
            offset,
            if at_line_start {
                Affinity::After
            } else {
                Affinity::Before
            },
        )
    }

    /// Source start of the visual line under a client point: the unit a
    /// triple click selects. Falls back to the hit-tested offset.
    fn line_start_at(&self, x: f32, y: f32) -> usize {
        let Some(document_y) = self.state.layout_y(y + self.state.scroll()) else {
            return self
                .state
                .blank_offset_at(y + self.state.scroll())
                .unwrap_or(self.state.caret().offset);
        };
        let layout = self.state.layout();
        layout
            .line_at_y(document_y)
            .and_then(|line| layout.line(line))
            .map(|line| line.source.start)
            .or_else(|| self.offset_at(x, y))
            .unwrap_or(0)
    }

    /// Put the selection's plain text on the clipboard.
    ///
    /// A collapsed selection or an empty payload (a selection of only hidden
    /// source) is a no-op: it must never wipe the clipboard (F-AR-007).
    fn copy(&mut self, flavor: CopyFlavor, effects: &mut Vec<Effect>) {
        if self.desktop {
            effects.extend(self.desktop_copy(flavor));
            return;
        }
        let payload = self.state.copy_text(flavor);
        if payload.is_empty() {
            return;
        }
        effects.push(Effect::SetClipboard(payload));
    }

    fn cut_target(&self) -> CutTarget {
        CutTarget {
            generation: self.generation,
            revision: self.state.index().revision(),
            selection: self.state.selection(),
        }
    }

    /// Defer deletion until the host confirms clipboard ownership.
    ///
    /// Like [`copy`](Self::copy), an empty payload claims no copy; the
    /// selection is still deleted because Cut was an explicit delete request.
    fn cut(&mut self, effects: &mut Vec<Effect>) {
        if self.state.selection().is_collapsed() {
            return;
        }
        if self.desktop && !self.state.index().is_source() {
            if let Some(effect) = self.rendered_clipboard(Some(self.cut_target())) {
                effects.push(effect);
            } else {
                self.delete_cut(effects);
            }
            return;
        }
        let payload = self.state.copy_text(CopyFlavor::Plain);
        if payload.is_empty() {
            self.delete_cut(effects);
        } else {
            effects.push(Effect::CutToClipboard {
                text: payload,
                target: self.cut_target(),
            });
        }
    }

    fn delete_cut(&mut self, effects: &mut Vec<Effect>) {
        let outcome = self.apply_edit(Command::DeleteSelection, "cut");
        self.note_outcome(outcome, effects);
    }

    /// Insert pasted text, normalized to the buffer's LF line endings, as its
    /// own undo step.
    fn handle_clipboard(&mut self, text: Option<String>, effects: &mut Vec<Effect>) {
        let Some(text) = text else {
            return;
        };
        if self.find_focused() {
            self.append_find_text(&text, effects);
            return;
        }
        let outcome = self.apply_edit(Command::InsertPaste(normalize_input(text)), "paste");
        self.note_outcome(outcome, effects);
    }

    // -- find bar ----------------------------------------------------------

    /// Open the find bar (or refocus it), shrinking the editor viewport by the
    /// strip height. The selection at this moment is kept for Escape.
    fn open_find(&mut self, effects: &mut Vec<Effect>) {
        self.open_find_with(false, effects);
    }

    /// Open the find bar, optionally with the replacement row shown.
    fn open_find_with(&mut self, replace_visible: bool, effects: &mut Vec<Effect>) {
        self.focus_search(replace_visible, true, effects);
    }

    /// F3 is anchored at the end of the current selection. Shift+F3
    /// searches backward from its start, even after a reverse drag.
    fn find_command(&mut self, command: crate::desktop::FindCommand, effects: &mut Vec<Effect>) {
        use crate::desktop::FindCommand::*;
        let next = matches!(command, Next | NextSelection);
        let selection = self.state.selection().range();
        let selected = matches!(command, NextSelection | PreviousSelection);
        let empty_query = self
            .find
            .as_ref()
            .map_or_else(|| self.last_query.is_empty(), |f| f.query().is_empty());
        let already_searching = self.find.as_ref().is_some_and(FindBar::searching);
        self.focus_search(false, selected || empty_query, effects);
        let Some(find) = &mut self.find else {
            return;
        };
        if let Some(pending) = &mut find.pending {
            let anchor = if next { selection.end } else { selection.start };
            let target = search::Target::From {
                anchor,
                forward: next,
            };
            if already_searching
                && !selected
                && matches!(pending.target, search::Target::From { .. })
            {
                pending.steps = pending.steps.saturating_add(if next { 1 } else { -1 });
            } else {
                pending.target = target;
                pending.steps = 0;
            }
            return;
        }
        find.status = None;
        find.last_replacement = None;
        find.anchor_pending = false;
        // Two visible operands can share one Markdown command. Step
        // by rank while the selected hit is still current, and re-anchor
        // at the user's selection after an independent caret movement.
        let hit = if !selected && find.state.active_range().as_ref() == Some(&selection) {
            if next {
                find.state.next()
            } else {
                find.state.prev()
            }
        } else if next {
            find.state.next_from(selection.end)
        } else {
            find.state.prev_from(selection.start)
        };
        if let Some(hit) = hit {
            self.select_source_range(hit);
            effects.push(Effect::Repaint);
        }
    }

    fn focus_search(
        &mut self,
        replace_visible: bool,
        use_selection: bool,
        effects: &mut Vec<Effect>,
    ) {
        let mut query = std::mem::take(&mut self.last_query);
        if use_selection && !self.state.selection().range().is_empty() {
            query = if self.desktop {
                self.state.selected_display_text()
            } else {
                self.state.selected_source()
            };
        }
        self.present_search(replace_visible, effects);
        if !query.is_empty() && self.find.as_ref().is_some_and(|f| f.query() != query) {
            self.set_find_query(query, effects);
        }
        if let Some(find) = &mut self.find {
            find.query_selected = find.field == FindField::Query && !find.query().is_empty();
        }
    }

    fn present_search(&mut self, replace_visible: bool, effects: &mut Vec<Effect>) {
        if self.find.is_some() {
            self.find_focus_with(replace_visible, effects);
            return;
        }
        self.find = Some(FindBar {
            // An empty query matches nothing, so the document is not
            // materialized just to open the bar.
            pending: None,
            state: FindState::new(FindQuery::smart_case(""), "", DEFAULT_MATCH_CAP),
            restore_on_close: (!self.desktop)
                .then(|| (self.state.index().revision(), self.state.selection())),
            reveal_match: false,
            focused: true,
            field: if replace_visible {
                FindField::Replace
            } else {
                FindField::Query
            },
            query_selected: false,
            replace: String::new(),
            replace_visible,
            status: None,
            last_replacement: None,
            haystack: Arc::new(SearchDocument::plain(TextBuffer::new())),
            haystack_stale: true,
            anchor_pending: true,
        });
        // The strip takes its height from the editor viewport.
        self.resize_find_strip(effects);
        effects.push(Effect::Repaint);
    }

    /// Focus the bar (and the replacement row when `show_replace`), adjusting
    /// the editor viewport when the row appears.
    fn find_focus_with(&mut self, show_replace: bool, effects: &mut Vec<Effect>) {
        let Some(find) = &mut self.find else {
            return;
        };
        find.focused = true;
        if show_replace {
            find.field = FindField::Replace;
            if !find.replace_visible {
                find.replace_visible = true;
                self.resize_find_strip(effects);
            }
        } else {
            find.field = FindField::Query;
        }
        effects.push(Effect::Repaint);
    }

    /// Show or hide the replacement row (Ctrl+H), focusing it when shown.
    fn toggle_replace(&mut self, effects: &mut Vec<Effect>) {
        if self.find.is_none() {
            self.open_find_with(true, effects);
            return;
        }
        let Some(find) = &mut self.find else {
            return;
        };
        find.focused = true;
        find.replace_visible = !find.replace_visible;
        find.field = if find.replace_visible {
            FindField::Replace
        } else {
            FindField::Query
        };
        self.resize_find_strip(effects);
        effects.push(Effect::Repaint);
    }

    /// Show the replacement row and focus it (the palette's Replace command).
    ///
    /// Unlike Ctrl+H ([`toggle_replace`]) this never hides an already visible
    /// row: a command named "Replace" reads as "show replace", not as a
    /// toggle.
    fn show_replace(&mut self, effects: &mut Vec<Effect>) {
        if self.find.is_none() {
            self.open_find_with(true, effects);
        } else {
            self.find_focus_with(true, effects);
        }
    }

    /// Move typing between the query and replacement fields (Tab), showing the
    /// replacement row when it first gets focus.
    fn cycle_find_field(&mut self, effects: &mut Vec<Effect>) {
        let Some(find) = &mut self.find else {
            return;
        };
        find.focused = true;
        let was_visible = find.replace_visible;
        find.field = match find.field {
            FindField::Query => FindField::Replace,
            FindField::Replace => FindField::Query,
        };
        if find.field == FindField::Replace {
            find.replace_visible = true;
        }
        if find.replace_visible != was_visible {
            self.resize_find_strip(effects);
        }
        effects.push(Effect::Repaint);
    }

    /// Re-apply the editor viewport height for the current strip state.
    fn resize_find_strip(&mut self, effects: &mut Vec<Effect>) {
        if self.find.is_none() {
            return;
        }
        let outcome = self.apply_layout(
            Command::SetViewportHeight(self.editor_viewport_height()),
            "find_strip",
        );
        self.note_outcome(outcome, effects);
    }

    /// Return the viewport to the editor and leave the desktop match selected.
    fn close_find(&mut self, effects: &mut Vec<Effect>) {
        self.search.close();
        let Some(find) = self.find.take() else {
            return;
        };
        if find.reveal_match {
            self.state.set_reveal_syntax(self.config.reveal_syntax);
        }
        let outcome = self.apply_layout(
            Command::SetViewportHeight(self.editor_viewport_height()),
            "find_strip",
        );
        self.note_outcome(outcome, effects);
        if let Some((revision, selection)) = find.restore_on_close {
            if self.state.index().revision() == revision {
                self.state.set_selection(selection);
            }
        }
        self.last_query = find.state.into_query().text;
        effects.push(Effect::Repaint);
    }

    /// Replace the find query and recompute its matches.
    ///
    /// An empty query matches nothing, so it never materializes the document;
    /// a non-empty one searches the cached haystack, which is refilled only
    /// after a document edit.
    fn set_find_query(&mut self, text: String, effects: &mut Vec<Effect>) {
        let start = self.latency_start();
        self.set_find_query_inner(text, effects);
        self.latency_record("find_query", Phase::Find, start);
    }

    /// [`set_find_query`](Self::set_find_query) without the latency wrapper.
    fn set_find_query_inner(&mut self, text: String, effects: &mut Vec<Effect>) {
        if self.find.is_none() {
            return;
        }
        let find = self.find.as_mut().expect("checked above");
        find.status = None;
        find.last_replacement = None;
        find.query_selected = false;
        if text.is_empty() {
            self.search.cancel();
            find.pending = None;
            find.state.set_query_text("", "", DEFAULT_MATCH_CAP);
            find.anchor_pending = true;
            effects.push(Effect::Repaint);
            return;
        }
        let start = self.state.selection().range().start;
        if self.queue_search(
            &text,
            search::Target::From {
                anchor: start,
                forward: true,
            },
        ) {
            effects.push(Effect::Repaint);
            return;
        }
        self.ensure_find_haystack();
        let find = self.find.as_mut().expect("checked above");
        if self.desktop {
            find.state = find
                .haystack
                .search(text, || false)
                .expect("synchronous search");
            find.anchor_pending = false;
            if let Some(hit) = find.state.next_from(start) {
                self.select_source_range(hit);
            }
        } else {
            find.state
                .set_query_text_in_buffer(&text, find.haystack.source(), DEFAULT_MATCH_CAP);
            find.anchor_pending = true;
        }
        effects.push(Effect::Repaint);
    }

    /// Replace the replacement text (the strip shows it).
    fn set_find_replace(&mut self, text: String, effects: &mut Vec<Effect>) {
        let Some(find) = &mut self.find else {
            return;
        };
        if let Some(pending) = &mut find.pending {
            if find.replace != text {
                pending.replace_all = None;
            }
        } else {
            find.status = None;
        }
        find.replace = text;
        effects.push(Effect::Repaint);
    }

    /// Refill the find bar's cached document text when it is stale.
    ///
    /// Called only when a non-empty query needs it: an empty query and the
    /// just-opened bar never pay for a document copy.
    fn ensure_find_haystack(&mut self) {
        if self.find.as_ref().is_none_or(|find| !find.haystack_stale) {
            return;
        }
        let document = if self.desktop {
            SearchDocument::build(
                self.state.index(),
                self.state.markdown_definitions(),
                || false,
            )
            .expect("synchronous projection")
        } else {
            SearchDocument::plain(self.state.index().text_buffer().clone())
        };
        let find = self.find.as_mut().expect("checked above");
        find.haystack = Arc::new(document);
        find.haystack_stale = false;
    }

    /// Text left in the focused field after removing the selection.
    fn find_field_text(&self) -> Option<String> {
        let find = self.find.as_ref()?;
        Some(match find.field {
            FindField::Query if find.query_selected => String::new(),
            FindField::Query => find.state.query().text.clone(),
            FindField::Replace => find.replace.clone(),
        })
    }

    /// Replace the focused find field's text.
    fn set_find_field_text(&mut self, text: String, effects: &mut Vec<Effect>) {
        match self.find_field() {
            Some(FindField::Query) => self.set_find_query(text, effects),
            Some(FindField::Replace) => self.set_find_replace(text, effects),
            None => {}
        }
    }

    /// Append typed text to the focused find field (control characters are
    /// dropped: both fields are one line).
    fn append_find_text(&mut self, text: &str, effects: &mut Vec<Effect>) {
        let Some(mut value) = self.find_field_text() else {
            return;
        };
        value.extend(text.chars().filter(|ch| !ch.is_control()));
        self.set_find_field_text(value, effects);
    }

    /// Remove the last character of the focused find field.
    fn pop_find_field(&mut self, effects: &mut Vec<Effect>) {
        let Some(mut value) = self.find_field_text() else {
            return;
        };
        value.pop();
        self.set_find_field_text(value, effects);
    }

    /// Remove the last word of the focused find field (Ctrl+Backspace):
    /// trailing whitespace first, then the word before it.
    fn pop_find_word(&mut self, effects: &mut Vec<Effect>) {
        let Some(mut value) = self.find_field_text() else {
            return;
        };
        while value.chars().last().is_some_and(char::is_whitespace) {
            value.pop();
        }
        while value.chars().last().is_some_and(|ch| !ch.is_whitespace()) {
            value.pop();
        }
        self.set_find_field_text(value, effects);
    }

    /// Replace the active match with the replacement text.
    ///
    /// If no match is active yet, the first match from the caret is selected
    /// first (like Enter) - never wrapping into text a previous replace just
    /// inserted. The edit is a `ReplaceRange` over the exact match range (one
    /// undo step), not a normalized selection, so a match inside a widget or a
    /// CRLF pair is replaced as matched. Afterwards the selection covers the
    /// replaced region and the active match is the first match after it.
    fn replace_one(&mut self, effects: &mut Vec<Effect>) {
        let start = self.latency_start();
        self.replace_one_inner(effects);
        self.latency_record("replace_one", Phase::Find, start);
    }

    /// [`replace_one`](Self::replace_one) without the latency wrapper.
    fn replace_one_inner(&mut self, effects: &mut Vec<Effect>) {
        if let Some(pending) = self.find.as_mut().and_then(|find| find.pending.as_mut()) {
            pending.replace_all = Some(false);
            self.search.expedite();
            return;
        }
        if self
            .find
            .as_ref()
            .is_none_or(|find| find.state.query().is_empty())
        {
            return;
        }
        self.ensure_find_haystack();
        if self
            .find
            .as_ref()
            .is_some_and(|find| find.state.active_index().is_none())
        {
            let avoid = self
                .find
                .as_ref()
                .and_then(|find| find.last_replacement.clone());
            match avoid {
                Some(avoid) => {
                    let advanced = self.find.as_mut().is_some_and(|find| {
                        find.state.next_from_avoiding(avoid.end, avoid).is_some()
                    });
                    if !advanced {
                        return;
                    }
                }
                None => self.find_step(true, effects),
            }
        }
        let Some(find) = &mut self.find else {
            return;
        };
        let replacement = if self.desktop {
            find.haystack.replacement(&find.state, &find.replace, false)
        } else {
            kern_view::replace_one_in_buffer(
                &mut find.state,
                find.haystack.source(),
                &find.replace,
                DEFAULT_MATCH_CAP,
            )
        };
        let Some(replacement) = replacement else {
            return;
        };
        find.anchor_pending = false;
        find.status = None;
        let inserted = replacement.range.start..replacement.range.start + replacement.text.len();
        // Show the match being replaced (and make it the undo target); the
        // edit itself is the exact source range, never this selection.
        self.state.set_selection(Selection::new(
            Caret::before(replacement.range.start),
            Caret::after(replacement.range.end),
        ));
        let outcome = self.apply_edit(
            Command::ReplaceRange {
                range: replacement.range,
                text: replacement.text,
            },
            "replace_one_apply",
        );
        self.note_outcome(outcome, effects);
        self.state.set_selection(Selection::new(
            Caret::before(inserted.start),
            Caret::after(inserted.end),
        ));
        let find = self.find.as_mut().expect("checked above");
        if let Some(pending) = &mut find.pending {
            pending.target = search::Target::Inserted(inserted.clone());
        } else if self.desktop {
            find.state
                .next_from_avoiding(inserted.end, inserted.clone());
            find.anchor_pending = false;
        }
        find.last_replacement = Some(inserted);
        effects.push(Effect::Repaint);
    }

    /// Replace every match with the replacement text as one undo step.
    ///
    /// Refused with a strip message when the match list is capped: replacing
    /// only the visible 10k of an unknown total would silently leave the rest.
    /// The status reports what actually happened (an identity replacement is
    /// no edit and keeps the selection).
    fn replace_all(&mut self, effects: &mut Vec<Effect>) {
        let start = self.latency_start();
        self.replace_all_inner(effects);
        self.latency_record("replace_all", Phase::Find, start);
    }

    /// [`replace_all`](Self::replace_all) without the latency wrapper.
    fn replace_all_inner(&mut self, effects: &mut Vec<Effect>) {
        if let Some(pending) = self.find.as_mut().and_then(|find| find.pending.as_mut()) {
            pending.replace_all = Some(true);
            self.search.expedite();
            return;
        }
        let Some(find) = &self.find else {
            return;
        };
        if find.state.query().is_empty() || find.state.match_count() == 0 {
            return;
        }
        if find.state.truncated() {
            let find = self.find.as_mut().expect("checked above");
            find.status = Some("Too many matches: narrow the query to replace all".to_string());
            effects.push(Effect::Repaint);
            return;
        }
        let count = find.state.match_count();
        let command = if self.desktop {
            let Some(edit) = find.haystack.replacement(&find.state, &find.replace, true) else {
                self.find.as_mut().expect("open").status =
                    Some("Could not prepare all replacements".into());
                effects.push(Effect::Repaint);
                return;
            };
            Command::ReplaceBatch {
                range: edit.range,
                text: edit.text,
            }
        } else {
            Command::ReplaceAll {
                query: find.state.query().clone(),
                replacement: find.replace.clone(),
            }
        };
        let outcome = self.apply_edit(command, "replace_all_apply");
        self.note_outcome(outcome, effects);
        let find = self.find.as_mut().expect("checked above");
        find.last_replacement = None;
        find.status = Some(if !outcome.document_changed {
            "Nothing to replace".to_string()
        } else if count == 1 {
            "Replaced 1 match".to_string()
        } else {
            format!("Replaced {count} matches")
        });
        effects.push(Effect::Repaint);
    }

    /// Select the next (`next`) or previous match, wrapping.
    fn find_step(&mut self, next: bool, effects: &mut Vec<Effect>) {
        let start = self.latency_start();
        self.find_step_inner(next, effects);
        self.latency_record("find_step", Phase::Find, start);
    }

    /// [`find_step`](Self::find_step) without the latency wrapper.
    fn find_step_inner(&mut self, next: bool, effects: &mut Vec<Effect>) {
        let caret = self.state.caret().offset;
        let Some(find) = &mut self.find else {
            return;
        };
        if let Some(pending) = &mut find.pending {
            self.search.expedite();
            if let search::Target::Refresh(None) = pending.target {
                pending.target = search::Target::From {
                    anchor: caret,
                    forward: next,
                };
            } else {
                pending.steps = pending.steps.saturating_add(if next { 1 } else { -1 });
            }
            return;
        }
        find.last_replacement = None;
        let range = if find.anchor_pending {
            // First step after a query change starts from the caret, not
            // from match 0 (or from the match the previous query left behind).
            find.anchor_pending = false;
            if next {
                find.state.next_from(caret)
            } else {
                find.state.prev_from(caret)
            }
        } else if next {
            find.state.next()
        } else {
            find.state.prev()
        };
        if let Some(range) = range {
            self.select_source_range(range);
            effects.push(Effect::Repaint);
        }
    }

    /// Recompute the find matches after the document changed, keeping the
    /// active match when its exact range still exists.
    fn refresh_find(&mut self) {
        // No find bar: there is nothing to refresh, and a no-op row would only
        // add noise to every document change.
        if self.find.is_none() {
            return;
        }
        let start = self.latency_start();
        self.refresh_find_inner();
        self.latency_record("find_refresh", Phase::Find, start);
    }

    /// [`refresh_find`](Self::refresh_find) without the latency wrapper.
    fn refresh_find_inner(&mut self) {
        let Some(find) = &mut self.find else {
            return;
        };
        // The document changed: the cached text is stale even if the query
        // is empty and nothing is searched now.
        find.haystack_stale = true;
        if find.state.query().is_empty() {
            self.search.close();
            find.pending = None;
            return;
        }
        let active = find.state.active_range();
        let query = find.query().to_owned();
        if self.queue_search(&query, search::Target::Refresh(active)) {
            return;
        }
        self.ensure_find_haystack();
        let find = self.find.as_mut().expect("checked above");
        if self.desktop {
            let active = find.state.active_range();
            find.state = find
                .haystack
                .search(find.query(), || false)
                .expect("synchronous search");
            find.state.retain_active(active);
        } else {
            find.state
                .refresh_in_buffer(find.haystack.source(), DEFAULT_MATCH_CAP);
        }
        // A vanished active range restarts navigation at the caret.
        find.anchor_pending = find.state.active_index().is_none();
    }

    /// Select a source range: the find bar's match, with the caret at its end.
    fn select_source_range(&mut self, range: Range<usize>) {
        let selection = Selection::new(Caret::before(range.start), Caret::after(range.end));
        if self
            .find
            .as_mut()
            .is_some_and(|f| std::mem::take(&mut f.reveal_match))
        {
            self.state.set_reveal_syntax(self.config.reveal_syntax);
        }
        self.state.set_selection(selection);
        if self.state.index().is_source() || self.state.reveal_syntax() || range.is_empty() {
            return;
        }
        // A match consisting solely of hidden syntax would otherwise
        // select a zero-width span. Reveal it until the next match or Esc.
        let layout = self.state.layout();
        let hidden = layout
            .block_at_source(range.start)
            .and_then(|i| layout.block_display_map(i))
            .is_some_and(|map| {
                if range.end > map.block().end {
                    return false;
                }
                let Some(i) = map.entry_at_source(range.start) else {
                    return false;
                };
                let entry = &map.entries()[i];
                map.source_to_display(range.start, Affinity::Before)
                    == map.source_to_display(range.end, Affinity::After)
                    || (matches!(
                        entry.kind,
                        DisplayKind::Widget { .. } | DisplayKind::Math { .. }
                    ) && range.end < map.block().start + entry.source.end)
            });
        if hidden {
            if let Some(find) = &mut self.find {
                find.reveal_match = true;
            }
            self.state.set_reveal_syntax(true);
            self.state.set_selection(selection);
        }
    }

    /// The editor viewport height the client height, the status line and the
    /// find strip leave.
    fn editor_viewport_height(&self) -> f32 {
        match self.find_rect() {
            Some(find) => find.y,
            None => self.status_rect().y,
        }
    }

    /// Set the full client height, accounting for the status line and the
    /// find strip; returns whether anything on screen changed.
    fn set_client_height(&mut self, height: f32) -> bool {
        let height = height.max(0.0);
        let changed = height != self.client_height;
        self.client_height = height;
        let viewport = self.apply_layout(
            Command::SetViewportHeight(self.editor_viewport_height()),
            "viewport",
        );
        changed || viewport.viewport_changed
    }

    /// Track focus: losing it seals the undo run, ends a live composition and
    /// drops the drag anchor.
    fn handle_focus(&mut self, focused: bool, effects: &mut Vec<Effect>) {
        if !focused {
            if let Some(sheet) = &mut self.sheet {
                sheet.pressed = None;
            }
        }
        if self.focused == focused {
            return;
        }
        self.focused = focused;
        if !focused {
            // The IME usually cancels first; a composition that outlives focus
            // would keep swallowing characters and commit at a stale anchor.
            self.abandon_input();
            self.drag_anchor = None;
        }
        effects.push(Effect::Repaint);
    }

    /// The vertical track's page step keeps one line of context.
    fn page_distance(&self) -> f32 {
        let line = self.state.metrics().line_height().max(1.0);
        (self.state.viewport_height() - line).max(line)
    }

    /// One vertical detent in pixels. Windows uses UINT_MAX for one page
    /// and treats a line count larger than the viewport as the same gesture.
    #[cfg(any(windows, test))]
    pub(crate) fn wheel_distance(&self, lines: u32) -> f32 {
        let line = self.state.metrics().line_height().max(1.);
        if self.picker_open() {
            return (lines as usize).min(self.overlay_layout().capacity.max(1)) as f32 * line;
        }
        let distance = line * lines as f32;
        if lines == u32::MAX || distance > self.state.viewport_height() {
            self.page_distance()
        } else {
            distance
        }
    }

    /// One scrollbar request: lines and pages use the measured line height,
    /// the thumb jumps to its pixel position, top and bottom clamp.
    fn handle_scrollbar(&mut self, request: ScrollBarEvent, effects: &mut Vec<Effect>) {
        let line = self.state.metrics().line_height().max(1.0);
        let page = self.page_distance();
        let command = match request {
            ScrollBarEvent::LineUp => Command::Scroll(-line),
            ScrollBarEvent::LineDown => Command::Scroll(line),
            ScrollBarEvent::PageUp => Command::Scroll(-page),
            ScrollBarEvent::PageDown => Command::Scroll(page),
            ScrollBarEvent::Thumb(position) => Command::ScrollTo(position),
            ScrollBarEvent::Top => Command::ScrollTo(0.0),
            ScrollBarEvent::Bottom => Command::ScrollTo(f32::INFINITY),
        };
        let outcome = self.state.apply(command);
        self.note_outcome(outcome, effects);
    }

    /// Compare the current text with the last confirmed save.
    fn refresh_dirty(&mut self) {
        self.dirty = self.saved.differs(self.state.index());
    }

    /// Seal the undo run and request a save.
    ///
    /// An untitled document asks the host for a path instead; the dirty flag
    /// waits for the host's confirmation either way.
    fn save(&mut self, effects: &mut Vec<Effect>) {
        self.state.seal_history();
        match &self.path {
            Some(path) => self.begin_save(path.clone(), effects),
            None => effects.push(Effect::SaveAsDialog),
        }
    }

    /// Start writing the document to `path`, unless a write is in flight.
    ///
    /// The path becomes the document's only once the host confirms; a failed
    /// write leaves the document where it was. A clean document writes the
    /// original bytes unchanged when they are kept, so a plain Ctrl+S never
    /// rewrites a file the user did not edit.
    fn begin_save(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        let start = self.latency_start();
        self.begin_save_inner(path, effects);
        self.latency_record("save", Phase::Save, start);
    }

    /// [`begin_save`](Self::begin_save) without the latency wrapper.
    fn begin_save_inner(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        if self.pending_save.is_some() {
            // One write in flight: the confirmation of the first one decides.
            return;
        }
        let text = self.state.index().text_buffer().clone();
        // A clean document has nothing to save: pass the bytes read at open
        // through untouched (mixed endings, repaired input, a misdetected
        // encoding or binary content all survive a no-edit save).
        if !self.dirty {
            if let Some(original) = self.original_bytes.clone() {
                let encoding = self.file_meta.encoding;
                self.pending_save = Some(PendingSave {
                    text,
                    path: path.clone(),
                    next_path: None,
                    encoding,
                    passthrough: true,
                });
                effects.push(Effect::Save {
                    path,
                    contents: original.as_ref().clone(),
                });
                return;
            }
        }
        // The bytes are fixed now, with the text the save point will record:
        // the host never re-reads the document and never has to know what a
        // BOM is.
        let (contents, encoding) = encode_buffer(&text, &self.file_meta);
        if self.repaired && !self.repair_warned {
            // The open repaired malformed bytes; this save replaces them.
            self.repair_warned = true;
            effects.push(Effect::ShowWarning(
                "This file contained malformed text that was repaired for editing.\n\n\
                 Saving will write the repaired text, not the original bytes."
                    .to_string(),
            ));
        }
        self.pending_save = Some(PendingSave {
            text,
            path: path.clone(),
            next_path: None,
            encoding,
            passthrough: false,
        });
        effects.push(Effect::Save { path, contents });
    }

    // -- settings sheet ----------------------------------------------------

    /// Open the settings sheet (Ctrl+,) if it is closed.
    fn open_settings(&mut self, effects: &mut Vec<Effect>) {
        if self.sheet.is_some() {
            return;
        }
        if self.abandon_input() {
            effects.push(Effect::Repaint);
        }
        // The sheet takes the mouse: a pending overlay press dies here, so
        // its release cannot accept after a sheet round trip.
        self.picker.press = None;
        if self.desktop {
            effects.push(Effect::Preferences);
            return;
        }
        self.sheet = Some(SettingsSheet::new());
        effects.push(Effect::Repaint);
    }

    /// Close the settings sheet and flush the coalesced settings save.
    ///
    /// Changes were applied as they were made, so closing never reverts
    /// anything: Escape is "stop changing", not "cancel".
    fn close_settings(&mut self, effects: &mut Vec<Effect>) {
        if self.sheet.take().is_some() {
            effects.push(Effect::Repaint);
            self.flush_config_save(effects);
        }
    }

    /// Emit the coalesced config save, if one is waiting.
    ///
    /// The payload is the **live** [`App::config`], not the snapshot taken when
    /// the sheet change was applied: recents can move while the sheet is open
    /// (an open or a save persists them immediately), and the last write must
    /// never restore an older list (F-AR-002). Every sheet change is applied
    /// to the live config immediately, so nothing is lost by preferring it.
    fn flush_config_save(&mut self, effects: &mut Vec<Effect>) {
        if self.pending_config_save.take().is_some() {
            effects.push(Effect::SaveConfig(self.config.clone()));
        }
    }

    /// Move the sheet's selection, wrapping.
    fn move_settings(&mut self, delta: i32, effects: &mut Vec<Effect>) {
        if delta == 0 {
            return;
        }
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        sheet.move_selection(delta);
        effects.push(Effect::Repaint);
    }

    /// Change the selected setting by `delta` steps and apply it.
    ///
    /// The change goes through [`App::apply_settings`], the same path
    /// [`Event::SettingsChanged`] uses: the palette and (only for font size
    /// and tab width) the metrics follow, and the settings save is coalesced
    /// until the sheet closes. A value at its bound is not a change and emits
    /// nothing at all.
    fn adjust_settings(&mut self, delta: i32, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        let Some(row) = self.sheet.as_ref().map(SettingsSheet::selected) else {
            return;
        };
        let mut config = self.config.clone();
        if settings_sheet::adjust(&mut config, row, delta) {
            self.apply_settings_with(
                config,
                SaveTiming::OnSheetClose,
                ReadOnlyWarning::OncePerSheet,
                effects,
            );
        }
    }

    /// Activate the selected row: advance its value one step (Enter).
    fn activate_settings(&mut self, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        self.adjust_settings(1, effects);
    }

    // Match press and release on the same control. A drag out cancels
    // the click. No part of the gesture reaches the document below.
    fn handle_sheet_mouse(&mut self, mouse: MouseEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        use settings_sheet::{Hit, SettingsRow};
        let hit = self
            .sheet
            .as_ref()
            .and_then(|sheet| self.sheet_paint(sheet).hit(mouse.x, mouse.y));
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        match mouse.kind {
            MouseKind::Down | MouseKind::DoubleClick | MouseKind::TripleClick => {
                sheet.pressed = hit;
            }
            MouseKind::Up => {
                if sheet.pressed.take() != hit {
                    return;
                }
                match hit {
                    None => {}
                    Some(Hit::Done) => self.close_settings(effects),
                    Some(Hit::Select(row)) => {
                        sheet.select(row);
                        effects.push(Effect::Repaint);
                    }
                    Some(Hit::Step(row, delta)) => {
                        sheet.select(row);
                        self.adjust_settings(delta, effects);
                        if !effects.contains(&Effect::Repaint) {
                            effects.push(Effect::Repaint);
                        }
                    }
                    Some(Hit::ChooseFont) => {
                        sheet.select(SettingsRow::FontFamily);
                        effects.extend([Effect::Repaint, Effect::ChooseFont]);
                    }
                }
            }
            MouseKind::Drag | MouseKind::Context => {}
        }
    }

    /// One key press while the settings sheet is open.
    ///
    /// The sheet is modal: navigation and value keys go to it and every other
    /// key is swallowed - except the document shortcuts, which keep working
    /// (a modal sheet must never block a save or an open). Ctrl+, closes what
    /// it opened.
    fn handle_sheet_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        match shell_shortcut(key) {
            Some(ShellAction::Settings) => {
                self.close_settings(effects);
                return;
            }
            // The file shortcuts keep working under the sheet; find, replace,
            // the pickers and the clipboard stay behind it.
            Some(
                action @ (ShellAction::New
                | ShellAction::Save
                | ShellAction::SaveAs
                | ShellAction::Open
                | ShellAction::ChooseFont),
            ) => {
                self.run_shell_action(action, effects);
                return;
            }
            Some(_) => return,
            None => {}
        }
        // Any other Ctrl or Alt chord is swallowed: it is neither a sheet key
        // nor allowed to reach the editor behind it.
        if key.modifiers.ctrl || key.modifiers.alt {
            return;
        }
        match key.key {
            Key::Escape => self.close_settings(effects),
            Key::Up => self.move_settings(-1, effects),
            Key::Down => self.move_settings(1, effects),
            Key::Tab if key.modifiers.shift => self.move_settings(-1, effects),
            Key::Tab => self.move_settings(1, effects),
            Key::Left => self.adjust_settings(-1, effects),
            Key::Right => self.adjust_settings(1, effects),
            Key::Char('-') => self.adjust_settings(-1, effects),
            Key::Char('+' | '=') => self.adjust_settings(1, effects),
            Key::Enter => self.activate_settings(effects),
            _ => {}
        }
    }

    // -- quick open --------------------------------------------------------

    /// Emit the recent-files save when the list changed since `before`.
    ///
    /// A read-only settings file (written by a newer Kern) keeps the in-memory
    /// update but is never saved over.
    fn persist_recents(&mut self, before: Vec<String>, effects: &mut Vec<Effect>) {
        if self.config.recent_files != before && !self.config_read_only {
            effects.push(Effect::SaveConfig(self.config.clone()));
        }
    }

    /// Losing the input target discards provisional text in any of the
    /// three editors. Its remaining IME messages belong to that old target.
    fn abandon_input(&mut self) -> bool {
        let document = self.state.composition().is_some();
        // This also seals typing history when a picker or sheet takes focus.
        self.state.cancel_composition();
        let find = self.find_composition.take().is_some();
        let picker = self.picker.preedit.take().is_some();
        let active = document || find || picker;
        self.dropped_composition |= active;
        active
    }

    /// Remember a composition typed into a modal overlay so its commit cannot
    /// land in the document after the overlay closes.
    fn track_dropped_composition(&mut self, event: &Event) {
        if let Event::Composition(composition) = event {
            self.dropped_composition = !matches!(composition, CompositionEvent::Cancel);
        }
    }

    /// Open one page of the list overlay over `items`, replacing any open page.
    ///
    /// The one open path for every picker: a page already open is left alone
    /// (the dedicated events are idempotent; the shortcuts toggle instead);
    /// otherwise a live composition is ended, the find bar loses keyboard
    /// focus (it stays open), and the page opens with an empty query.
    fn open_picker(&mut self, kind: PickerPage, items: Vec<ListItem>, effects: &mut Vec<Effect>) {
        if self.picker.kind == kind && self.picker.overlay.is_open() {
            return;
        }
        self.abandon_input();
        if let Some(find) = &mut self.find {
            find.focused = false;
            find.last_replacement = None;
        }
        self.picker.kind = kind;
        self.picker.overlay.open_with(items);
        // A new page is a new session: no press from the old list, no wheel
        // remainder from the old row height.
        self.picker.press = None;
        self.picker.wheel_rows = 0.0;
        effects.push(Effect::Repaint);
    }

    /// Quick Open follows the active document even if a different folder
    /// was recently used for Open or Save As. Keep relative launch paths
    /// relative to the process working directory, including a bare filename.
    fn open_quick_open(&mut self, effects: &mut Vec<Effect>) {
        if self.desktop {
            if self.picker_open() {
                self.overlay_cancel(effects);
            }
            let directory = self.path().and_then(|path| {
                let full = if path.is_relative() {
                    std::env::current_dir().ok()?.join(path)
                } else {
                    path.to_path_buf()
                };
                full.parent().map(Path::to_path_buf)
            });
            effects.push(Effect::QuickOpenDialog(directory));
            return;
        }
        self.open_recent(effects);
    }

    fn open_recent(&mut self, effects: &mut Vec<Effect>) {
        let items = self.recent_items();
        self.open_picker(PickerPage::Files, items, effects);
    }

    /// Open the outline over the document's headings (Ctrl+Shift+O).
    ///
    /// The rows are [`outline_rows`] of the live block index, indented by
    /// level; the query starts empty. It replaces an open quick open (one
    /// overlay slot).
    fn open_outline(&mut self, effects: &mut Vec<Effect>) {
        let index = self.state.index();
        let items = if let Some(rich) = self.state.markdown_index() {
            crate::outline::rows_with_definitions(rich, self.state.markdown_definitions())
        } else {
            outline_rows(&index.reindexed(false))
        };
        self.open_picker(PickerPage::Outline, items, effects);
    }

    /// Open the command palette (Ctrl+Shift+P).
    ///
    /// The page opens first and its rows are built from the state it is open
    /// in ([`rebuild_commands`](Self::rebuild_commands)): the context then
    /// sees the palette itself as the open picker, which is what makes
    /// picker-scoped commands (`Close picker`) listable. An already-open
    /// palette is left alone by `open_picker` and just refreshed.
    fn open_commands(&mut self, effects: &mut Vec<Effect>) {
        self.open_picker(PickerPage::Commands, Vec::new(), effects);
        self.rebuild_commands(effects);
    }

    /// Rebuild the command palette's rows from the current context.
    ///
    /// `set_items` keeps the query and the selected command by id, so a
    /// rebuild never disturbs what the user typed.
    fn rebuild_commands(&mut self, effects: &mut Vec<Effect>) {
        let items = commands::rows(&commands::available(self.command_context()));
        self.picker.overlay.set_items(items);
        effects.push(Effect::Repaint);
    }

    /// The context command availability is decided by.
    fn command_context(&self) -> CommandContext {
        CommandContext {
            // Every app has a document: an untitled empty buffer is one.
            has_document: true,
            has_path: self.path.is_some(),
            is_dirty: self.dirty,
            picker_open: self.picker.overlay.is_open(),
            has_recents: !self.config.recent_files.is_empty(),
            read_only_config: self.config_read_only,
        }
    }

    /// Run one command through the same entry points its shortcut uses.
    ///
    /// The match is exhaustive over [`Action`]: a new command is a compile
    /// error until it is wired here, and the palette's accept is the one
    /// caller. Actions that exist as a shortcut delegate to
    /// [`run_shell_action`](Self::run_shell_action), the same bridge the key
    /// handlers use, so the two surfaces cannot drift; `Replace` uses
    /// [`show_replace`](Self::show_replace) instead of Ctrl+H's toggle.
    fn run_command(&mut self, action: Action, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        match action {
            Action::New => self.run_shell_action(ShellAction::New, effects),
            Action::OpenFile => self.run_shell_action(ShellAction::Open, effects),
            Action::Save => self.run_shell_action(ShellAction::Save, effects),
            Action::SaveAs => self.run_shell_action(ShellAction::SaveAs, effects),
            Action::ExportMarkdown => effects.push(Effect::ExportDialog),
            Action::Find => self.run_shell_action(ShellAction::Find, effects),
            Action::FindNext => self.find_command(crate::desktop::FindCommand::Next, effects),
            Action::FindPrevious => {
                self.find_command(crate::desktop::FindCommand::Previous, effects)
            }
            Action::FindNextSelection => {
                self.find_command(crate::desktop::FindCommand::NextSelection, effects)
            }
            Action::FindPreviousSelection => {
                self.find_command(crate::desktop::FindCommand::PreviousSelection, effects)
            }
            Action::Replace => self.show_replace(effects),
            Action::QuickOpen => self.run_shell_action(ShellAction::QuickOpen, effects),
            Action::OpenRecent => self.open_recent(effects),
            Action::Outline => self.run_shell_action(ShellAction::Outline, effects),
            Action::ToggleSidebar => self.run_shell_action(ShellAction::ToggleSidebar, effects),
            Action::ToggleSource => self.run_shell_action(ShellAction::ToggleSource, effects),
            Action::ToggleReveal => self.run_shell_action(ShellAction::ToggleReveal, effects),
            Action::Reload => self.run_shell_action(ShellAction::Reload, effects),
            Action::ToggleAutosave => self.run_shell_action(ShellAction::ToggleAutosave, effects),
            Action::ZoomIn => self.run_shell_action(ShellAction::ZoomIn, effects),
            Action::ZoomOut => self.run_shell_action(ShellAction::ZoomOut, effects),
            Action::ResetZoom => self.run_shell_action(ShellAction::ResetZoom, effects),
            Action::ChooseFont => self.run_shell_action(ShellAction::ChooseFont, effects),
            Action::EditLink => self.run_shell_action(ShellAction::EditLink, effects),
            Action::InsertImage => self.run_shell_action(ShellAction::InsertImage, effects),
            Action::Settings => self.run_shell_action(ShellAction::Settings, effects),
            Action::ClearRecents => self.clear_recents(effects),
            Action::ClosePicker => self.overlay_cancel(effects),
            Action::Quit if self.desktop => {
                effects.push(Effect::Window(crate::desktop::WindowCommand::CloseWindow))
            }
            Action::Quit => self.request_close(effects),
        }
    }

    /// Ask to close the window (the `WM_CLOSE` path and the Quit command):
    /// flush the coalesced settings save first, then prompt when the document
    /// is dirty instead of discarding it.
    fn request_close(&mut self, effects: &mut Vec<Effect>) {
        self.flush_config_save(effects);
        if self.dirty {
            self.prompt(Effect::ConfirmClose, effects);
        } else {
            effects.push(Effect::Close);
        }
    }

    /// Ask for a new document (Ctrl+N and the New command): prompt when the
    /// document is dirty instead of discarding it, otherwise reset at once.
    fn request_new(&mut self, effects: &mut Vec<Effect>) {
        if self.desktop {
            self.flush_config_save(effects);
            effects.push(Effect::Window(crate::desktop::WindowCommand::NewWindow));
        } else if self.dirty {
            self.prompt(Effect::ConfirmNew, effects);
        } else {
            self.new_document(effects);
        }
    }

    /// Start a new document generation: no answer to a prompt about the old
    /// document may act on the one that replaces it.
    fn advance_generation(&mut self) {
        self.selected_unit = None;
        self.table_drag = None;
        self.disk.reset();
        self.generation = self.generation.wrapping_add(1);
        self.code = code::Controls::default();
        self.anchors = crate::outline::Anchors::default();
        self.prompt_generation = None;
    }

    /// Emit an unsaved-work prompt.
    ///
    /// The prompt records the document generation it describes;
    /// [`answer_matches_document`](Self::answer_matches_document) refuses its
    /// answer once the document was replaced.
    fn prompt(&mut self, effect: Effect, effects: &mut Vec<Effect>) {
        self.prompt_generation = Some(self.generation);
        effects.push(effect);
    }

    /// Whether the next prompt answer still belongs to the current document.
    ///
    /// A duplicate answer to a prompt whose document has been replaced (a
    /// second `NewConfirmed` after the first one reset the editor) is refused:
    /// it would otherwise erase edits in the fresh document.
    fn answer_matches_document(&self) -> bool {
        self.prompt_generation == Some(self.generation)
    }

    /// Replace the document with an empty untitled one.
    ///
    /// A fresh [`EditorState`] is the reset: empty text, caret at the start, a
    /// collapsed selection, scroll 0 and an empty undo history - nothing of
    /// the old document (text, history, composition) can reach the new one
    /// through a reused state. The file identity is reset with it (path, save
    /// point, encoding, kept original bytes) and the recent-files list is left
    /// untouched: an untitled buffer is never a recent file.
    fn new_document(&mut self, effects: &mut Vec<Effect>) {
        self.abandon_input();
        let metrics = self.state.metrics().clone();
        let width = self.state.width();
        let height = (self.client_height - self.status_height()).max(0.0);
        // An untitled buffer has no directory: relative image paths stop
        // resolving (the placeholder shows) instead of pointing into the
        // document this one replaced.
        if let Some(images) = &self.image_store {
            images.set_document_dir(None);
        }
        self.state = EditorState::new_configured(
            self.index_for_window(""),
            width,
            height,
            metrics,
            self.readable_width_px(self.config.readable_width),
            self.config.reveal_syntax,
        );
        self.search.close();
        self.find = None;
        self.last_query = String::new();
        // The picker's purpose is fulfilled by a new document, like an open.
        self.picker.overlay.cancel();
        self.latin1_fits.set(None);
        self.path = None;
        self.dirty = false;
        self.error = None;
        self.status_message = None;
        self.edit_notice = None;
        self.pending_save = None;
        self.file_meta = FileMeta::default();
        self.original_bytes = None;
        self.repaired = false;
        self.repair_warned = false;
        self.saved = save_point::SavePoint::clean(self.state.index());
        self.after_save = None;
        // Any answer to a prompt about the replaced document is stale now.
        self.advance_generation();
        self.drag_anchor = None;
        effects.push(Effect::Repaint);
    }

    /// The quick-open rows: the configured recents that still exist, most
    /// recent first, as file name plus directory.
    ///
    /// Missing files are filtered here, once when the list is built - never
    /// per keystroke, that would be I/O in the filter - and only from the
    /// overlay: the config keeps them, so a file on an unmounted drive comes
    /// back with the drive.
    fn recent_items(&self) -> Vec<ListItem> {
        self.config
            .recent_files
            .iter()
            .filter_map(|recent| {
                let path = Path::new(recent);
                if !path.exists() {
                    return None;
                }
                let label = path.file_name().map_or_else(
                    || path.to_string_lossy().into_owned(),
                    |name| name.to_string_lossy().into_owned(),
                );
                let detail = path
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .filter(|parent| !parent.is_empty());
                let mut item = ListItem::new(recent.clone(), label);
                item.detail = detail;
                Some(item)
            })
            .collect()
    }

    /// Apply one edit to the open list overlay and repaint.
    ///
    /// Any keyboard edit between a press and its release ends the click
    /// gesture: the rows (or their order) may move, so the press no longer
    /// names the row under the pointer.
    fn overlay_edit(&mut self, edit: impl FnOnce(&mut ListOverlay), effects: &mut Vec<Effect>) {
        if !self.picker.overlay.is_open() {
            return;
        }
        self.picker.press = None;
        edit(&mut self.picker.overlay);
        effects.push(Effect::Repaint);
    }

    /// Replace the overlay query ([`Event::OverlayQueryChanged`]).
    fn overlay_set_query(&mut self, text: String, effects: &mut Vec<Effect>) {
        self.drop_picker_input();
        self.overlay_edit(|overlay| overlay.set_query(text), effects);
    }

    /// Append text to the query (the trusted-text path; control characters,
    /// line breaks included, are dropped - the query is one line).
    fn overlay_append_text(&mut self, text: &str, effects: &mut Vec<Effect>) {
        if text.chars().all(char::is_control) {
            return;
        }
        self.drop_picker_input();
        self.overlay_edit(|overlay| overlay.append_query(text), effects);
    }

    /// Move the selection one row ([`Event::OverlayMove`]).
    fn overlay_move(&mut self, delta: i32, effects: &mut Vec<Effect>) {
        self.overlay_edit(|overlay| overlay.move_by(delta), effects);
    }

    /// Move the selection one page, sized by the rows that fit.
    fn overlay_page(&mut self, pages: i32, effects: &mut Vec<Effect>) {
        let rows = self.overlay_layout().capacity.max(1);
        self.overlay_edit(|overlay| overlay.move_page(pages, rows), effects);
    }

    /// Accept the selection ([`Event::OverlayAccept`]): close the overlay and
    /// act on the selected row.
    ///
    /// The page decides the action ([`AcceptAction`]): quick open asks the
    /// host to open the path - an [`Effect::OpenPath`], answered with
    /// [`Event::OpenPath`] so the dirty guard and the title keep working - and
    /// the outline moves the caret to the row's source offset, which
    /// [`EditorState::set_caret`] normalizes and follows with the viewport, so
    /// the heading scrolls into view. Enter on an empty list does nothing.
    fn overlay_accept(&mut self, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        self.picker.press = None;
        let Some(item) = self.picker.overlay.accept() else {
            return;
        };
        #[cfg(all(windows, feature = "uia"))]
        {
            self.picker.invoked = self.picker.overlay.selected();
        }
        match self.picker.accept_action(&item) {
            AcceptAction::OpenPath(path) => effects.push(Effect::OpenPath(path)),
            // `After`: the offset is the first visible byte, so at the boundary
            // of a hidden marker run the caret must stay on the content side
            // (Before would snap back into the markers).
            AcceptAction::Jump(source) => self.state.set_caret(Caret::after(source)),
            AcceptAction::Run(action) => self.run_command(action, effects),
        }
        effects.push(Effect::Repaint);
    }

    /// Close the list overlay without accepting anything
    /// ([`Event::OverlayCancel`]).
    fn overlay_cancel(&mut self, effects: &mut Vec<Effect>) {
        self.picker.press = None;
        if self.picker.overlay.cancel() {
            effects.push(Effect::Repaint);
        }
    }

    /// Forget every recent file ([`Event::ClearRecentFiles`]).
    ///
    /// The list empties, an open quick open refreshes to no rows (its query is
    /// kept; the outline, a different page, is left alone), and the change is
    /// saved unless the settings file is read-only. The recents are the only
    /// record of opened files, so this is the privacy action a host menu can
    /// offer.
    fn clear_recents(&mut self, effects: &mut Vec<Effect>) {
        if self.config.recent_files.is_empty() {
            return;
        }
        self.config.recent_files.clear();
        if self.picker.kind == PickerPage::Files {
            self.picker.overlay.set_items(self.recent_items());
        }
        if !self.config_read_only {
            effects.push(Effect::SaveConfig(self.config.clone()));
        }
        effects.push(Effect::Repaint);
    }

    /// One key press while the list overlay owns the keyboard.
    ///
    /// Typing filters, Up/Down and PageUp/PageDown move (wrapping), Home/End
    /// jump, Backspace edits (Ctrl+Backspace by word), Enter accepts and
    /// Escape cancels; Ctrl+P, Ctrl+Shift+O and Ctrl+Shift+P close the page
    /// they opened and switch to it from another one. The file shortcuts
    /// (save, save as, open) keep working like under the sheet - a modal
    /// overlay must never block them - and Ctrl+, opens the sheet above the
    /// overlay. Everything else is swallowed so it cannot edit the document
    /// behind the overlay.
    fn handle_overlay_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        // Candidate navigation and confirmation belong to the IME. A raw
        // Enter must never activate an item while provisional text is live.
        if self.picker.preedit.is_some() && !key.modifiers.ctrl && !key.modifiers.alt {
            if key.key == Key::Escape && self.drop_picker_input() {
                effects.push(Effect::Repaint);
            }
            return;
        }
        match shell_shortcut(key) {
            Some(ShellAction::QuickOpen) => {
                if !self.desktop && self.picker.kind == PickerPage::Files {
                    self.overlay_cancel(effects);
                } else {
                    self.open_quick_open(effects);
                }
                return;
            }
            Some(ShellAction::Outline) => {
                if self.picker.kind == PickerPage::Outline {
                    self.overlay_cancel(effects);
                } else {
                    self.open_outline(effects);
                }
                return;
            }
            Some(ShellAction::Commands) => {
                if self.picker.kind == PickerPage::Commands {
                    self.overlay_cancel(effects);
                } else {
                    self.open_commands(effects);
                }
                return;
            }
            // Find, replace and the clipboard stay behind the overlay.
            Some(
                ShellAction::Find
                | ShellAction::Replace
                | ShellAction::Reload
                | ShellAction::ZoomIn
                | ShellAction::ZoomOut
                | ShellAction::ResetZoom
                | ShellAction::ChooseFont
                | ShellAction::EditLink
                | ShellAction::InsertImage
                | ShellAction::ToggleAutosave
                | ShellAction::ToggleSource
                | ShellAction::ToggleSidebar
                | ShellAction::ToggleReveal
                | ShellAction::Copy
                | ShellAction::CopyMarkdown
                | ShellAction::Cut
                | ShellAction::Paste
                | ShellAction::PastePlain,
            ) => return,
            Some(action) => {
                self.run_shell_action(action, effects);
                return;
            }
            None => {}
        }
        // Ctrl without Alt is a chord; only Ctrl+Backspace edits the query.
        if key.modifiers.ctrl && !key.modifiers.alt {
            if key.key == Key::Backspace {
                self.overlay_edit(ListOverlay::pop_query_word, effects);
            }
            return;
        }
        // Alt alone is reserved; Ctrl+Alt is AltGr and is text.
        if key.modifiers.alt && !key.modifiers.ctrl {
            return;
        }
        match key.key {
            Key::Escape => self.overlay_cancel(effects),
            Key::Enter => self.overlay_accept(effects),
            Key::Up => self.overlay_move(-1, effects),
            Key::Down => self.overlay_move(1, effects),
            Key::PageUp => self.overlay_page(-1, effects),
            Key::PageDown => self.overlay_page(1, effects),
            Key::Home => self.overlay_edit(ListOverlay::select_first, effects),
            Key::End => self.overlay_edit(ListOverlay::select_last, effects),
            Key::Backspace => self.overlay_edit(ListOverlay::pop_query, effects),
            Key::Char(ch) if !ch.is_control() => {
                self.overlay_edit(|overlay| overlay.push_query(ch), effects);
            }
            _ => {}
        }
    }

    /// One mouse event while the list overlay owns the mouse.
    ///
    /// The overlay is a list, not a text surface: a press on a row selects it;
    /// a release on the row that was already selected at press time accepts it
    /// (one click selects, the next accepts); a double click accepts the row
    /// the gesture started on (the press row, even after the window
    /// recentered) or, with no press, the row under it; a press outside the
    /// panel cancels (click away). The query row, the footer and the
    /// empty-message slot are inert: a press there does nothing. Dragging does
    /// not select rows - there is no drag selection in the overlay - and a drag
    /// off the pressed row ends the press.
    ///
    /// The hit test is [`OverlayPaint::row_at`] over the current paint plan,
    /// so a click can only land on a row that is really drawn.
    fn handle_overlay_mouse(&mut self, mouse: MouseEvent, effects: &mut Vec<Effect>)
    where
        M: ConfigMetrics,
    {
        let paint = self.overlay_paint();
        let hit = paint.row_at(mouse.x, mouse.y);
        match mouse.kind {
            MouseKind::Down => {
                let was_selected = hit.is_some() && self.picker.overlay.selected() == hit;
                self.picker.press = hit.map(|position| OverlayPress {
                    position,
                    was_selected,
                    x: mouse.x,
                    y: mouse.y,
                });
                match hit {
                    Some(position) => {
                        if self.picker.overlay.select(position) {
                            effects.push(Effect::Repaint);
                        }
                    }
                    None if !paint.is_inside_panel(mouse.x, mouse.y) => {
                        // Click-away: the press is consumed, and so is the
                        // rest of its gesture (see `suppress_gesture`).
                        self.overlay_cancel(effects);
                        self.suppress_gesture = true;
                    }
                    None => {}
                }
            }
            MouseKind::Up => {
                let Some(press) = self.picker.press else {
                    return;
                };
                // Only a row that was selected before the press accepts, and
                // only while it is still the row under the pointer and the
                // selection: a press that moved the selection is a select.
                if press.was_selected
                    && hit == Some(press.position)
                    && self.picker.overlay.selected() == Some(press.position)
                {
                    self.picker.press = None;
                    self.overlay_accept(effects);
                    self.suppress_gesture = true;
                }
                // Otherwise the press stays: the double click that may follow
                // belongs to the same gesture (see `DoubleClick`).
            }
            MouseKind::DoubleClick => {
                // The first click may have scrolled the row window, so the row
                // under the pointer is not necessarily the row the gesture
                // started on: prefer the press, captured at press time, when
                // this is still the same gesture (same point, no intervening
                // wheel/edit/modal).
                let pressed = self.picker.press.take().filter(|press| {
                    (mouse.x - press.x).abs() <= DOUBLE_CLICK_SLOP
                        && (mouse.y - press.y).abs() <= DOUBLE_CLICK_SLOP
                });
                let position = pressed.map(|press| press.position).or(hit);
                if let Some(position) = position {
                    if self.picker.overlay.select(position) {
                        effects.push(Effect::Repaint);
                    }
                    self.overlay_accept(effects);
                    self.suppress_gesture = true;
                } else if !paint.is_inside_panel(mouse.x, mouse.y) {
                    self.overlay_cancel(effects);
                    self.suppress_gesture = true;
                }
            }
            MouseKind::Drag => {
                // A drag that leaves the pressed row ends the click gesture:
                // dragging back does not resurrect it.
                if let Some(press) = self.picker.press {
                    if hit != Some(press.position) {
                        self.picker.press = None;
                    }
                }
            }
            MouseKind::TripleClick | MouseKind::Context => {}
        }
    }

    /// One wheel event while the list overlay owns the mouse: move the
    /// selection by whole rows, **clamped** at both ends.
    ///
    /// The painted window is derived from the selection
    /// ([`window_start`](crate::paint::OverlayPaint::window_start) centers
    /// it), so moving the selection keeps it visible by construction. The
    /// event is in pixels; one line of text is one row, so a host notch of
    /// three lines is three rows. A fractional remainder (a precision
    /// touchpad) is kept for the next event instead of being lost - except
    /// at a clamped end, where the unapplied remainder is dropped so a
    /// reversal responds immediately. A non-finite delta or zero line height
    /// is ignored.
    fn handle_overlay_wheel(&mut self, delta: f32, effects: &mut Vec<Effect>) {
        if !delta.is_finite() {
            return;
        }
        let line_height = self.state.metrics().line_height();
        if line_height <= 0.0 {
            return;
        }
        let rows = self.picker.wheel_rows + delta / line_height;
        let whole = rows.trunc();
        self.picker.wheel_rows = rows - whole;
        let whole = whole as i32;
        if whole == 0 {
            return;
        }
        // The pointer's row may move under a still cursor: the pending press
        // is no longer a click on one row.
        self.picker.press = None;
        if self.picker.overlay.move_clamped(whole) {
            effects.push(Effect::Repaint);
        } else {
            self.picker.wheel_rows = 0.0;
        }
    }

    /// The list overlay's panel geometry: centered, sized to the rows that
    /// fit.
    fn overlay_layout(&self) -> OverlayLayout {
        let line_height = self.control_height();
        let padding = self.control_spacing(OVERLAY_PADDING);
        let text_margin = self.control_spacing(OVERLAY_TEXT_MARGIN);
        let margin = self.control_spacing(OVERLAY_MARGIN);
        let row_height = line_height + self.control_spacing(OVERLAY_ROW_GAP);
        let header_height = row_height;
        let footer_height = line_height;
        let width = self.state.width();
        let panel_width = (width - 2. * margin).clamp(0., self.control_spacing(OVERLAY_MAX_WIDTH));
        let available_height = (self.client_height - 2. * margin).max(0.);
        let list_space = (available_height - 2. * padding - header_height - footer_height).max(0.);
        let capacity = if row_height > 0.0 {
            ((list_space / row_height).floor() as usize).min(OVERLAY_MAX_ROWS)
        } else {
            0
        };
        let matches = self.picker.overlay.len();
        let visible_rows = if matches == 0 {
            1.min(capacity)
        } else {
            matches.min(capacity)
        };
        let panel_height =
            2.0 * padding + header_height + visible_rows as f32 * row_height + footer_height;
        let x = ((width - panel_width) / 2.0).max(0.0);
        // Centered when it fits, the top margin otherwise: a short window
        // clips the bottom rows rather than hiding the top ones (the painter
        // clips to the client).
        let y = ((self.client_height - panel_height) / 2.0).max(margin);
        OverlayLayout {
            padding,
            text_margin,
            rect: kern_view::Rect::new(x, y, panel_width, panel_height),
            header_height,
            row_height,
            capacity,
            visible_rows,
        }
    }

    /// The filtered position activated in this dispatch, before any
    /// transition to another page or the return to the document.
    #[cfg(all(windows, feature = "uia"))]
    pub(crate) fn picker_invoked(&self) -> Option<usize> {
        self.picker.invoked
    }

    /// UI Automation needs the painted geometry but none of the text
    /// elision or measurement performed for the frame.
    #[cfg(all(windows, feature = "uia"))]
    pub(crate) fn picker_geometry(&self) -> (kern_view::Rect, kern_view::Rect, usize, usize, f32) {
        use kern_view::Rect;
        let l = self.overlay_layout();
        let overlay = &self.picker.overlay;
        let query = Rect::new(
            l.rect.x,
            l.rect.y + l.padding,
            l.rect.width,
            l.header_height,
        );
        let rows = Rect::new(
            l.rect.x,
            query.bottom(),
            l.rect.width,
            l.visible_rows as f32 * l.row_height,
        );
        let start = window_start(
            overlay.selected().unwrap_or(0),
            overlay.len(),
            l.visible_rows,
        );
        (query, rows, start, l.visible_rows, l.row_height)
    }

    /// The list overlay paint section: the query row, the visible window of
    /// ranked rows (the selected one flagged), the empty message and the hint.
    ///
    /// Every text is elided with the frame's metrics to the panel's content
    /// width, and the rows carry their window-space y, so the GDI painter only
    /// fills and draws.
    fn overlay_paint(&self) -> OverlayPaint {
        let layout = self.overlay_layout();
        let measure = |s: &str| self.control_width(s);
        let content_width = (layout.rect.width - 2.0 * layout.text_margin).max(0.0);
        let overlay = &self.picker.overlay;
        let total = overlay.items().len();
        let filtered = overlay.len();
        let count = format!("{filtered}/{total}");
        let (query, preedit) = self.picker_header(&layout, &count);
        let marker_width = measure("> ");
        let gap = measure(" ");
        let selected = overlay.selected();
        let start = window_start(selected.unwrap_or(0), filtered, layout.visible_rows);
        let rows = overlay
            .filtered()
            .iter()
            .skip(start)
            .take(layout.visible_rows)
            .enumerate()
            .map(|(offset, index)| {
                let item = &overlay.items()[*index];
                let (detail, detail_width) = item.detail.as_deref().map_or((None, 0.), |s| {
                    let (detail, width) =
                        elide_measured(s, content_width * OVERLAY_DETAIL_SHARE, measure);
                    ((!detail.is_empty()).then_some(detail), width)
                });
                let label_budget = (content_width - marker_width - gap - detail_width).max(0.0);
                OverlayRowPaint {
                    label: overlay_label(self.picker.kind, item, label_budget, measure),
                    detail,
                    selected: selected == Some(start + offset),
                    y: layout.rect.y
                        + layout.padding
                        + layout.header_height
                        + offset as f32 * layout.row_height,
                    height: layout.row_height,
                }
            })
            .collect::<Vec<_>>();
        let empty_message = if layout.visible_rows == 0 {
            // No row slot at all in a degenerate window: a message would be a
            // lie or overlap the footer, so the query row and hint stand alone.
            None
        } else if filtered == 0 {
            Some(
                self.picker
                    .kind
                    .empty_message(!overlay.query().is_empty())
                    .to_string(),
            )
        } else {
            None
        };
        OverlayPaint {
            rect: layout.rect,
            text_margin: layout.text_margin,
            marker_width,
            query_y: layout.rect.y + layout.padding,
            header_height: layout.header_height,
            query,
            preedit,
            count,
            filtered_count: filtered,
            total_count: total,
            window_start: start,
            rows,
            empty_message,
            footer_y: layout.rect.y + layout.rect.height - layout.padding - self.control_height(),
            footer: elide_measured(self.picker.kind.footer(), content_width, measure).0,
        }
    }

    // -- painting ----------------------------------------------------------

    /// The frame to draw: the visible lines, their text runs and the caret.
    ///
    /// Only lines of the current viewport appear; coordinates are shifted by
    /// the scroll offset so the plan is directly drawable in window space. An
    /// empty document still paints one caret line - an editor always shows
    /// where typing will go.
    pub fn paint_plan(&self) -> PaintPlan {
        self.paint_plan_with_spelling(&[])
    }

    pub(crate) fn paint_plan_with_spelling(&self, issues: &[spelling::Issue]) -> PaintPlan {
        let start = self.latency_start();
        let plan = self.build_paint_plan(issues);
        self.latency_record("paint_plan", Phase::Decoration, start);
        plan
    }

    /// The margin glyph belongs to this visual line. UI Automation,
    /// painting and pointer input all use these client coordinates.
    pub(crate) fn task_rect(&self, line: &kern_layout::LineBox, y: f32) -> kern_view::Rect {
        let metrics = self.state.metrics();
        let em = metrics.line_height();
        let block = &self.state.index().blocks()[line.block];
        let scale = metrics.block_style(block.layout_leaf()).scale();
        let size = (em * 0.76 * scale).round().min((line.x - 2.0).max(1.0));
        let left = (line.x - size - em * 0.33).max(0.0);
        kern_view::Rect::new(left, y + line.baseline - size, size, size)
    }

    /// Read only entries intersecting this visual line. BlockMap entries have
    /// local offsets, including after a lazy suffix shift in the layout engine.
    fn block_markers(&self, line: &kern_layout::LineBox, y: f32) -> Vec<BlockPaint> {
        let layout = self.state.layout();
        let mut markers = Vec::new();
        if !self.state.metrics().document_layout() {
            return markers;
        }
        let Some(map) = layout.block_display_map(line.block) else {
            return markers;
        };
        let base = map.block().start;
        let entries = map.entries();
        let start = entries.partition_point(|entry| base + entry.source.end <= line.source.start);
        let em = self.state.metrics().line_height();
        let block = &self.state.index().blocks()[line.block];
        let right = self.state.width() - self.state.inset();
        let width = (right - line.x).max(0.0);
        let code = matches!(
            block.semantic_leaf(),
            BlockKind::IndentedCode | BlockKind::FencedCode
        ) && !matches!(entries.first().map(|e| &e.kind), Some(DisplayKind::Widget { widget, .. }) if matches!(widget.as_ref(), WidgetKind::Mermaid { .. }));
        let table = layout.table_width(line.block);
        let callout = if block.container_path().is_empty() {
            None
        } else {
            self.callout_card(line.block)
        };
        let first = line.line == 0 && block.starts_block();
        let last = block.ends_block() && line.source.end >= map.block().end;
        let pad = (em * 0.5).min(self.state.inset());
        if let Some(card) = &callout {
            let left = self.state.inset();
            let gap = if first && card.first { em * 0.35 } else { 0. };
            markers.push(BlockPaint::Card {
                rect: kern_view::Rect::new(
                    left - pad,
                    y + gap,
                    (right - left).max(0.) + 2. * pad,
                    (line.height - gap).max(0.),
                ),
                first: first && card.first,
                last: last && card.last,
                callout: Some(card.kind),
            });
        }
        // A quote's structural indentation belongs to every visual line.
        // Anchoring bars to the hidden '>' alone loses wrapped continuations.
        let path = block.container_path();
        if callout.is_none() && !path.is_empty() {
            let left = layout.table_viewport(line.block).map_or(line.x, |t| t.left);
            let step = (left - self.state.inset()).max(0.0) / path.len() as f32;
            for (depth, level) in path.iter().enumerate() {
                if level.kind != kern_core::ContainerKind::BlockQuote || step < 1.0 {
                    continue;
                }
                let x = self.state.inset() + depth as f32 * step + step * 0.16;
                let left = x + step * 0.35;
                let end = (line.x + line.width + em * 0.2).min(right);
                markers.push(BlockPaint::Quote {
                    bar: kern_view::Rect::new(x, y, (em * 0.11).max(1.0).min(step), line.height),
                    fill: (markers.is_empty() && !code && table.is_none() && left < end)
                        .then(|| kern_view::Rect::new(left, y, end - left, line.height)),
                });
            }
        }
        let grid =
            table.is_some() && (!self.state.reveal_syntax() || layout.table_wraps(line.block));
        if let Some((width, dividers)) = table
            .filter(|_| grid)
            .and_then(|w| layout.table_dividers(line.block).map(|cols| (w, cols)))
        {
            let pad = (em * 0.32).min(self.state.inset());
            let header = line.line == 0 && block.starts_block();
            let gap = if header && block.container_path().is_empty() {
                em * 0.3
            } else {
                0.0
            };
            markers.push(BlockPaint::TableRow {
                rect: kern_view::Rect::new(
                    line.x - pad,
                    y + gap,
                    width + 2.0 * pad,
                    (line.height - gap).max(0.0),
                ),
                header,
                dividers,
                divider: line.line == 1 && block.starts_block(),
            });
        }
        let gap = if first && block.container_path().is_empty() {
            em * 0.35
        } else {
            0.
        };
        if code {
            markers.push(BlockPaint::Card {
                rect: kern_view::Rect::new(
                    line.x - pad,
                    y + gap,
                    width + 2. * pad,
                    (line.height - gap).max(0.),
                ),
                first,
                last,
                callout: None,
            });
        } else if let Some(width) = table.filter(|_| !grid && first) {
            markers.push(BlockPaint::Panel(kern_view::Rect::new(
                line.x,
                y + gap,
                width,
                (line.height - gap).max(0.0),
            )));
        }
        if code && first {
            if let Some(header) = self.code_header(line, y) {
                markers.push(header);
            }
        }
        let mut list = None;
        for entry in &entries[start..] {
            if base + entry.source.start >= line.source.end {
                break;
            }
            match entry.kind.block_marker() {
                Some(BlockMarkerRole::TableDelimiter) if !grid => {
                    markers.push(BlockPaint::Rule(kern_view::Rect::new(
                        line.x,
                        y + line.height * 0.3,
                        table.unwrap_or(width),
                        1.0,
                    )));
                }
                Some(BlockMarkerRole::TaskBox { checked }) => {
                    let rect = self.task_rect(line, y);
                    let left = rect.x;
                    if let Some(BlockPaint::List { label, .. }) = list.take() {
                        if label != "•" || self.config.task_rendering == crate::TaskRendering::Kern
                        {
                            markers.push(BlockPaint::List {
                                label,
                                right: left - em * 0.3,
                            });
                        }
                    }
                    list = Some(BlockPaint::Task {
                        rect,
                        offset: base + entry.source.start + 1,
                        checked,
                    });
                }
                Some(BlockMarkerRole::ListMarker) => {
                    let text = &map.source_text()[entry.source.clone()];
                    let label = if text.starts_with(|ch: char| ch.is_ascii_digit()) {
                        text.trim().to_string()
                    } else {
                        "•".to_string()
                    };
                    list = Some(BlockPaint::List {
                        label,
                        right: line.x - em * 0.35,
                    });
                }
                Some(BlockMarkerRole::ThematicBreak) => {
                    markers.push(BlockPaint::Rule(kern_view::Rect::new(
                        line.x,
                        y + line.height * 0.5,
                        (self.state.width() - self.state.inset() - line.x).max(0.0),
                        1.0,
                    )));
                }
                _ => {}
            }
        }
        markers.extend(list);
        markers
    }

    /// [`paint_plan`](Self::paint_plan) without the latency wrapper.
    fn build_paint_plan(&self, issues: &[spelling::Issue]) -> PaintPlan {
        let layout = self.state.layout();
        let viewport = self.state.viewport();
        let top = viewport.top;
        // Focus decides the caret: a background window shows none.
        let caret = self
            .state
            .caret_rect()
            .filter(|_| self.focused)
            .map(|rect| kern_view::Rect::new(rect.x, rect.y - top, rect.width, rect.height));
        // Selection spans for the visible lines, in line order (a line the
        // selection does not cover has no entry).
        let selections = self.state.selection_lines(viewport.lines.clone());
        let composition = self.state.composition_paint();
        let mut next_selection = 0;
        let mut syntax = self.syntax.take();
        syntax.begin(self.generation, self.state.index());
        let mut lines = Vec::new();
        for index in viewport.lines.clone() {
            let Some(row) = layout.line(index) else {
                continue;
            };
            let y = self.state.line_y(row.y) - top;
            let caret = caret.filter(|c| c.y < y + row.height && c.bottom() > y);
            let piece = composition.as_ref().filter(|p| p.line == index);
            let mut markers = self.block_markers(&row, y);
            let table = layout.table_viewport(row.block);
            let clip = table.map(|t| (t.left, t.right()));
            if let Some(t) = table.and_then(|_| layout.table_bar(index)) {
                let (track, thumb) = t.scrollbar(y + row.height);
                for marker in &mut markers {
                    if let BlockPaint::TableRow { rect, .. } = marker {
                        rect.height = (rect.height - t.bar_height).max(0.);
                    }
                }
                markers.push(BlockPaint::TableBar { track, thumb });
            }
            let mut draw = |line: &kern_layout::LineBox,
                            stops: Option<&LineStops>,
                            mut markers: Vec<BlockPaint>,
                            caret: Option<kern_view::Rect>,
                            composing: bool,
                            background: bool| {
                let y = y + (line.y - row.y);
                let mut selection = Vec::new();
                if !background {
                    while let Some(span) = selections.get(next_selection) {
                        if span.line != index
                            || span.source.start >= line.source.end && !line.source.is_empty()
                        {
                            break;
                        }
                        selection.push(SelectionSpan {
                            x: row.x + span.x,
                            width: span.width,
                        });
                        next_selection += 1;
                    }
                    if y >= viewport.height
                        || y + line.height <= 0.
                        || clip.is_some_and(|(left, right)| {
                            (line.x + line.width < left || line.x > right)
                                && caret.is_none()
                                && !composing
                        })
                    {
                        return;
                    }
                }
                let mut formulas = FormulaPaint::default();
                let (runs, images, diagrams) = line_runs(
                    &self.state,
                    line,
                    y,
                    stops,
                    &mut formulas,
                    self.image_store.as_ref(),
                    &mut syntax,
                );
                if let Some(rect) = formulas.panel {
                    markers.push(BlockPaint::Equation(rect));
                }
                lines.push(LinePaint {
                    clip,
                    line: index,
                    markers,
                    x: line.x,
                    y,
                    height: line.height,
                    baseline: line.baseline,
                    runs,
                    images,
                    diagrams,
                    hits: self.hit_spans(line, stops),
                    spelling: self.spelling_spans(line, stops, issues),
                    selection,
                    composition: piece.filter(|_| composing).map(|p| TextRun {
                        x: row.x + p.x,
                        width: p.width,
                        text: p.text.clone(),
                        style: Style::Composition,
                        shape: ShapeStyle::REGULAR,
                    }),
                    caret_visible: caret.is_some(),
                    caret,
                });
                for FormulaRow {
                    y: row_y,
                    height,
                    baseline,
                    run,
                } in formulas.rows
                {
                    lines.push(LinePaint {
                        clip,
                        line: index,
                        markers: Vec::new(),
                        x: run.x,
                        y: row_y,
                        height,
                        baseline,
                        runs: vec![run],
                        images: Vec::new(),
                        diagrams: Vec::new(),
                        hits: Vec::new(),
                        spelling: Vec::new(),
                        selection: Vec::new(),
                        composition: None,
                        caret_visible: false,
                        caret: None,
                    });
                }
            };
            if let Some(cells) = layout.cell_lines(index) {
                // Keep the grid behind all cell fragments, including when
                // the first text line has scrolled beyond the viewport.
                draw(&row, None, markers, None, false, true);
                let active = self.state.caret();
                let caret_cell =
                    caret.and_then(|_| layout.cell_at(index, active.offset, active.affinity));
                let composing = piece
                    .and_then(|_| self.state.composition())
                    .and_then(|ime| layout.cell_at(index, ime.range.start, Affinity::After));
                for cell in cells {
                    let caret = caret.filter(|_| {
                        caret_cell
                            .as_ref()
                            .is_some_and(|c| c.line.source == cell.line.source)
                    });
                    draw(
                        &cell.line,
                        Some(&cell.stops),
                        Vec::new(),
                        caret,
                        composing
                            .as_ref()
                            .is_some_and(|c| c.line.source == cell.line.source),
                        false,
                    );
                }
            } else {
                let stops = self.state.line_stops(index);
                draw(&row, stops.as_ref(), markers, caret, true, false);
            }
        }
        self.syntax.set(syntax);
        let blank = self.state.blank_caret();
        if viewport.height > 0.0 && (blank.is_some() || layout.line_count() == 0) {
            let height = self.state.metrics().line_height();
            // No line box exists to carry the inset: the synthetic caret line
            // starts at the content inset itself.
            let inset = self.state.inset();
            let y = blank.map_or(0.0, |rect| rect.y - top);
            let caret = self
                .focused
                .then(|| kern_view::Rect::new(inset, y, 1.0, height));
            if y < viewport.height && y + height > 0.0 {
                let at = lines.partition_point(|l| l.y < y);
                lines.insert(
                    at,
                    LinePaint {
                        clip: None,
                        line: layout.line_count(),
                        markers: Vec::new(),
                        x: inset,
                        y,
                        height,
                        baseline: self.state.metrics().ascent(),
                        runs: Vec::new(),
                        images: Vec::new(),
                        diagrams: Vec::new(),
                        hits: Vec::new(),
                        spelling: Vec::new(),
                        selection: Vec::new(),
                        // The view synthesizes the composition piece for the empty
                        // document (line 0, at the content inset), exactly like the
                        // caret.
                        composition: composition
                            .as_ref()
                            .filter(|piece| piece.line == layout.line_count())
                            .map(|piece| TextRun {
                                x: piece.x,
                                width: piece.width,
                                text: piece.text.clone(),
                                style: Style::Composition,
                                shape: ShapeStyle::REGULAR,
                            }),
                        caret_visible: caret.is_some(),
                        caret,
                    },
                );
            }
        }
        let find = self.find.as_ref().and_then(|find| {
            let rect = self.find_rect()?;
            let mut query = find.state.query().text.clone();
            let mut replace = find.replace.clone();
            if let Some((field, pending)) = &self.find_composition {
                let text = if *field == FindField::Query {
                    &mut query
                } else {
                    &mut replace
                };
                text.push_str(pending);
            }
            Some(FindStrip {
                y: rect.y,
                height: rect.height,
                query,
                replace,
                replace_visible: find.replace_visible,
                field: find.focused.then_some(find.field),
                match_count: find.state.match_count(),
                truncated: find.state.truncated(),
                active: find.state.active_index(),
                status: find.status.clone(),
            })
        });
        PaintPlan {
            width: self.state.width(),
            height: viewport.height,
            palette: self.palette,
            lines,
            find,
            status: Some(self.status_paint()),
            overlay: self.picker.overlay.is_open().then(|| self.overlay_paint()),
            sheet: self.sheet.as_ref().map(|sheet| self.sheet_paint(sheet)),
        }
    }

    /// The settings sheet overlay: a centered panel with one row per setting
    /// and a footer hint.
    ///
    /// The panel is an overlay, not a viewport consumer: the editor keeps its
    /// full layout and paints underneath. Rows follow the current metrics line
    /// height, so a font-size change re-lays the sheet in the same frame. Text
    /// is elided with the frame's metrics to the panel's content width, so
    /// nothing spills onto the editor beside it.
    fn sheet_paint(&self, sheet: &SettingsSheet) -> SheetPaint {
        let metrics = self.state.metrics();
        let width = self.state.width();
        // The sheet covers the whole client area: the height the host last
        // reported already includes the find strip and the status line.
        let client_height = self.client_height;
        let scale = self.dpi() as f32 / 96.;
        let margin = SHEET_MARGIN * scale;
        let rows_count = settings_sheet::SettingsRow::ALL.len() as f32;
        let panel_width = (width - 2.0 * margin).clamp(0.0, SHEET_MAX_WIDTH * scale);
        let row_height =
            ((client_height - 2. * margin) / (rows_count + 2.5)).clamp(24. * scale, 42. * scale);
        let panel_height = (rows_count + 2.5) * row_height;
        let x = ((width - panel_width) / 2.0).max(0.0);
        let y = ((client_height - panel_height) / 2.0).max(0.);
        let pad = (12. * scale).min(panel_width / 4.);
        let right = x + panel_width - pad;
        let content_width = (panel_width - (2. * pad).max(16.)).max(0.);
        let button = (row_height - 8. * scale)
            .min(28. * scale)
            .min(content_width / 4.);
        let controls = (214. * scale).min(content_width * 0.62);
        let done_width = (66. * scale).min(content_width);
        let done = kern_view::Rect::new(
            right - done_width,
            y + row_height * 0.24,
            done_width,
            row_height * 0.82,
        );
        // The Windows chrome uses its own 14 px Segoe UI even when
        // zooming the body. Reserve in the document's measurement units
        // and apply the final clipping with the real UI font in GDI.
        let units = if metrics.document_layout() {
            (metrics.line_height() / (17. * scale)).max(1.)
        } else {
            1.
        };
        let content_width = content_width * units;
        let gap = metrics.advance(' ').max(0.0);
        let rows = settings_sheet::SettingsRow::ALL
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let value = elide(
                    &settings_sheet::value(&self.config, *row, self.custom_palette.is_some()),
                    content_width,
                    metrics,
                );
                let value_width = metrics.run_advance(&value);
                let label_budget =
                    (content_width - value_width - gap - button * 2. * units).max(0.0);
                let top = y + (index as f32 + 1.35) * row_height;
                let button_y = top + (row_height - button) * 0.5;
                SheetRowPaint {
                    row: *row,
                    label: elide(row.label(), label_budget, metrics),
                    value,
                    selected: sheet.selected() == *row,
                    previous: kern_view::Rect::new(right - controls, button_y, button, button),
                    next: kern_view::Rect::new(right - button, button_y, button, button),
                    y: top,
                    height: row_height,
                }
            })
            .collect();
        let footer = if self.config_read_only {
            elide(
                "Read-only settings | Up/Down | Left/Right | Esc",
                content_width,
                metrics,
            )
        } else {
            elide(SHEET_FOOTER, content_width, metrics)
        };
        SheetPaint {
            rect: kern_view::Rect::new(x, y, panel_width, panel_height),
            done,
            rows,
            footer,
        }
    }

    /// Find matches clipped to a visible text line. The binary search also
    /// keeps narrow, independently wrapped cells independent of match count.
    fn hit_spans(&self, line: &kern_layout::LineBox, stops: Option<&LineStops>) -> Vec<HitSpan> {
        let mut hits = Vec::new();
        let (Some(find), Some(stops)) = (&self.find, stops) else {
            return hits;
        };
        let mut matches = find.state.intersecting(line.source.clone()).peekable();
        if matches.peek().is_none() {
            return hits;
        }
        let layout = self.state.layout();
        let Some(map) = layout.block_display_map(line.block) else {
            return hits;
        };
        let active = find.state.active_index();
        for (index, m) in matches {
            let clipped = m.start.max(line.source.start)..m.end.min(line.source.end);
            if clipped.is_empty() {
                continue;
            }
            let mut display = map.source_range_to_display(clipped.clone(), Affinity::After);
            // Widgets are atomic, like the selection geometry: a match
            // that merely starts or ends inside one does not claim its
            // display width; a fully covered widget is included.
            let block_start = map.block().start;
            let display_base = map.display().start;
            let widget_at = |source: usize| {
                let entry = &map.entries()[map.entry_at_source(source)?];
                if !matches!(&entry.kind, DisplayKind::Widget { .. }) {
                    return None;
                }
                Some((
                    block_start + entry.source.start..block_start + entry.source.end,
                    display_base + entry.display.start..display_base + entry.display.end,
                ))
            };
            if let Some((source, widget)) = widget_at(clipped.start) {
                if source.start < clipped.start && clipped.start < source.end {
                    display.start = display.start.min(widget.start);
                }
            }
            if let Some((source, widget)) = widget_at(clipped.end.saturating_sub(1)) {
                if source.start < clipped.end && clipped.end < source.end {
                    display.end = display.end.min(widget.start);
                }
            }
            let start = display
                .start
                .max(line.content_display.start)
                .min(line.content_display.end);
            let end = display.end.max(start).min(line.content_display.end);
            // Start: Before (the smallest preimage, never inside a
            // cluster). End: After - a match ending inside a shaped
            // cluster covers it whole, exactly like the caret cannot sit
            // inside one.
            if stops.is_bidirectional() {
                for x in stops.display_spans(start..end) {
                    hits.push(HitSpan {
                        x: line.x + x.start,
                        width: x.end - x.start,
                        active: active == Some(index),
                    });
                }
                continue;
            }
            let x0 = stops.x_at(start);
            let x1 = stops.x_at_with(end, Affinity::After);
            if x1 > x0 {
                hits.push(HitSpan {
                    x: line.x + x0,
                    width: x1 - x0,
                    active: active == Some(index),
                });
            }
        }
        hits
    }
}

/// A finite, non-negative dimension (`NaN` and infinities become 0).
fn sane(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// `text` shortened to at most `budget` pixels with a trailing ellipsis.
///
/// Measured with the frame's metrics: the painter draws with the same font
/// family, so the plan's budget is the panel's. An empty result means not even
/// the ellipsis fits.
fn elide<M: TextMetrics>(text: &str, budget: f32, metrics: &M) -> String {
    elide_measured(text, budget, |s| metrics.run_advance(s)).0
}

/// Return the measured width too so diagram paints do not shape a second time.
/// A partial glyph sequence cannot stand in for an extended grapheme.
fn elide_measured(text: &str, budget: f32, measure: impl Fn(&str) -> f32) -> (String, f32) {
    if !budget.is_finite() || budget <= 0.0 {
        return (String::new(), 0.);
    }
    let full = measure(text);
    if full <= budget {
        return (text.to_string(), full);
    }
    let mut width = measure("…");
    if width > budget {
        return (String::new(), 0.);
    }
    let mut out = String::new();
    for cluster in kern_core::buffer::graphemes(text) {
        let advance = measure(cluster);
        if width + advance > budget {
            break;
        }
        out.push_str(cluster);
        width += advance;
    }
    // Kerning across clusters can change the total of the shortened run.
    out.push('…');
    width = measure(&out);
    while width > budget && out.len() > '…'.len_utf8() {
        out.pop();
        let last = kern_core::buffer::grapheme_starts(&out)
            .next_back()
            .unwrap_or(0);
        out.truncate(last);
        out.push('…');
        width = measure(&out);
    }
    (out, width)
}

/// The label one overlay row paints.
///
/// Quick-open labels elide as a whole. An outline row's leading indentation is
/// capped at a third of the budget and the heading text gets the rest, so a
/// deep level in a narrow window shows some of its text instead of only spaces
/// and `…` (F-AR-003). The result never exceeds `budget`.
fn overlay_label(
    kind: PickerPage,
    item: &ListItem,
    budget: f32,
    measure: impl Fn(&str) -> f32 + Copy,
) -> String {
    if kind != PickerPage::Outline {
        return elide_measured(&item.label, budget, measure).0;
    }
    let indent_len = item.label.len() - item.label.trim_start_matches(' ').len();
    let (indent, text) = item.label.split_at(indent_len);
    let space = measure(" ");
    let count = if space > 0. {
        (budget / 3. / space).floor() as usize
    } else {
        0
    };
    let indent = &indent[..count.min(indent_len)];
    let available = (budget - measure(indent)).max(0.);
    format!("{}{}", indent, elide_measured(text, available, measure).0)
}

/// One message for a settings change's warnings, or `None` when there are none.
fn warning_message(warnings: &[ConfigWarning]) -> Option<String> {
    if warnings.is_empty() {
        None
    } else {
        Some(
            warnings
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}

/// A file command the shell owns before the view keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellAction {
    /// Insert or edit link.
    EditLink,
    /// Insert image.
    InsertImage,
    /// Zoom in.
    ZoomIn,
    /// Zoom out.
    ZoomOut,
    /// Reset zoom.
    ResetZoom,
    /// Choose font.
    ChooseFont,
    /// Start a new document (Ctrl+N).
    New,
    /// Save the document (Ctrl+S).
    Save,
    /// Save to a new path (Ctrl+Shift+S).
    SaveAs,
    /// Open another file (Ctrl+O).
    Open,
    /// Reload the open path (Ctrl+R), confirming unsaved work.
    Reload,
    /// Enable or disable autosave for named documents.
    ToggleAutosave,
    /// Copy the selection (Ctrl+C).
    Copy,
    /// Copy selected source including hidden Markdown syntax.
    CopyMarkdown,
    /// Cut the selection (Ctrl+X).
    Cut,
    /// Paste from the clipboard (Ctrl+V).
    Paste,
    /// Paste only the clipboard's Unicode text (Ctrl+Shift+V).
    PastePlain,
    /// Open (or refocus) the find bar (Ctrl+F).
    Find,
    /// Show or hide the find bar's replacement row (Ctrl+H).
    Replace,
    /// Open the settings sheet (Ctrl+,).
    Settings,
    /// Open quick open (Ctrl+P).
    QuickOpen,
    /// Open the outline (Ctrl+Shift+O).
    Outline,
    /// Toggle literal Markdown in this window (Ctrl+Shift+M).
    ToggleSource,
    /// Switch between rendered and hybrid Markdown editing.
    ToggleReveal,
    /// Show or hide the native heading sidebar (Ctrl+Shift+B).
    ToggleSidebar,
    /// Open the command palette (Ctrl+Shift+P).
    Commands,
}

/// The shell shortcut a key press is, if any (Ctrl without Alt).
///
/// Shared by [`App::handle`] and the Win32 host so the shortcuts are decided in
/// one place.
pub fn shell_shortcut(key: KeyEvent) -> Option<ShellAction> {
    if !key.modifiers.ctrl || key.modifiers.alt {
        return None;
    }
    match key.key {
        // Shift is not an alias: Ctrl+Shift+N stays unbound for a future
        // "new window", like every neighbouring chord distinguishes it.
        Key::Char('n' | 'N') if !key.modifiers.shift => Some(ShellAction::New),
        Key::Char('s' | 'S') if key.modifiers.shift => Some(ShellAction::SaveAs),
        Key::Char('s' | 'S') => Some(ShellAction::Save),
        Key::Char('o' | 'O') if key.modifiers.shift => Some(ShellAction::Outline),
        Key::Char('b' | 'B') if key.modifiers.shift => Some(ShellAction::ToggleSidebar),
        Key::Char('m' | 'M') if key.modifiers.shift => Some(ShellAction::ToggleSource),
        Key::Char('r' | 'R') if key.modifiers.shift => Some(ShellAction::ToggleReveal),
        Key::Char('r' | 'R') => Some(ShellAction::Reload),
        Key::Char('a' | 'A') if key.modifiers.shift => Some(ShellAction::ToggleAutosave),
        Key::Char('o' | 'O') => Some(ShellAction::Open),
        Key::Char('c' | 'C') if key.modifiers.shift => Some(ShellAction::CopyMarkdown),
        Key::Char('c' | 'C') => Some(ShellAction::Copy),
        Key::Char('x' | 'X') if !key.modifiers.shift => Some(ShellAction::Cut),
        Key::Char('v' | 'V') if key.modifiers.shift => Some(ShellAction::PastePlain),
        Key::Char('v' | 'V') => Some(ShellAction::Paste),
        Key::Char('k' | 'K') if !key.modifiers.shift => Some(ShellAction::EditLink),
        Key::Char('i' | 'I') if key.modifiers.shift => Some(ShellAction::InsertImage),
        Key::Char('=' | '+') => Some(ShellAction::ZoomIn),
        Key::Char('-') => Some(ShellAction::ZoomOut),
        Key::Char('0') if !key.modifiers.shift => Some(ShellAction::ResetZoom),
        Key::Char('f' | 'F') if key.modifiers.shift => Some(ShellAction::ChooseFont),
        Key::Char('f' | 'F') => Some(ShellAction::Find),
        Key::Char('h' | 'H') => Some(ShellAction::Replace),
        Key::Char('p' | 'P') if key.modifiers.shift => Some(ShellAction::Commands),
        Key::Char('p' | 'P') => Some(ShellAction::QuickOpen),
        Key::Char(',') => Some(ShellAction::Settings),
        _ => None,
    }
}

/// Schemes a link may open with: the allowlist of [`Effect::OpenUrl`].
///
/// Local files never reach the OS opener. Relative document links use a
/// separate internal route with a document folder and a checked file.
pub const ALLOWED_LINK_SCHEMES: [&str; 3] = ["http", "https", "mailto"];

/// The scheme of `url` and the text after its colon.
fn split_scheme(url: &str) -> Option<(&str, &str)> {
    let url = url.trim();
    let colon = url.find(':')?;
    if url[..colon].chars().any(|ch| matches!(ch, '/' | '?' | '#')) {
        return None;
    }
    let scheme = &url[..colon];
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    chars
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
        .then(|| (scheme, &url[colon + 1..]))
}

/// The scheme of `url` (`https` in `https://example.com`), if it has one.
///
/// A scheme is an ASCII letter followed by letters, digits, `+`, `-` or `.`
/// up to a `:` that appears before any `/`, `?` or `#`. A relative path or a
/// bare host therefore has no scheme. Surrounding whitespace is ignored.
pub fn link_scheme(url: &str) -> Option<&str> {
    split_scheme(url).map(|(scheme, _)| scheme)
}

/// The policy verdict for one link destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkPolicy {
    /// An allowlisted scheme with the shape it needs.
    Allowed,
    /// No scheme at all: a relative path, a bare host or an empty string.
    NoScheme,
    /// A scheme outside [`ALLOWED_LINK_SCHEMES`].
    UnsupportedScheme,
    /// `http`/`https` without `://` and a non-empty host.
    MissingHost,
    /// `mailto` without a non-empty `local@domain` address.
    InvalidAddress,
    /// ASCII control characters, backslashes or interior whitespace: Win32
    /// would truncate at a NUL, and a backslash is not a URL separator.
    InvalidCharacters,
}

/// The policy verdict for `url`: the one table the allowlist and the refusal
/// message read.
///
/// `http`/`https` need `://` and a host; `mailto` needs an address; every
/// other scheme is unsupported; a URL with control characters, a backslash or
/// interior whitespace is refused before the scheme is even considered.
pub fn link_policy(url: &str) -> LinkPolicy {
    let url = url.trim();
    if url
        .chars()
        .any(|ch| ch.is_control() || ch == '\\' || ch.is_whitespace())
    {
        return LinkPolicy::InvalidCharacters;
    }
    let Some((scheme, rest)) = split_scheme(url) else {
        return LinkPolicy::NoScheme;
    };
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        let Some(after_slashes) = rest.strip_prefix("//") else {
            return LinkPolicy::MissingHost;
        };
        let authority = after_slashes.split(['/', '?', '#']).next().unwrap_or("");
        // A host is required; userinfo alone (`https://user@`) is not one.
        let host = authority.rsplit('@').next().unwrap_or(authority);
        if host.is_empty() || host.starts_with(':') {
            LinkPolicy::MissingHost
        } else {
            LinkPolicy::Allowed
        }
    } else if scheme.eq_ignore_ascii_case("mailto") {
        let address = rest.split('?').next().unwrap_or("");
        if valid_mail_address(address) {
            LinkPolicy::Allowed
        } else {
            LinkPolicy::InvalidAddress
        }
    } else {
        LinkPolicy::UnsupportedScheme
    }
}

/// Whether `url` passes [`link_policy`] (ASCII case-insensitive scheme).
pub fn link_scheme_allowed(url: &str) -> bool {
    link_policy(url) == LinkPolicy::Allowed
}

/// Whether `address` is a non-empty `local@domain` mail address.
fn valid_mail_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

/// The URL a link opens: its destination, with an email autolink's bare
/// address turned into a `mailto:` URL.
///
/// pulldown-cmark reports an email autolink's destination as the address
/// itself (`user@example.com`), which has no scheme for the OS to dispatch
/// on. Only an autolink is upgraded: its label is the address itself, while a
/// link such as `[icon](logo@2x.png)` has its own text and stays a (refused)
/// relative destination.
pub fn open_url_for(link: &LinkInfo) -> String {
    let destination = link_url(link).trim();
    if link_scheme(destination).is_none()
        && link.text == destination
        && looks_like_email(destination)
    {
        format!("mailto:{destination}")
    } else {
        destination.to_string()
    }
}

/// Whether `text` reads as one bare email address (`local@domain`).
fn looks_like_email(text: &str) -> bool {
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !text
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '/' | '\\'))
}

/// The status message for a destination the policy refuses, `None` when it
/// allows it.
fn refusal_message(url: &str, policy: LinkPolicy) -> Option<String> {
    let reason = match policy {
        LinkPolicy::Allowed => return None,
        LinkPolicy::NoScheme => "no scheme".to_string(),
        LinkPolicy::UnsupportedScheme => {
            format!("{} scheme", link_scheme(url).unwrap_or("unsupported"))
        }
        LinkPolicy::MissingHost => "missing host".to_string(),
        LinkPolicy::InvalidAddress => "invalid mail address".to_string(),
        LinkPolicy::InvalidCharacters => "invalid characters".to_string(),
    };
    Some(format!(
        "Cannot open this link ({reason}): only {} links open",
        ALLOWED_LINK_SCHEMES.join(", ")
    ))
}

/// Whether these modifiers are the link-click gesture: Ctrl without Alt or
/// Shift.
///
/// Ctrl+Shift+click still extends the selection and Ctrl+Alt is AltGr text, so
/// only plain Ctrl opens.
pub fn link_click_opens(modifiers: Modifiers) -> bool {
    modifiers.ctrl && !modifiers.alt && !modifiers.shift
}

/// One modal layer of the app, topmost first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModalLayer {
    /// The settings sheet: the topmost layer.
    Sheet,
    /// The list overlay: quick open, the outline or the command palette (one
    /// slot).
    Picker,
}

/// The modal layer that owns `event`, if any.
///
/// The single routing table (F-TR-005): the sheet is topmost, so it owns every
/// modal event before the list overlay - editor input and the overlay's own
/// events alike (the sheet drops the latter). With the sheet closed, the
/// overlay's events go to it (which opens, switches or is a no-op) and editor
/// input goes to it while it is open. Quick open and the outline share the one
/// overlay layer; whichever page is open owns the keyboard.
fn modal_target(event: &Event, sheet_open: bool, picker_open: bool) -> Option<ModalLayer> {
    let overlay_event = event.is_overlay_event();
    if sheet_open && (modal_captures(event) || overlay_event) {
        return Some(ModalLayer::Sheet);
    }
    if overlay_event || (picker_open && modal_captures(event)) {
        return Some(ModalLayer::Picker);
    }
    None
}

/// Whether a modal overlay (the settings sheet or the list overlay) takes this
/// event before the editor.
///
/// Both are modal for editor input - keys, text, composition, clipboard,
/// mouse, scrolling and find-bar commands - while the file lifecycle (resize,
/// focus, DPI, save confirmations, dialogs, close) keeps running. Precedence
/// between the layers is [`modal_target`]'s.
fn modal_captures(event: &Event) -> bool {
    matches!(
        event,
        Event::Key(_)
            | Event::Text(_)
            | Event::Accessible(_)
            | Event::CorrectSpelling(_)
            | Event::CopyCode(_)
            | Event::Composition(_)
            | Event::Clipboard(_)
            | Event::ClipboardMarkdown(..)
            | Event::Mouse(_)
            | Event::LinkClick { .. }
            | Event::LinkEdited(_, _)
            | Event::Wheel(_)
            | Event::PanTable { .. }
            | Event::ScrollBar(_)
            | Event::Copy
            | Event::Cut
            | Event::CutCopied(_)
            | Event::FragmentCopied(..)
            | Event::Paste
            | Event::FindOpen
            | Event::FindClose
            | Event::FindFocus(_)
            | Event::FindQueryChanged(_)
            | Event::FindToggleReplace
            | Event::FindReplaceChanged(_)
            | Event::FindReplaceOne
            | Event::FindReplaceAll
            | Event::FindCommand(_)
            | Event::FindNext
            | Event::FindPrev
    )
}

/// The first row of a `window`-row slice that keeps `selected` in view:
/// centered when possible, clamped to the ends.
fn window_start(selected: usize, len: usize, window: usize) -> usize {
    if window == 0 || len <= window {
        return 0;
    }
    selected.saturating_sub(window / 2).min(len - window)
}

/// Scrollbar metrics of `state`.
fn scroll_metrics<M: TextMetrics + Clone>(state: &EditorState<M>) -> ScrollMetrics {
    ScrollMetrics {
        position: state.scroll(),
        max: state.document_height(),
        page: state.viewport_height(),
    }
}

/// The title of a document at `path` with the given dirty flag.
fn title_for(path: Option<&Path>, dirty: bool, source_mode: bool) -> String {
    let name = path.and_then(Path::file_name).map_or_else(
        || "Untitled".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mark = if dirty { "*" } else { "" };
    let mode = if source_mode { " [Source]" } else { "" };
    format!("{mark}{name}{mode} - Kern")
}

#[derive(Default)]
struct FormulaPaint {
    rows: Vec<FormulaRow>,
    panel: Option<kern_view::Rect>,
}

struct FormulaRow {
    y: f32,
    height: f32,
    baseline: f32,
    run: TextRun,
}

/// Build the text runs, image paints and diagram paints of one visual line
/// from the layout's caret stops.
///
/// Every segment between two stops is one atom (a shaped cluster, a tab, a
/// widget) at the exact x and width the layout measured - the same walk hit
/// testing uses, never a per-char re-measure. Segments are merged into runs by
/// style; hidden runs have no display width and produce nothing.
///
/// A widget is atomic: an image with a wired [`ImageStore`] and a decodable
/// file becomes an [`ImagePaint`] over its whole cell (no text run), a failed
/// one becomes its placeholder text, and with no store at all it stays the
/// `U+FFFC` placeholder the pre-image renderer drew. A Mermaid widget is
/// re-laid out with the same metrics and width cap the layout sized it with,
/// so its painted geometry is exactly the reserved cell.
fn line_runs<M: TextMetrics + Clone>(
    state: &EditorState<M>,
    line: &kern_layout::LineBox,
    line_y: f32,
    stops: Option<&kern_view::LineStops>,
    formulas: &mut FormulaPaint,
    images: Option<&ImageStore>,
    syntax: &mut crate::syntax::Highlight,
) -> (Vec<TextRun>, Vec<ImagePaint>, Vec<DiagramPaint>) {
    let Some(stops) = stops else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let layout = state.layout();
    let Some(map) = layout.block_display_map(line.block) else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let start_x = line.x;
    // The block base style is the other half of every run's shaping style:
    // layout measured the run with `base.union(inline)`, so paint must shape
    // it with the same value.
    let base = layout
        .block_base_style(line.block)
        .unwrap_or(ShapeStyle::REGULAR);
    let table = state.metrics().document_layout()
        && state.index().blocks()[line.block].semantic_leaf() == BlockKind::Table;
    let fit = table && layout.table_width(line.block).is_some();
    let base = if fit && line.line == 0 && state.index().blocks()[line.block].starts_block() {
        base.with_bold(true)
    } else {
        base
    };
    let source = map.source_text();
    let block_start = map.block().start;
    let code = state.metrics().document_layout()
        && state.index().blocks()[line.block].semantic_leaf() == BlockKind::FencedCode;
    if code {
        syntax.for_fragment(state.index(), line.block, block_start, source);
    }
    let mut runs: Vec<TextRun> = Vec::new();
    let mut painted: Vec<ImagePaint> = Vec::new();
    let mut diagrams: Vec<DiagramPaint> = Vec::new();
    let mut remaining = stops.stops();
    while let Some(segment) = LineStops::take_segment(&mut remaining) {
        // The line owns its break in `display` but not in `content_display`:
        // the break segment has zero advance and is not drawn.
        if segment.display.start >= line.content_display.end {
            break;
        }
        if segment.display.end <= line.content_display.start {
            continue;
        }
        let Some(entry_index) = map.entry_at_source(segment.source.start) else {
            continue;
        };
        let entry = &map.entries()[entry_index];
        match &entry.kind {
            DisplayKind::Text { styles } => {
                let marker = table && styles.contains(kern_core::StyleSet::MARKER);
                let local = segment.source.start - block_start;
                if marker && &source[local..segment.source.end - block_start] == "|" {
                    if fit && !state.reveal_syntax() {
                        continue;
                    }
                    // Padding belongs to the separator's advance so the next
                    // cell always begins at the same stop. Draw at its end.
                    let width = state.metrics().advance('|').min(segment.advance);
                    runs.push(TextRun {
                        x: start_x + segment.x + segment.advance - width,
                        width,
                        text: "|".to_owned(),
                        style: Style::from_set(*styles),
                        shape: base,
                    });
                    continue;
                }
                let fallback = Style::from_set(*styles);
                let (style, limit) = if code && !styles.contains(kern_core::StyleSet::MARKER) {
                    syntax.span(local, entry.source.end, fallback)
                } else {
                    (fallback, entry.source.end)
                };
                let run = start_text(
                    &mut runs,
                    start_x + segment.x,
                    segment.advance,
                    style,
                    ShapeStyle {
                        rtl: segment.rtl,
                        ..base.union(ShapeStyle::from_set(*styles))
                    },
                );
                // One contiguous color span uses one style. Preserve the order
                // of floating-point additions and the same join tolerance,
                // but find the entry once and append its text in one copy.
                let mut end = segment.source.end;
                if !marker {
                    let limit = block_start + limit;
                    // All stops within this span share a style. Walk
                    // adjacent pen positions directly. A duplicate display
                    // offset is hidden Markdown or a direction boundary.
                    while let [a, b, ..] = remaining {
                        if b.source > limit
                            || a.display == b.display
                            || a.display >= line.content_display.end
                        {
                            break;
                        }
                        if segment.rtl {
                            if b.x >= a.x || (run.x - (start_x + b.x + (a.x - b.x))).abs() >= 0.05 {
                                break;
                            }
                            run.x = start_x + b.x;
                            run.width += a.x - b.x;
                        } else {
                            if b.x < a.x || (run.x + run.width - (start_x + a.x)).abs() >= 0.05 {
                                break;
                            }
                            run.width += b.x - a.x;
                        }
                        end = b.source;
                        remaining = &remaining[1..];
                    }
                }
                run.text.push_str(&source[local..end - block_start]);
            }
            DisplayKind::Math { styles, text } => {
                // Long formulas still have just two caret stops. Their
                // internal rows need independent baselines. Jump directly
                // to the visible rows, even in very long equations.
                if let Some(rows) = layout.formula_lines(line.block, segment.source.start) {
                    let em = state.metrics().line_height();
                    let shape = base.union(ShapeStyle::from_set(*styles));
                    let geometry = kern_layout::FormulaGeometry::new(segment.advance, em, shape);
                    let height = geometry.leading;
                    let left = start_x + segment.x;
                    let top = line_y + geometry.top;
                    if shape.math_panel {
                        formulas.panel = Some(kern_view::Rect::new(
                            left,
                            line_y,
                            segment.advance,
                            geometry.top + height * rows.len() as f32 + geometry.bottom,
                        ));
                    }
                    let first = ((-top / height).floor().max(0.) as usize).min(rows.len());
                    for (i, row) in rows.iter().enumerate().skip(first) {
                        let y = top + i as f32 * height;
                        if y >= state.viewport_height() {
                            break;
                        }
                        if row.text.is_empty() {
                            continue;
                        }
                        let x = if shape.math_panel {
                            left + ((segment.advance - row.width) / 2.).max(0.)
                        } else {
                            left
                        };
                        formulas.rows.push(FormulaRow {
                            y,
                            height,
                            baseline: state.metrics().ascent() * shape.scale(),
                            run: TextRun {
                                x,
                                width: row.width,
                                text: text[row.text.clone()].to_owned(),
                                style: Style::from_set(*styles),
                                shape,
                            },
                        });
                    }
                    continue;
                }
                // Stops use absolute display offsets. A retained block's
                // entries stay local even when earlier Unicode text shifts.
                let display_base = map.display().start;
                debug_assert!(
                    segment.display.start >= display_base + entry.display.start
                        && segment.display.end <= display_base + entry.display.end,
                    "math segment outside its entry"
                );
                start_text(
                    &mut runs,
                    start_x + segment.x,
                    segment.advance,
                    Style::from_set(*styles),
                    base.union(ShapeStyle::from_set(*styles)),
                )
                .text
                .push_str(text);
            }
            DisplayKind::Widget { widget, .. } => match widget.as_ref() {
                WidgetKind::Image { alt, .. } => {
                    // Paint draws exactly what layout measured: the cell comes
                    // from the stops, the pixels from the layout snapshot. A
                    // file that changed since then is not re-decoded here.
                    match images.and_then(|store| store.layout_image(widget)) {
                        Some((source, image)) => painted.push(ImagePaint {
                            rect: kern_view::Rect::new(
                                start_x + segment.x,
                                line_y,
                                segment.advance.max(0.0),
                                segment.widget_height.max(0.0).min(line.height),
                            ),
                            source: source.display().to_string(),
                            alt: alt.clone(),
                            image,
                        }),
                        None => runs.push(TextRun {
                            x: start_x + segment.x,
                            width: segment.advance,
                            // The placeholder is measured in the regular
                            // style even on a heading line, so shape it the
                            // same way or its glyphs overflow the reserved
                            // advance.
                            text: if images.is_some() {
                                placeholder_text(widget)
                            } else {
                                "\u{FFFC}".to_string()
                            },
                            style: Style::Widget,
                            shape: images.map_or(base, |_| ShapeStyle::REGULAR),
                        }),
                    }
                }
                WidgetKind::Mermaid { diagram } => {
                    if let Some(image) = images.and_then(|s| s.official_image(diagram, true)) {
                        painted.push(ImagePaint {
                            rect: kern_view::Rect::new(
                                start_x + segment.x,
                                line_y,
                                segment.advance.max(0.),
                                segment.widget_height.max(0.).min(line.height),
                            ),
                            source: image.path.display().to_string(),
                            alt: "Mermaid diagram".to_owned(),
                            image,
                        });
                        continue;
                    }
                    let layout = images.map_or_else(
                        || {
                            std::rc::Rc::new(kern_layout::layout_diagram(
                                diagram,
                                state.metrics(),
                                kern_layout::MAX_DIAGRAM_WIDTH,
                            ))
                        },
                        |store| store.diagram_layout(state.metrics(), diagram),
                    );
                    diagrams.push(diagram_paint(
                        state.metrics(),
                        &layout,
                        state.viewport_height(),
                        start_x + segment.x,
                        line_y,
                        segment.advance,
                        segment.widget_height.min(line.height),
                    ));
                }
            },
            DisplayKind::Hidden(_) | DisplayKind::LineBreak | DisplayKind::MarkdownBreak { .. } => {
            }
        }
    }
    (runs, painted, diagrams)
}

/// The paint geometry of one Mermaid widget: the same deterministic layout
/// the widget sized with, translated into window space.
fn diagram_paint<M: TextMetrics>(
    metrics: &M,
    layout: &kern_layout::DiagramLayout,
    viewport: f32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> DiagramPaint {
    let cell = kern_view::Rect::new(x, y, width.max(0.0), height.max(0.0));
    let mut nodes = Vec::with_capacity(layout.nodes.len());
    let mut labels = Vec::new();
    for node in &layout.nodes {
        let rect = kern_view::Rect::new(
            x + node.rect.x,
            y + node.rect.y,
            node.rect.width,
            node.rect.height,
        );
        nodes.push(DiagramNodePaint {
            rect,
            shape: match node.shape {
                kern_core::mermaid::NodeShape::Rectangle => DiagramShape::Rectangle,
                kern_core::mermaid::NodeShape::Rounded => DiagramShape::Rounded,
                kern_core::mermaid::NodeShape::Diamond => DiagramShape::Diamond,
            },
        });
        for label in &node.labels {
            // Subtract in the diagram's local space. Adding a large origin
            // first can round an exact-fit label just below its width.
            let remaining = node.rect.right() - label.x - 2.0;
            push_diagram_label(&mut labels, metrics, x, y, label, remaining, false);
        }
    }
    let mut edges = Vec::with_capacity(layout.guides.len() + layout.edges.len());
    for points in &layout.guides {
        edges.push(DiagramEdgePaint {
            points: points
                .iter()
                .map(|p| kern_layout::Point::new(x + p.x, y + p.y))
                .collect(),
            arrow: false,
            dotted: true,
            thick: false,
        });
    }
    let mono = layout.nodes.is_empty();
    let shape = if mono {
        ShapeStyle::MONOSPACE
    } else {
        ShapeStyle::REGULAR
    };
    // A source panel can be many screens tall. Its labels are sorted
    // by vertical position, so only shape the ones that can be painted.
    let line_height = metrics.line_height();
    let first = layout
        .text
        .partition_point(|label| y + label.y + line_height < 0.0);
    for line in layout.text[first..]
        .iter()
        .take_while(|line| y + line.y <= viewport)
    {
        if line.text.is_empty() {
            continue;
        }
        let max = (width - line.x).min(line.max_width).max(0.);
        let shaped = metrics.shape_styled(&line.text, shape);
        let (text, width) = if shaped.advance <= max + 0.05 {
            (line.text.clone(), shaped.advance)
        } else {
            let mut advance = 0.0;
            let mut end = 0;
            for cluster in shaped.clusters {
                if advance + cluster.advance > max + 0.05 {
                    break;
                }
                advance += cluster.advance;
                end = cluster.range.end;
            }
            (line.text.get(..end).unwrap_or_default().to_owned(), advance)
        };
        labels.push(DiagramLabelPaint {
            x: x + line.x,
            y: y + line.y,
            width,
            text,
            edge: !mono,
            mono,
        });
    }
    for edge in &layout.edges {
        edges.push(DiagramEdgePaint {
            points: edge
                .points
                .iter()
                .map(|point| kern_layout::Point::new(x + point.x, y + point.y))
                .collect(),
            arrow: edge.arrow,
            dotted: edge.style == kern_core::mermaid::EdgeStyle::Dotted,
            thick: edge.style == kern_core::mermaid::EdgeStyle::Thick,
        });
        if let Some(label) = &edge.label {
            // The geometry can shrink while the font stays readable. Keep
            // labels inside the cell and stop at the next occupied rectangle.
            let left = x + label.x;
            let top = y + label.y;
            let height = metrics.line_height();
            if left < cell.x || top < cell.y || top + height > cell.bottom() {
                continue;
            }
            let occupied = nodes.iter().map(|node| node.rect).chain(
                labels
                    .iter()
                    .filter(|label| label.edge)
                    .map(|label| kern_view::Rect::new(label.x, label.y, label.width, height)),
            );
            let limit = occupied
                .filter(|r| r.bottom() > top && r.y < top + height && r.right() > left)
                .map(|r| r.x - 2.0)
                .fold(cell.right(), f32::min);
            push_diagram_label(&mut labels, metrics, x, y, label, limit - left, true);
        }
    }
    DiagramPaint {
        rect: cell,
        nodes,
        edges,
        labels,
    }
}

/// Push one diagram label, elided to `budget` pixels.
fn push_diagram_label<M: TextMetrics>(
    labels: &mut Vec<DiagramLabelPaint>,
    metrics: &M,
    origin_x: f32,
    origin_y: f32,
    label: &kern_layout::LabelLine,
    budget: f32,
    edge: bool,
) {
    let (text, width) = elide_measured(&label.text, budget.min(label.max_width), |s| {
        kern_layout::text_advance(metrics, s, 0.0)
    });
    if text.is_empty() {
        return;
    }
    labels.push(DiagramLabelPaint {
        x: origin_x + label.x,
        y: origin_y + label.y,
        width,
        text,
        edge,
        mono: false,
    });
}

/// Append `text` to the last run when the style matches, else start a run.
fn start_text(
    runs: &mut Vec<TextRun>,
    x: f32,
    advance: f32,
    style: Style,
    shape: ShapeStyle,
) -> &mut TextRun {
    let join = runs.last().is_some_and(|last| {
        last.style == style
            && last.shape == shape
            && if shape.rtl {
                (last.x - (x + advance)).abs() < 0.05
            } else {
                (last.x + last.width - x).abs() < 0.05
            }
    });
    if !join {
        runs.push(TextRun {
            x,
            width: 0.,
            text: String::new(),
            style,
            shape,
        });
    }
    let run = runs.last_mut().expect("new or continuing text run");
    if shape.rtl {
        run.x = x;
    }
    run.width += advance;
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::MockMetrics;

    #[test]
    fn shortened_diagram_labels_never_split_a_grapheme() {
        let metrics = MockMetrics::monospace();
        for part in ["e\u{301}", "각", "🇰🇷", "👩‍💻"] {
            let text = format!("A{part}BCD");
            let prefix = format!("A{part}…");
            let width = kern_layout::text_advance(&metrics, &prefix, 0.0);
            let measure = |s: &str| kern_layout::text_advance(&metrics, s, 0.);
            assert_eq!(elide_measured(&text, width - 1.0, measure).0, "A…");
            assert_eq!(
                elide_measured(&text, width, measure),
                (prefix.clone(), width)
            );
            assert_eq!(elide(&text, width - 1.0, &metrics), "A…");
            assert_eq!(elide(&text, width, &metrics), prefix);
        }
    }

    /// The `ClosePicker` command really closes an open overlay.
    ///
    /// The palette's accept already closes the page before the command runs,
    /// so a test through the palette cannot tell a working arm from a deleted
    /// one - this dispatches directly while the overlay is still open.
    #[test]
    fn close_picker_command_closes_an_open_overlay() {
        let mut app = App::from_text(MockMetrics::monospace(), "hello", 400.0, 240.0);
        app.handle(Event::CommandPaletteRequested);
        assert!(app.picker_open(), "the palette is open");
        let mut effects = Vec::new();
        app.run_command(Action::ClosePicker, &mut effects);
        assert!(!app.picker_open(), "the command closed the overlay");
        assert!(effects.contains(&Effect::Repaint), "{effects:?}");
        // Nothing left to close: a second dispatch is a no-op, not a panic.
        let mut effects = Vec::new();
        app.run_command(Action::ClosePicker, &mut effects);
        assert!(effects.is_empty(), "{effects:?}");
    }

    /// An unchanged settings event still repairs a palette that drifted from
    /// the theme invariant instead of leaving the sheet's label and the paint
    /// disagreeing.
    #[test]
    fn an_unchanged_settings_event_repairs_a_drifted_palette() {
        let mut app = App::from_text(MockMetrics::monospace(), "hello", 400.0, 240.0);
        let dark = Config {
            theme: ThemeChoice::Dark,
            ..Config::default()
        };
        app.handle(Event::SettingsChanged(dark.clone()));
        assert_eq!(*app.palette(), Palette::DARK);
        // Simulate a drifted palette (the old unconditional host assignment).
        app.palette = Palette::HIGH_CONTRAST;
        let effects = app.handle(Event::SettingsChanged(dark.clone()));
        assert!(
            effects.contains(&Effect::SetPalette(Palette::DARK)),
            "{effects:?}"
        );
        assert!(effects.contains(&Effect::Repaint), "{effects:?}");
        assert_eq!(*app.palette(), Palette::DARK);
        // Consistent again: the same event is a no-op.
        assert!(app.handle(Event::SettingsChanged(dark)).is_empty());
    }
}
