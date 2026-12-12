//! New document: the Ctrl+N / palette action, the dirty prompt and its
//! save/discard/cancel answers, the reset semantics, and a seeded
//! reference-model sequence over the whole document lifecycle.
//!
//! The host is absent on purpose: the app is a state machine, so each test
//! drives it with the event a host would send and asserts the effects it would
//! execute.

mod common;

use common::{app_with, numbered_lines, scratch, type_text};
use kern_core::rng::SplitMix64;
use kern_shell::{
    command_for, shell_shortcut, Action, App, CompositionEvent, Config, ConfirmChoice, Discard,
    Effect, Encoding, Event, FileMeta, LineEnding, ShellAction,
};
use kern_view::{Caret, Key, KeyEvent, MockMetrics, Modifiers};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

/// Ctrl+N.
fn ctrl_n(app: &mut App<MockMetrics>) -> Vec<Effect> {
    app.handle(Event::Key(ctrl(Key::Char('n'))))
}

/// An app over a real file at `name` with `text`.
fn opened(name: &str, text: &str) -> (App<MockMetrics>, std::path::PathBuf) {
    let path = scratch(name);
    std::fs::write(&path, text).expect("write fixture");
    let app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open fixture");
    (app, path)
}

/// Assert the reset semantics of a brand-new document.
fn assert_fresh(app: &App<MockMetrics>) {
    assert_eq!(app.text(), "");
    assert_eq!(app.path(), None);
    assert_eq!(app.title(), "Untitled - Kern");
    assert_eq!(app.state().caret().offset, 0);
    assert!(app.state().selection().is_collapsed());
    assert!(!app.state().can_undo(), "the undo history is empty");
    assert!(!app.state().can_redo());
    assert_eq!(app.state().scroll(), 0.0);
    assert!(!app.is_dirty(), "the empty document is its own save point");
    assert_eq!(
        app.file_meta(),
        FileMeta {
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
        },
        "the file identity is the untitled default"
    );
}

// -- the action ------------------------------------------------------------

#[test]
fn ctrl_n_is_the_new_shell_action() {
    assert_eq!(shell_shortcut(ctrl(Key::Char('n'))), Some(ShellAction::New));
    assert_eq!(
        shell_shortcut(ctrl(Key::Char('N'))),
        Some(ShellAction::New),
        "the character case does not matter"
    );
    // A plain n is text, Alt is never a shell chord, and Ctrl+Shift+N is not
    // an alias of New.
    assert_eq!(shell_shortcut(KeyEvent::new(Key::Char('n'))), None);
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('n')).with(Modifiers::CTRL_SHIFT)),
        None,
        "Shift is distinguished, like every neighbouring chord"
    );
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('n')).with(Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::NONE
        })),
        None
    );

    let (mut app, _path) = opened("ctrl-n-title.md", "hello");
    let effects = ctrl_n(&mut app);
    assert_fresh(&app);
    assert!(effects.contains(&Effect::Repaint), "{effects:?}");
    assert!(
        effects.contains(&Effect::SetTitle("Untitled - Kern".into())),
        "the title follows the reset: {effects:?}"
    );
}

#[test]
fn the_palette_row_and_ctrl_n_dispatch_the_same_action() {
    let mut by_key = app_with("hello", 320.0, 120.0);
    let key_effects = ctrl_n(&mut by_key);

    let mut by_palette = app_with("hello", 320.0, 120.0);
    by_palette.handle(Event::CommandPaletteRequested);
    by_palette.handle(Event::OverlayQueryChanged("new".into()));
    assert_eq!(
        by_palette
            .command_palette()
            .expect("the palette is open")
            .selected_item()
            .map(|item| item.id.as_str()),
        Some(Action::New.id()),
        "the New row is selected"
    );
    let palette_effects = by_palette.handle(Event::OverlayAccept);

    // The same observable outcome: an empty untitled document, same title
    // effect. (The palette accept also closes the overlay, hence its extra
    // repaint.)
    assert_eq!(by_key.text(), by_palette.text());
    assert_eq!(by_key.path(), by_palette.path());
    assert_eq!(by_key.title(), by_palette.title());
    for effect in &key_effects {
        assert!(
            palette_effects.contains(effect),
            "{effect:?} missing from the palette path: {palette_effects:?}"
        );
    }
    assert_eq!(command_for(Action::New).detail, Some("Ctrl+N"));
}

// -- reset semantics -------------------------------------------------------

#[test]
fn new_from_a_clean_document_resets_every_observable() {
    // A long document so the old state is really scrolled, and an edit undone
    // so its history is non-empty... then New from the clean state.
    let mut app = app_with(&numbered_lines(100), 320.0, 120.0);
    app.state_mut().scroll_to(200.0);
    assert!(app.state().scroll() > 0.0, "the fixture scrolls");

    let effects = app.handle(Event::New);
    assert_fresh(&app);
    assert!(
        !effects.contains(&Effect::ConfirmNew),
        "a clean document asks nothing: {effects:?}"
    );
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::SetScrollInfo(metrics) if metrics.position == 0.0)
        ),
        "the scrollbar returns to the top: {effects:?}"
    );

    // The save point is empty: typing is dirty, undoing back is clean and the
    // history started from nothing.
    type_text(&mut app, "x");
    assert!(app.is_dirty());
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "");
    assert!(!app.is_dirty());
    assert!(!app.state().can_undo(), "nothing before the reset");
}

#[test]
fn new_from_a_dirty_document_waits_for_the_answer() {
    let mut app = app_with("hello", 320.0, 120.0);
    type_text(&mut app, "!");
    let caret = app.state().caret();

    assert_eq!(app.handle(Event::New), vec![Effect::ConfirmNew]);
    assert_eq!(app.text(), "!hello", "nothing happens before the answer");
    assert!(app.is_dirty());
    assert!(app.state().can_undo());

    // Cancel keeps the document, the path, the text, the caret and the
    // history exactly as they were.
    assert!(app
        .handle(Event::NewConfirmed(ConfirmChoice::Cancel))
        .is_empty());
    assert_eq!(app.text(), "!hello");
    assert_eq!(app.path(), None);
    assert_eq!(app.state().caret(), caret);
    assert!(app.state().can_undo());

    // Discard resets without writing anything.
    app.handle(Event::New);
    let effects = app.handle(Event::NewConfirmed(ConfirmChoice::Discard));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { .. } | Effect::SaveAsDialog)),
        "discard saves nothing: {effects:?}"
    );
    assert_fresh(&app);
}

#[test]
fn a_reset_undo_never_reaches_the_old_text() {
    let mut app = app_with("hello", 320.0, 120.0);
    type_text(&mut app, "!");
    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Discard));
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "", "the old document is not in the new history");
    assert!(!app.state().can_undo());
}

#[test]
fn new_closes_the_find_bar_and_the_palette() {
    let mut app = app_with("hello", 320.0, 120.0);
    app.handle(Event::FindOpen);
    app.handle(Event::CommandPaletteRequested);
    assert!(app.find().is_some());
    assert!(app.picker_open());

    let effects = app.handle(Event::New);
    assert!(
        app.find().is_none(),
        "the find bar belongs to the old document"
    );
    assert!(!app.picker_open(), "the picker is cancelled");
    assert!(
        effects.contains(&Effect::SetFindStrip(false)),
        "{effects:?}"
    );
    assert_fresh(&app);
}

// -- the save path of the prompt -------------------------------------------

#[test]
fn new_prompt_save_writes_then_resets() {
    let (mut app, path) = opened("new-save.md", "abc");
    type_text(&mut app, "x");
    app.handle(Event::New);

    let effects = app.handle(Event::NewConfirmed(ConfirmChoice::Save));
    assert_eq!(
        effects,
        vec![Effect::Save {
            path: path.clone(),
            contents: b"xabc".to_vec(),
        }],
        "the save runs, the reset does not"
    );
    assert_eq!(app.text(), "xabc");
    assert_eq!(app.path(), Some(path.as_path()));

    let effects = app.handle(Event::Saved);
    assert_fresh(&app);
    assert!(
        effects.contains(&Effect::SetTitle("Untitled - Kern".into())),
        "{effects:?}"
    );
}

#[test]
fn new_prompt_save_on_an_untitled_document_asks_for_a_path_first() {
    let mut app = app_with("draft", 320.0, 120.0);
    type_text(&mut app, "!");
    app.handle(Event::New);

    assert_eq!(
        app.handle(Event::NewConfirmed(ConfirmChoice::Save)),
        vec![Effect::SaveAsDialog]
    );
    // Cancelling the dialog abandons the new document.
    assert!(app.handle(Event::SaveAsPath(None)).is_empty());
    assert_eq!(app.text(), "!draft");
    assert!(app.is_dirty());

    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Save));
    let path = scratch("new-prompt-save-as.md");
    let effects = app.handle(Event::SaveAsPath(Some(path.clone())));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { path: saved, .. } if saved == &path)),
        "{effects:?}"
    );
    app.handle(Event::Saved);
    assert_fresh(&app);
}

#[test]
fn a_failed_save_during_the_new_prompt_keeps_the_document() {
    let (mut app, path) = opened("new-fail.md", "abc");
    type_text(&mut app, "x");
    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Save));

    let effects = app.handle(Event::SaveFailed("disk full".into()));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ShowError(_))),
        "the failure is reported: {effects:?}"
    );
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::ConfirmNew | Effect::ConfirmClose | Effect::Close
        )),
        "no silent reset after a failure: {effects:?}"
    );
    assert_eq!(app.text(), "xabc");
    assert_eq!(app.path(), Some(path.as_path()));
    assert!(app.is_dirty());
    assert_eq!(app.error(), Some("disk full"));
}

#[test]
fn edits_during_the_prompt_save_ask_again() {
    let (mut app, _path) = opened("new-edit-during-save.md", "abc");
    type_text(&mut app, "x");
    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Save));

    // The host has not confirmed yet: another edit arrives.
    type_text(&mut app, "y");
    let effects = app.handle(Event::Saved);
    assert!(
        effects.contains(&Effect::ConfirmNew),
        "the later edit is not discarded silently: {effects:?}"
    );
    assert_eq!(app.text(), "xyabc");

    // The second save is confirmed with nothing newer: now it resets.
    app.handle(Event::NewConfirmed(ConfirmChoice::Save));
    app.handle(Event::Saved);
    assert_fresh(&app);
}

#[test]
fn new_never_touches_the_recent_files() {
    let mut app = app_with("hello", 320.0, 120.0).with_config(Config {
        recent_files: vec!["C:/one.md".to_string(), "C:/two.md".to_string()],
        ..Config::default()
    });
    let before = app.config().recent_files.clone();
    let effects = app.handle(Event::New);
    assert_eq!(app.config().recent_files, before);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SaveConfig(_))),
        "an untitled buffer is not persisted as a recent file: {effects:?}"
    );
}

#[test]
fn new_under_the_settings_sheet_keeps_the_sheet_open() {
    let mut app = app_with("hello", 320.0, 120.0);
    app.handle(Event::SettingsOpen);
    assert!(app.settings_open());
    app.handle(Event::New);
    assert!(
        app.settings_open(),
        "the sheet is app state, not document state"
    );
    assert_fresh(&app);
}

#[test]
fn new_resets_the_file_identity_and_the_next_save_is_utf8_lf() {
    let path = scratch("new-identity-latin1-crlf.md");
    // Latin-1 `é` and CRLF: the opened document is Latin-1/CRLF, not the
    // untitled default.
    std::fs::write(&path, b"caf\xe9\r\nline").expect("write latin-1 fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open fixture");
    assert_eq!(app.file_meta().encoding, Encoding::Latin1);
    assert_eq!(app.file_meta().line_ending, LineEnding::CrLf);

    app.handle(Event::New);
    assert_fresh(&app);

    // The next save is the new document's: UTF-8, LF, no kept original bytes.
    type_text(&mut app, "a\nb");
    app.handle(Event::Save); // untitled: asks for a path
    let target = scratch("new-identity-save.md");
    let effects = app.handle(Event::SaveAsPath(Some(target)));
    let contents = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Save { contents, .. } => Some(contents.clone()),
            _ => None,
        })
        .expect("the save effect");
    assert_eq!(contents, b"a\nb".to_vec(), "plain UTF-8 with LF");
}

#[test]
fn new_drops_a_pending_save_and_ignores_its_confirmation() {
    let (mut app, _path) = opened("new-pending-save.md", "abc");
    type_text(&mut app, "x");
    let effects = app.handle(Event::Save);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Save { .. })),
        "a write is in flight: {effects:?}"
    );

    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Discard));
    assert_fresh(&app);
    assert!(
        app.handle(Event::Saved).is_empty(),
        "the dropped write's confirmation is ignored"
    );
    assert_fresh(&app);
}

#[test]
fn new_ends_a_live_composition_and_swallows_its_commit() {
    let mut app = app_with("abc", 320.0, 120.0);
    app.handle(Event::Composition(CompositionEvent::Start));
    app.handle(Event::Composition(CompositionEvent::Update("にほ".into())));
    assert!(app.state().composition().is_some());

    app.handle(Event::New);
    assert_fresh(&app);

    // The IME delivers the old composition's result after the reset: it is
    // swallowed, not inserted into the new document.
    app.handle(Event::Composition(CompositionEvent::Commit("にほ".into())));
    assert_eq!(app.text(), "");
    assert!(
        !app.state().can_undo(),
        "no undo entry for the dropped text"
    );

    // A fresh composition in the new document commits normally.
    app.handle(Event::Composition(CompositionEvent::Start));
    app.handle(Event::Composition(CompositionEvent::Update("か".into())));
    app.handle(Event::Composition(CompositionEvent::Commit("か".into())));
    assert_eq!(app.text(), "か");
}

#[test]
fn a_stale_prompt_answer_cannot_erase_the_new_document() {
    let mut app = app_with("hello", 320.0, 120.0);
    type_text(&mut app, "!");
    assert!(app.handle(Event::New).contains(&Effect::ConfirmNew));
    app.handle(Event::New);
    app.handle(Event::NewConfirmed(ConfirmChoice::Discard));
    type_text(&mut app, "z");
    assert_eq!(app.text(), "z");

    // The second answer belongs to a prompt about the replaced document.
    let effects = app.handle(Event::NewConfirmed(ConfirmChoice::Discard));
    assert_eq!(app.text(), "z", "the stale discard is ignored: {effects:?}");
    let effects = app.handle(Event::NewConfirmed(ConfirmChoice::Save));
    assert!(
        !effects.contains(&Effect::SaveAsDialog),
        "the stale save is ignored: {effects:?}"
    );
    assert_eq!(app.text(), "z");
}

#[test]
fn a_pre_reset_scrollbar_report_cannot_override_the_new_document() {
    let (mut app, _path) = opened("new-scroll-order.md", &numbered_lines(100));
    type_text(&mut app, "x"); // dirty: New prompts
    app.handle(Event::New);
    // Desync the reported metrics the way a host that scrolls outside
    // `handle` would (the review probe's `state_mut` escape hatch).
    app.state_mut().scroll_to(200.0);
    let effects = app.handle(Event::NewConfirmed(ConfirmChoice::Save));

    let save = effects
        .iter()
        .position(|effect| matches!(effect, Effect::Save { .. }))
        .expect("a save");
    let stale = effects
        .iter()
        .position(|effect| matches!(effect, Effect::SetScrollInfo(_)))
        .expect("the pre-reset scrollbar report");
    assert!(
        stale < save,
        "the report must precede the save: {effects:?}"
    );

    // Apply in order, following the nested save confirmation like the host:
    // the last scrollbar it sets must describe the reset document.
    let mut last_scroll = None;
    for effect in effects {
        match effect {
            Effect::SetScrollInfo(metrics) => last_scroll = Some(metrics),
            Effect::Save { .. } => {
                for nested in app.handle(Event::Saved) {
                    if let Effect::SetScrollInfo(metrics) = nested {
                        last_scroll = Some(metrics);
                    }
                }
            }
            _ => {}
        }
    }
    let last_scroll = last_scroll.expect("a scrollbar report");
    assert_eq!(last_scroll.position, 0.0, "the reset's metrics land last");
    assert_fresh(&app);
}

// -- seeded reference model ------------------------------------------------

/// A prompt the app is expected to emit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
    New,
    Close,
}

/// The three answers to an unsaved-work prompt, independent of the app's
/// `ConfirmChoice`: the model must not borrow the implementation's vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Save,
    Discard,
    Cancel,
}

impl Answer {
    /// The app event this answer sends.
    fn event(self) -> ConfirmChoice {
        match self {
            Answer::Save => ConfirmChoice::Save,
            Answer::Discard => ConfirmChoice::Discard,
            Answer::Cancel => ConfirmChoice::Cancel,
        }
    }
}

/// What a prompt-approved save does once it confirms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    New,
    Close,
}

/// One write the host has not confirmed yet.
#[derive(Debug, Clone, PartialEq)]
struct PendingWrite {
    written: String,
    target: std::path::PathBuf,
    next: Option<std::path::PathBuf>,
}

/// The app's answer gate, from the documented rule: an answer applies only to
/// the prompt of the current document generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Gate {
    generation: u64,
    prompt_generation: Option<u64>,
}

impl Gate {
    fn new() -> Self {
        Self {
            generation: 0,
            prompt_generation: None,
        }
    }

    /// The document was replaced: answers about it are stale.
    fn advance(&mut self) {
        self.generation += 1;
        self.prompt_generation = None;
    }

    /// Record an emitted prompt.
    fn prompt(&mut self) -> bool {
        self.prompt_generation = Some(self.generation);
        true
    }

    /// Accept an answer; true when it belongs to the current document.
    fn accept(&mut self) -> bool {
        self.prompt_generation == Some(self.generation)
    }

    /// The prompt's outcome was settled by a failure or a cancelled dialog.
    fn settle(&mut self) {
        self.prompt_generation = None;
    }
}

/// The effects one event is expected to produce.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Expected {
    prompt: Option<Prompt>,
    closed: bool,
    /// The write the host must perform: target and document text.
    write: Option<(std::path::PathBuf, String)>,
    /// The path a discard confirmation must offer to open.
    discard: Option<std::path::PathBuf>,
}

/// A reference model of the document lifecycle, written from the documented
/// behavior: the text, the save point, the path, the in-flight write, the
/// action a prompt-approved save is waiting to do and the answer gate. It
/// shares no code with the app.
#[derive(Debug)]
struct Model {
    text: String,
    saved: String,
    path: Option<std::path::PathBuf>,
    pending: Option<PendingWrite>,
    after: Option<After>,
    gate: Gate,
    /// The open requested while dirty, waiting for the discard answer.
    pending_open: Option<std::path::PathBuf>,
}

impl Model {
    fn from_text(text: &str) -> Self {
        Self {
            text: text.to_string(),
            saved: text.to_string(),
            path: None,
            pending: None,
            after: None,
            gate: Gate::new(),
            pending_open: None,
        }
    }

    fn dirty(&self) -> bool {
        self.text != self.saved
    }

    fn reset(&mut self) {
        self.text.clear();
        self.saved.clear();
        self.path = None;
        self.pending = None;
        self.after = None;
        self.pending_open = None;
        self.gate.advance();
    }

    /// Replace the document with `path`'s contents.
    fn open(&mut self, path: std::path::PathBuf) {
        let text = std::fs::read_to_string(&path).expect("the model opens an existing file");
        self.text = text.clone();
        self.saved = text;
        self.path = Some(path);
        self.pending = None;
        self.after = None;
        self.pending_open = None;
        self.gate.advance();
    }

    /// Start a write of the current text; the write the host must perform, or
    /// `None` when one is already in flight.
    fn begin_save(&mut self, path: std::path::PathBuf) -> Option<(std::path::PathBuf, String)> {
        if self.pending.is_some() {
            return None;
        }
        let write = (path.clone(), self.text.clone());
        self.pending = Some(PendingWrite {
            written: self.text.clone(),
            target: path,
            next: None,
        });
        Some(write)
    }

    fn save(&mut self) -> Option<(std::path::PathBuf, String)> {
        match self.path.clone() {
            Some(path) => self.begin_save(path),
            // No path: the host asks for one (`SaveAsDialog`), no state changes.
            None => None,
        }
    }

    fn saved(&mut self) -> Expected {
        let Some(pending) = self.pending.take() else {
            return Expected::default();
        };
        self.saved = pending.written;
        if let Some(next) = pending.next {
            let write = self.begin_save(next);
            return Expected {
                write,
                ..Expected::default()
            };
        }
        self.path = Some(pending.target);
        match self.after.take() {
            Some(after) if self.dirty() => {
                let prompt = match after {
                    After::New => Prompt::New,
                    After::Close => Prompt::Close,
                };
                Expected {
                    prompt: self.prompt(prompt),
                    ..Expected::default()
                }
            }
            Some(After::New) => {
                self.reset();
                Expected::default()
            }
            Some(After::Close) => Expected {
                closed: true,
                ..Expected::default()
            },
            None => Expected::default(),
        }
    }

    /// The prompt expected for `kind`, if the gate allows one.
    fn prompt(&mut self, kind: Prompt) -> Option<Prompt> {
        self.gate.prompt().then_some(kind)
    }

    fn save_failed(&mut self) {
        if self.pending.take().is_some() {
            self.after = None;
            self.gate.settle();
        }
    }

    fn save_as_path(&mut self, path: Option<std::path::PathBuf>) -> Expected {
        match path {
            Some(path) => match &mut self.pending {
                Some(pending) => {
                    pending.next = Some(path);
                    Expected::default()
                }
                None => Expected {
                    write: self.begin_save(path),
                    ..Expected::default()
                },
            },
            None => {
                self.after = None;
                self.gate.settle();
                Expected::default()
            }
        }
    }

    fn request_new(&mut self) -> Expected {
        if self.dirty() {
            Expected {
                prompt: self.prompt(Prompt::New),
                ..Expected::default()
            }
        } else {
            self.reset();
            Expected::default()
        }
    }

    fn new_confirmed(&mut self, answer: Answer) -> Expected {
        if !self.gate.accept() {
            return Expected::default();
        }
        match answer {
            Answer::Save => {
                self.after = Some(After::New);
                Expected {
                    write: self.save(),
                    ..Expected::default()
                }
            }
            Answer::Discard => {
                self.after = None;
                self.reset();
                Expected::default()
            }
            Answer::Cancel => {
                self.after = None;
                Expected::default()
            }
        }
    }

    fn close(&mut self) -> Expected {
        if self.dirty() {
            Expected {
                prompt: self.prompt(Prompt::Close),
                ..Expected::default()
            }
        } else {
            Expected {
                closed: true,
                ..Expected::default()
            }
        }
    }

    fn close_confirmed(&mut self, answer: Answer) -> Expected {
        if !self.gate.accept() {
            return Expected::default();
        }
        match answer {
            Answer::Save => {
                self.after = Some(After::Close);
                Expected {
                    write: self.save(),
                    ..Expected::default()
                }
            }
            Answer::Discard => {
                self.after = None;
                Expected {
                    closed: true,
                    ..Expected::default()
                }
            }
            Answer::Cancel => {
                self.after = None;
                Expected::default()
            }
        }
    }

    fn open_path(&mut self, path: Option<std::path::PathBuf>) -> Expected {
        let Some(path) = path else {
            return Expected::default();
        };
        if self.dirty() {
            self.pending_open = Some(path.clone());
            Expected {
                discard: Some(path),
                ..Expected::default()
            }
        } else {
            self.open(path);
            Expected::default()
        }
    }

    fn open_discarding(&mut self, path: std::path::PathBuf) -> Expected {
        self.open(path);
        Expected::default()
    }
}

/// The byte offset of `char_offset` in `text`.
fn char_to_byte(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .nth(char_offset)
        .expect("the offset is within the text")
}

fn random_answer(rng: &mut SplitMix64) -> Answer {
    match rng.below(3) {
        0 => Answer::Save,
        1 => Answer::Discard,
        _ => Answer::Cancel,
    }
}

#[test]
fn seeded_lifecycle_events_match_the_reference_model() {
    let mut rng = SplitMix64::new(0x5EED_0038);
    const CHARS: &[char] = &['a', 'b', 'c', ' ', 'x', 'y', 'z', '0', '1', 'é', '中', '🙂'];
    let save_path = scratch("new-model-save.md");
    let open_path = scratch("new-model-open.md");
    std::fs::write(&open_path, "opened\n").expect("write open fixture");
    // Coverage counters: the invariants below are only evidence if the
    // sequence actually reaches the prompt, the reset and a real write.
    let mut prompts = 0usize;
    let mut resets = 0usize;
    let mut writes = 0usize;
    let mut discards = 0usize;
    let mut queued_save_as = 0usize;
    for round in 0..6u64 {
        let document: String = (0..(4 + rng.below(8)))
            .map(|_| CHARS[rng.below(CHARS.len())])
            .collect();
        let mut app = app_with(&document, 240.0, 120.0);
        let mut model = Model::from_text(&document);
        for step in 0..150 {
            let answer = random_answer(&mut rng);
            let event = match rng.below(18) {
                0..=3 => {
                    let text: String = (0..1 + rng.below(3))
                        .map(|_| CHARS[rng.below(CHARS.len())])
                        .collect();
                    // Place the caret explicitly so the model only has to
                    // splice at a known char position.
                    let position = rng.below(model.text.chars().count() + 1);
                    let byte = char_to_byte(&model.text, position);
                    app.state_mut().set_caret(Caret::after(byte));
                    model.text.insert_str(byte, &text);
                    Event::Text(text)
                }
                4 | 5 => Event::Save,
                6 => Event::Saved,
                7 => Event::SaveFailed("simulated failure".into()),
                8 => Event::SaveAsPath(Some(save_path.clone())),
                9 => Event::SaveAsPath(None),
                10 => Event::New,
                11 => Event::NewConfirmed(answer.event()),
                12 => Event::Close,
                13 => Event::CloseConfirmed(answer.event()),
                // The Ctrl+N key path is the same action as `Event::New`.
                14 => Event::Key(ctrl(Key::Char('n'))),
                15 => Event::OpenPath(Some(open_path.clone())),
                16 => Event::OpenDiscarding(open_path.clone()),
                17 => Event::OpenPath(None),
                _ => Event::Saved,
            };
            let before = (model.text.clone(), model.path.clone());
            let pending_before = model.pending.is_some();
            let queued = pending_before && matches!(&event, Event::SaveAsPath(Some(_)));
            let expected = match &event {
                // The generator already spliced the text into the model (it
                // had to place the caret first); the app does the same insert.
                Event::Text(_) => Expected::default(),
                Event::Saved => model.saved(),
                Event::SaveFailed(_) => {
                    model.save_failed();
                    Expected::default()
                }
                Event::Save => Expected {
                    write: model.save(),
                    ..Expected::default()
                },
                Event::SaveAsPath(path) => model.save_as_path(path.clone()),
                Event::New | Event::Key(_) => model.request_new(),
                // The answer is the generator's own enum, not the app's.
                Event::NewConfirmed(_) => model.new_confirmed(answer),
                Event::Close => model.close(),
                Event::CloseConfirmed(_) => model.close_confirmed(answer),
                Event::OpenPath(path) => model.open_path(path.clone()),
                Event::OpenDiscarding(path) => model.open_discarding(path.clone()),
                other => panic!("the sequence never generates {other:?}"),
            };
            let context = format!("round {round} step {step}: {event:?} (model {model:?})");
            let effects = app.handle(event);

            if expected.prompt.is_some() {
                prompts += 1;
            }
            if before != (String::new(), None) && model.text.is_empty() && model.path.is_none() {
                resets += 1;
            }
            if expected.write.is_some() {
                writes += 1;
            }
            if expected.discard.is_some() {
                discards += 1;
            }
            if queued {
                // A Save As chosen while a write was in flight: queued.
                queued_save_as += 1;
            }

            assert_eq!(app.text(), model.text, "{context}");
            assert_eq!(app.path(), model.path.as_deref(), "{context}");
            assert_eq!(app.is_dirty(), model.dirty(), "{context}");
            assert_eq!(
                app.title(),
                match (&model.path, model.dirty()) {
                    (Some(path), false) =>
                        format!("{} - Kern", path.file_name().unwrap().to_string_lossy()),
                    (Some(path), true) =>
                        format!("*{} - Kern", path.file_name().unwrap().to_string_lossy()),
                    (None, false) => "Untitled - Kern".to_string(),
                    (None, true) => "*Untitled - Kern".to_string(),
                },
                "{context}"
            );
            assert_eq!(
                effects.contains(&Effect::ConfirmNew),
                expected.prompt == Some(Prompt::New),
                "{context}: {effects:?}"
            );
            assert_eq!(
                effects.contains(&Effect::ConfirmClose),
                expected.prompt == Some(Prompt::Close),
                "{context}: {effects:?}"
            );
            assert_eq!(
                effects.contains(&Effect::Close),
                expected.closed,
                "{context}: {effects:?}"
            );
            // The discard prompt carries the path the model recorded.
            let discard = effects.iter().find_map(|effect| match effect {
                Effect::ConfirmDiscard(Discard::Open(path)) => Some(path.clone()),
                _ => None,
            });
            assert_eq!(discard, expected.discard, "{context}");
            // Every write carries exactly the model's target and bytes (the
            // documents are UTF-8/LF, so the text is the file content).
            let writes: Vec<(std::path::PathBuf, Vec<u8>)> = effects
                .iter()
                .filter_map(|effect| match effect {
                    Effect::Save { path, contents } => Some((path.clone(), contents.clone())),
                    _ => None,
                })
                .collect();
            match &expected.write {
                Some((path, text)) => assert_eq!(
                    writes,
                    vec![(path.clone(), text.as_bytes().to_vec())],
                    "{context}"
                ),
                None => assert!(writes.is_empty(), "{context}: unexpected {writes:?}"),
            }
            // A fresh document is empty, untitled, at the start, unselected
            // and history-free: nothing of a previous one survives.
            if app.text().is_empty() && app.path().is_none() {
                assert_eq!(app.state().caret().offset, 0, "{context}");
                assert!(app.state().selection().is_collapsed(), "{context}");
                assert!(!app.state().can_undo(), "{context}");
                assert!(!app.state().can_redo(), "{context}");
                assert_eq!(app.state().scroll(), 0.0, "{context}");
            }
        }
    }
    assert!(
        prompts > 0 && resets > 0 && writes > 0 && discards > 0 && queued_save_as > 0,
        "the sequence must exercise the prompt, the reset, a write, a discard and a queued save-as: \
         prompts {prompts}, resets {resets}, writes {writes}, discards {discards}, queued {queued_save_as}"
    );
}
