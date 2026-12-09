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
//! performs. The dirty flag is only cleared by a **confirmed** save
//! ([`Event::Saved`]), so a failed write never leaves a clean title over an
//! unsaved document; the host reports the failure with [`Event::SaveFailed`]
//! and the app shows exactly one error. Opening another file or closing the
//! window while dirty emits [`Effect::ConfirmDiscard`] instead of discarding
//! silently.
//!
//! The savepoint is the document text at the last save: undo/redo back to it
//! clears the dirty flag again.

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
    /// Save the document.
    Save,
    /// The host wrote the pending save successfully.
    Saved,
    /// The host could not write the pending save.
    SaveFailed(String),
    /// Open a file, asking first when the document is dirty.
    Open(PathBuf),
    /// Open a file, discarding unsaved edits (the confirmed answer).
    OpenDiscarding(PathBuf),
    /// The user asked to close the window.
    Close,
    /// Quit, discarding unsaved edits (the confirmed answer).
    Quit,
}

/// Unsaved work a confirmation would discard.
#[derive(Debug, Clone, PartialEq)]
pub enum Discard {
    /// Open this file instead.
    Open(PathBuf),
    /// Quit.
    Quit,
}

/// One thing the host must do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Repaint the client area.
    Repaint,
    /// Write the document to the path; the host confirms with
    /// [`Event::Saved`] or [`Event::SaveFailed`].
    Save(PathBuf),
    /// Set the window title.
    SetTitle(String),
    /// Show a message to the user.
    ShowError(String),
    /// Ask the user before discarding unsaved work; on yes the host sends the
    /// matching discarding event ([`Event::OpenDiscarding`] or [`Event::Quit`]).
    ConfirmDiscard(Discard),
    /// Quit the message loop.
    Quit,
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
    /// A save request whose write the host has not confirmed yet.
    pending_save: Option<PathBuf>,
    /// Hash of the document text at the last save (the savepoint).
    saved_hash: u64,
}

impl<M: TextMetrics + Clone> App<M> {
    /// An empty untitled document at `width` x `height`, measured with
    /// `metrics`.
    pub fn new(metrics: M, width: f32, height: f32) -> Self {
        Self::from_text(metrics, "", width, height)
    }

    /// A document over `text` at `width` x `height`, measured with `metrics`.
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
            saved_hash: text_hash(text),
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
    pub fn open_text(&mut self, path: PathBuf, text: &str) {
        let width = self.state.width();
        let height = self.state.viewport_height();
        let metrics = self.state.metrics().clone();
        self.state = EditorState::new(BlockIndex::new(text), width, height, metrics);
        self.path = Some(path);
        self.dirty = false;
        self.error = None;
        self.pending_save = None;
        self.saved_hash = text_hash(text);
        self.reported_title = self.title();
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

    /// Whether the document has unsaved changes.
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
                self.note_outcome(false, outcome, &mut effects);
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
                self.note_outcome(false, outcome, &mut effects);
            }
            Event::Save => self.save(&mut effects),
            Event::Saved => {
                if self.pending_save.take().is_some() {
                    self.dirty = false;
                    self.saved_hash = self.document_hash();
                    self.error = None;
                }
            }
            Event::SaveFailed(message) => {
                // Only the save this failure belongs to may change the dirty
                // flag; a stale failure is ignored.
                if self.pending_save.take().is_some() {
                    self.dirty = true;
                    self.error = Some(message.clone());
                    effects.push(Effect::ShowError(message));
                }
            }
            Event::Open(path) => {
                if self.dirty {
                    effects.push(Effect::ConfirmDiscard(Discard::Open(path)));
                } else {
                    self.load_path(&path, &mut effects);
                }
            }
            Event::OpenDiscarding(path) => self.load_path(&path, &mut effects),
            Event::Close => {
                if self.dirty {
                    effects.push(Effect::ConfirmDiscard(Discard::Quit));
                } else {
                    effects.push(Effect::Quit);
                }
            }
            Event::Quit => effects.push(Effect::Quit),
        }
        let title = self.title();
        if title != self.reported_title {
            self.reported_title = title.clone();
            effects.push(Effect::SetTitle(title));
        }
        effects
    }

    /// Open `path` through the app, reporting success or failure.
    fn load_path(&mut self, path: &Path, effects: &mut Vec<Effect>) {
        match self.open_path(path) {
            Ok(()) => {
                effects.push(Effect::Repaint);
                effects.push(Effect::SetTitle(self.title()));
            }
            Err(error) => {
                let message = format!("Could not open {}: {error}", path.display());
                self.error = Some(message.clone());
                effects.push(Effect::ShowError(message));
            }
        }
    }

    /// One key press: the shell's own shortcuts first, then the pure keymap.
    fn handle_key(&mut self, key: KeyEvent, effects: &mut Vec<Effect>) {
        if is_shell_shortcut(key) {
            self.save(effects);
            return;
        }
        if let Some(command) = keymap(key) {
            let savepoint = matches!(command, Command::Undo | Command::Redo);
            let outcome = self.state.apply(command);
            self.note_outcome(savepoint, outcome, effects);
        }
    }

    /// Track the dirty flag and request a repaint when anything moved.
    ///
    /// An undo/redo re-evaluates the savepoint (it may return to the saved
    /// text); every other edit is dirty.
    fn note_outcome(&mut self, savepoint: bool, outcome: EditOutcome, effects: &mut Vec<Effect>) {
        if outcome.document_changed {
            self.dirty = if savepoint {
                self.document_hash() != self.saved_hash
            } else {
                true
            };
        }
        if outcome.needs_repaint() {
            effects.push(Effect::Repaint);
        }
    }

    /// Seal the undo run and request a save; the dirty flag waits for the
    /// host's confirmation.
    fn save(&mut self, effects: &mut Vec<Effect>) {
        self.state.seal_history();
        match &self.path {
            Some(path) => {
                self.pending_save = Some(path.clone());
                effects.push(Effect::Save(path.clone()));
            }
            None => {
                let message = "No file path: Save As is not implemented".to_string();
                self.error = Some(message.clone());
                effects.push(Effect::ShowError(message));
            }
        }
    }

    /// Hash of the current document text (the savepoint comparison).
    fn document_hash(&self) -> u64 {
        text_hash(&self.state.text())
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

/// Whether the shell itself owns this key (Ctrl+S), before the view keymap.
///
/// Shared by [`App::handle`] and the Win32 host so the shortcut is decided in
/// one place.
pub fn is_shell_shortcut(key: KeyEvent) -> bool {
    key.modifiers.ctrl && !key.modifiers.alt && matches!(key.key, Key::Char('s' | 'S'))
}

/// FNV-1a over `text`: the savepoint identity.
fn text_hash(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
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
