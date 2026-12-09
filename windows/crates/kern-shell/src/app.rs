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
//! [`Effect::ConfirmDiscard`]; closing the window emits [`Effect::ConfirmClose`]
//! and [`Event::CloseConfirmed`] carries the save/discard/cancel answer. A close
//! approved for save happens only once the document is clean, and a Save As
//! chosen while a write is in flight is queued: the document moves to the new
//! path only when the write there succeeds.

use std::ops::Range;
use std::path::{Path, PathBuf};

use kern_core::DisplayKind;
use kern_view::{
    keymap, Affinity, BlockIndex, Command, EditOutcome, EditorState, Key, KeyEvent, TextMetrics,
};

use crate::paint::{LinePaint, PaintPlan, Style, TextRun};
use crate::PlatformMetrics;

/// One input to the app, translated from a host message.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A key press (the host's `WM_KEYDOWN`/`WM_SYSKEYDOWN`).
    Key(KeyEvent),
    /// Trusted text commit (IME, paste, tests): inserted verbatim, not a key.
    Text(String),
    /// The client area changed size.
    Resize {
        /// Client width in pixels.
        width: f32,
        /// Client height in pixels.
        height: f32,
    },
    /// A wheel scroll in pixels; positive scrolls down.
    Wheel(f32),
    /// Save the document: write it, or ask for a path first (Ctrl+S).
    Save,
    /// The host wrote the pending save successfully.
    Saved,
    /// The host could not write the pending save.
    SaveFailed(String),
    /// Ask the host for a file to open (Ctrl+O).
    OpenRequested,
    /// The open dialog returned: a path, or `None` when cancelled.
    OpenPath(Option<PathBuf>),
    /// Open a file directly, asking first when the document is dirty.
    Open(PathBuf),
    /// Open a file, discarding unsaved edits (the confirmed answer).
    OpenDiscarding(PathBuf),
    /// Ask the host for a path to save to (Ctrl+Shift+S, or Save with no path).
    SaveAsRequested,
    /// The save-as dialog returned: a path, or `None` when cancelled.
    SaveAsPath(Option<PathBuf>),
    /// The user asked to close the window (the host's `WM_CLOSE`).
    Close,
    /// The answer to [`Effect::ConfirmClose`].
    CloseConfirmed(CloseChoice),
    /// Quit now, discarding unsaved edits (the answer once the user has
    /// confirmed).
    Quit,
}

/// What the user chose when asked about unsaved work before closing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseChoice {
    /// Save first, then close.
    Save,
    /// Close and lose the changes.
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

/// One thing the host must do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Repaint the client area.
    Repaint,
    /// Write the document to the path; the host confirms with
    /// [`Event::Saved`] or [`Event::SaveFailed`].
    Save(PathBuf),
    /// Show the open dialog; the host returns [`Event::OpenPath`].
    OpenDialog,
    /// Show the save-as dialog; the host returns [`Event::SaveAsPath`].
    SaveAsDialog,
    /// Set the window title.
    SetTitle(String),
    /// Show a message to the user.
    ShowError(String),
    /// Ask the user before discarding unsaved work; on yes the host sends
    /// [`Event::OpenDiscarding`].
    ConfirmDiscard(Discard),
    /// Ask save/discard/cancel before closing; the host sends
    /// [`Event::CloseConfirmed`] with the answer.
    ConfirmClose,
    /// Close the window now.
    Close,
}

/// The editor application: document, caret, scroll, file and window size.
///
/// `M` is the text metrics: [`PlatformMetrics`] (GDI on Windows, mock on the
/// host) by default; tests instantiate it with
/// [`MockMetrics`](kern_view::MockMetrics).
pub struct App<M: TextMetrics = PlatformMetrics> {
    state: EditorState<M>,
    path: Option<PathBuf>,
    dirty: bool,
    error: Option<String>,
    /// The title last reported to the host, so effects carry only changes.
    reported_title: String,
    /// The write the host has not confirmed yet.
    pending_save: Option<PendingSave>,
    /// The document text at the last confirmed save (the save point).
    saved_text: String,
    /// Close the window once the pending save is confirmed (the close prompt
    /// answered "save").
    close_after_save: bool,
}

/// A write the host has not confirmed yet.
struct PendingSave {
    /// The document text being written: on success it becomes the save point.
    text: String,
    /// Where the host is writing. Committed to [`App`]'s path on success.
    path: PathBuf,
    /// A Save As path chosen while this write was in flight: written after
    /// this one confirms.
    next_path: Option<PathBuf>,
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
        let state = EditorState::new(BlockIndex::new(text), width, height, metrics);
        let reported_title = title_for(None, false);
        Self {
            state,
            path: None,
            dirty: false,
            error: None,
            reported_title,
            pending_save: None,
            saved_text: text.to_string(),
            close_after_save: false,
        }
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
        Ok(app)
    }

    /// Replace the document with the contents of `path`.
    pub fn open_path(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)?;
        self.open_text(path.to_path_buf(), &text);
        Ok(())
    }

    /// Replace the document with `text`, remembering `path` as its file.
    ///
    /// `text` becomes the save point: the document is clean until edited.
    /// This emits no effects and does not update the host's window title - an
    /// embedder calling it directly must repaint and retitle (the next
    /// [`App::handle`] also reports the title change).
    pub fn open_text(&mut self, path: PathBuf, text: &str) {
        let width = self.state.width();
        let height = self.state.viewport_height();
        let metrics = self.state.metrics().clone();
        self.state = EditorState::new(BlockIndex::new(text), width, height, metrics);
        self.path = Some(path);
        self.dirty = false;
        self.error = None;
        self.pending_save = None;
        self.saved_text = text.to_string();
        self.close_after_save = false;
    }

    // -- accessors ---------------------------------------------------------

    /// The editor state.
    pub fn state(&self) -> &EditorState<M> {
        &self.state
    }

    /// The editor state, for a host that needs a view setter the app does not
    /// wrap (M0: sealing the history on focus loss).
    pub fn state_mut(&mut self) -> &mut EditorState<M> {
        &mut self.state
    }

    /// The whole document text.
    pub fn text(&self) -> String {
        self.state.text()
    }

    /// The file the document was opened from, if any.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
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
        title_for(self.path.as_deref(), self.dirty)
    }

    // -- event handling ----------------------------------------------------

    /// Handle one event and return the effects the host must apply.
    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::Key(key) => self.handle_key(key, &mut effects),
            Event::Text(text) => {
                let outcome = self.state.apply(Command::Insert(text));
                self.note_outcome(outcome, &mut effects);
            }
            Event::Resize { width, height } => {
                // Each dimension is applied independently: a zero height hides
                // everything but does not make the width unknown.
                let mut changed = false;
                if width.is_finite() && width > 0.0 && width != self.state.width() {
                    self.state.apply(Command::SetWidth(width));
                    changed = true;
                }
                if height.is_finite() && height >= 0.0 && height != self.state.viewport_height() {
                    self.state.apply(Command::SetViewportHeight(height));
                    changed = true;
                }
                if changed {
                    effects.push(Effect::Repaint);
                }
            }
            Event::Wheel(delta) => {
                let outcome = self.state.apply(Command::Scroll(delta));
                self.note_outcome(outcome, &mut effects);
            }
            Event::Save => self.save(&mut effects),
            Event::Saved => {
                if let Some(pending) = self.pending_save.take() {
                    // The save point is the text the host wrote, not the text
                    // now: edits made while the write was in flight stay dirty.
                    self.saved_text = pending.text;
                    self.error = None;
                    self.refresh_dirty();
                    if let Some(next) = pending.next_path {
                        // A Save As chosen during the write: write there next.
                        // The document keeps its path until that succeeds.
                        self.begin_save(next, &mut effects);
                    } else {
                        // The document is the file that was actually written.
                        self.path = Some(pending.path);
                        if self.close_after_save {
                            if self.dirty {
                                // Edits arrived during the write: ask again
                                // instead of closing over them.
                                self.close_after_save = false;
                                effects.push(Effect::ConfirmClose);
                            } else {
                                self.close_after_save = false;
                                effects.push(Effect::Close);
                            }
                        }
                    }
                }
            }
            Event::SaveFailed(message) => {
                // Only the save this failure belongs to may change state; a
                // stale failure is ignored. A queued Save As path is dropped:
                // the document keeps the path whose write failed.
                if self.pending_save.take().is_some() {
                    self.close_after_save = false;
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
            Event::Open(path) => self.open_or_confirm(path, &mut effects),
            Event::OpenDiscarding(path) => self.load_path(&path, &mut effects),
            Event::SaveAsRequested => effects.push(Effect::SaveAsDialog),
            Event::SaveAsPath(path) => match path {
                Some(path) => match &mut self.pending_save {
                    // A write is in flight: queue the path. The document never
                    // points at a file it did not save.
                    Some(pending) => pending.next_path = Some(path),
                    None => self.begin_save(path, &mut effects),
                },
                // Cancelled: nothing changes, and a close waiting on the
                // save-as is abandoned with it.
                None => self.close_after_save = false,
            },
            Event::Close => {
                if self.dirty {
                    effects.push(Effect::ConfirmClose);
                } else {
                    effects.push(Effect::Close);
                }
            }
            Event::CloseConfirmed(choice) => match choice {
                CloseChoice::Save => {
                    self.close_after_save = true;
                    self.save(&mut effects);
                }
                CloseChoice::Discard => effects.push(Effect::Close),
                // The last answer wins: Cancel also abandons a close that an
                // earlier prompt started.
                CloseChoice::Cancel => self.close_after_save = false,
            },
            Event::Quit => effects.push(Effect::Close),
        }
        let title = self.title();
        if title != self.reported_title {
            self.reported_title = title.clone();
            // The title describes the state right now, and the effects that
            // follow can pump messages (dialogs) or dispatch confirmations
            // (`Saved`, `SaveFailed`) that produce a newer title. Applied
            // first, this one can never overwrite them.
            effects.insert(0, Effect::SetTitle(title));
        }
        effects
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
        match self.open_path(path) {
            // The title effect comes from the reconciliation in `handle`.
            Ok(()) => effects.push(Effect::Repaint),
            Err(error) => {
                let message = format!("Could not open {}: {error}", path.display());
                self.error = Some(message.clone());
                effects.push(Effect::ShowError(message));
            }
        }
    }

    /// One key press: the shell's own shortcuts first, then the pure keymap.
    fn handle_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>) {
        match shell_shortcut(key) {
            Some(ShellAction::Save) => self.save(effects),
            Some(ShellAction::SaveAs) => effects.push(Effect::SaveAsDialog),
            Some(ShellAction::Open) => effects.push(Effect::OpenDialog),
            None => {
                if let Some(command) = keymap(key) {
                    let outcome = self.state.apply(command);
                    self.note_outcome(outcome, effects);
                }
            }
        }
    }

    /// Re-derive the dirty flag after a document change and request a repaint
    /// when anything moved.
    fn note_outcome(&mut self, outcome: EditOutcome, effects: &mut Vec<Effect>) {
        if outcome.document_changed {
            self.refresh_dirty();
        }
        if outcome.needs_repaint() {
            effects.push(Effect::Repaint);
        }
    }

    /// Recompute [`App::is_dirty`] from the save point.
    ///
    /// The length check is the cheap path: almost every edit changes the byte
    /// length, so the full text is only materialized when a comparison could
    /// actually succeed (undo to the save point, retyping deleted text).
    fn refresh_dirty(&mut self) {
        self.dirty =
            self.state.byte_len() != self.saved_text.len() || self.state.text() != self.saved_text;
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
    /// write leaves the document where it was.
    fn begin_save(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        if self.pending_save.is_some() {
            // One write in flight: the confirmation of the first one decides.
            return;
        }
        self.pending_save = Some(PendingSave {
            text: self.state.text(),
            path: path.clone(),
            next_path: None,
        });
        effects.push(Effect::Save(path));
    }

    // -- painting ----------------------------------------------------------

    /// The frame to draw: the visible lines, their text runs and the caret.
    ///
    /// Only lines of the current viewport appear; coordinates are shifted by
    /// the scroll offset so the plan is directly drawable in window space. An
    /// empty document still paints one caret line - an editor always shows
    /// where typing will go.
    pub fn paint_plan(&self) -> PaintPlan {
        let layout = self.state.layout();
        let viewport = self.state.viewport();
        let top = viewport.top;
        let caret = self
            .state
            .caret_rect()
            .map(|rect| kern_view::Rect::new(rect.x, rect.y - top, rect.width, rect.height));
        let mut lines = Vec::new();
        for index in viewport.lines.clone() {
            let Some(line) = layout.line(index) else {
                continue;
            };
            let y = line.y - top;
            let caret =
                caret.filter(|caret| caret.y < y + line.height && caret.y + caret.height > y);
            lines.push(LinePaint {
                line: index,
                y,
                height: line.height,
                baseline: line.baseline,
                runs: line_runs(
                    &self.state,
                    line.block,
                    line.content_display.clone(),
                    line.x,
                ),
                caret,
            });
        }
        if lines.is_empty() && viewport.height > 0.0 && layout.line_count() == 0 {
            let height = self.state.metrics().line_height();
            lines.push(LinePaint {
                line: 0,
                y: 0.0,
                height,
                baseline: self.state.metrics().ascent(),
                runs: Vec::new(),
                caret: Some(kern_view::Rect::new(0.0, 0.0, 1.0, height)),
            });
        }
        PaintPlan {
            width: self.state.width(),
            height: viewport.height,
            lines,
        }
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

/// A file command the shell owns before the view keymap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellAction {
    /// Save the document (Ctrl+S).
    Save,
    /// Save to a new path (Ctrl+Shift+S).
    SaveAs,
    /// Open another file (Ctrl+O).
    Open,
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
        Key::Char('s' | 'S') if key.modifiers.shift => Some(ShellAction::SaveAs),
        Key::Char('s' | 'S') => Some(ShellAction::Save),
        Key::Char('o' | 'O') => Some(ShellAction::Open),
        _ => None,
    }
}

/// The title of a document at `path` with the given dirty flag.
fn title_for(path: Option<&Path>, dirty: bool) -> String {
    let name = path.and_then(Path::file_name).map_or_else(
        || "Untitled".to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    if dirty {
        format!("*{name} - Kern")
    } else {
        format!("{name} - Kern")
    }
}

/// Build the text runs of one visual line.
///
/// Only the entries intersecting `content_display` are visited (entries are
/// ordered by display offset), and each text entry is clipped to its visible
/// display range before the source is sliced, so the cost is proportional to
/// what is on the line, not to the block. Hidden entries take no space; a
/// widget takes its measured advance and one `U+FFFC` placeholder.
fn line_runs<M: TextMetrics + Clone>(
    state: &EditorState<M>,
    block: usize,
    content_display: Range<usize>,
    start_x: f32,
) -> Vec<TextRun> {
    let layout = state.layout();
    let Some(map) = layout.block_display_map(block) else {
        return Vec::new();
    };
    let buffer = state.index().text_buffer();
    let metrics = state.metrics();
    let display_base = map.display().start;
    let entries = map.entries();
    // First entry whose display range reaches the line; hidden entries have an
    // empty range and are skipped at the boundary.
    let first =
        entries.partition_point(|entry| display_base + entry.display.end <= content_display.start);
    let mut runs: Vec<TextRun> = Vec::new();
    let mut x = start_x;
    for entry in &entries[first..] {
        let entry_display = display_base + entry.display.start..display_base + entry.display.end;
        if entry_display.start >= content_display.end {
            break;
        }
        let start = entry_display.start.max(content_display.start);
        let end = entry_display.end.min(content_display.end);
        if start >= end {
            continue;
        }
        match &entry.kind {
            DisplayKind::Text { styles } => {
                let style = Style::from_set(*styles);
                // Clip in source coordinates: only the visible slice is
                // copied and iterated. The clamp keeps the slice inside this
                // entry - at a display offset shared with a hidden run the
                // Before affinity maps back into the hidden source.
                let entry_source =
                    map.block().start + entry.source.start..map.block().start + entry.source.end;
                let source_start = map
                    .display_to_source_with(start, Affinity::Before)
                    .clamp(entry_source.start, entry_source.end);
                let source_end = map
                    .display_to_source_with(end, Affinity::Before)
                    .clamp(entry_source.start, entry_source.end);
                let chars = buffer.byte_to_char(source_start)..buffer.byte_to_char(source_end);
                let text = buffer.slice(chars);
                for ch in text.chars() {
                    let advance = if ch == '\t' {
                        metrics.tab_advance(x)
                    } else {
                        metrics.advance(ch)
                    };
                    push_text(&mut runs, x, ch, advance, style);
                    x += advance;
                }
            }
            DisplayKind::Widget { widget, .. } => {
                let advance = metrics.widget_advance(widget);
                runs.push(TextRun {
                    x,
                    width: advance,
                    text: "\u{FFFC}".to_string(),
                    style: Style::Widget,
                });
                x += advance;
            }
            DisplayKind::Hidden | DisplayKind::LineBreak => {}
        }
    }
    runs
}

/// Append `ch` to the last run when the style matches, else start a run.
fn push_text(runs: &mut Vec<TextRun>, x: f32, ch: char, advance: f32, style: Style) {
    if let Some(last) = runs.last_mut() {
        if last.style == style {
            last.text.push(ch);
            last.width += advance;
            return;
        }
    }
    runs.push(TextRun {
        x,
        width: advance,
        text: ch.to_string(),
        style,
    });
}
