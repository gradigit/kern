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
    command_for, shell_shortcut, Action, App, Config, ConfirmChoice, Effect, Event, ShellAction,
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
    // A plain n is text, Alt is never a shell chord.
    assert_eq!(shell_shortcut(KeyEvent::new(Key::Char('n'))), None);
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

// -- seeded reference model ------------------------------------------------

/// A prompt the app is expected to emit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prompt {
    New,
    Close,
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

/// The effects one event is expected to produce.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Expected {
    prompt: Option<Prompt>,
    closed: bool,
}

/// A reference model of the document lifecycle, written from the documented
/// behavior: the text, the save point, the path, the in-flight write and the
/// action a prompt-approved save is waiting to do. It shares no code with the
/// app.
#[derive(Debug)]
struct Model {
    text: String,
    saved: String,
    path: Option<std::path::PathBuf>,
    pending: Option<PendingWrite>,
    after: Option<After>,
}

impl Model {
    fn from_text(text: &str) -> Self {
        Self {
            text: text.to_string(),
            saved: text.to_string(),
            path: None,
            pending: None,
            after: None,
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
    }

    fn begin_save(&mut self, path: std::path::PathBuf) {
        if self.pending.is_some() {
            return;
        }
        self.pending = Some(PendingWrite {
            written: self.text.clone(),
            target: path,
            next: None,
        });
    }

    fn save(&mut self) {
        if let Some(path) = self.path.clone() {
            self.begin_save(path);
        }
        // No path: the host asks for one (`SaveAsDialog`), no state changes.
    }

    fn saved(&mut self) -> Expected {
        let Some(pending) = self.pending.take() else {
            return Expected::default();
        };
        self.saved = pending.written;
        if let Some(next) = pending.next {
            self.begin_save(next);
            return Expected::default();
        }
        self.path = Some(pending.target);
        match self.after.take() {
            Some(after) if self.dirty() => Expected {
                prompt: Some(match after {
                    After::New => Prompt::New,
                    After::Close => Prompt::Close,
                }),
                closed: false,
            },
            Some(After::New) => {
                self.reset();
                Expected::default()
            }
            Some(After::Close) => Expected {
                prompt: None,
                closed: true,
            },
            None => Expected::default(),
        }
    }

    fn save_failed(&mut self) {
        if self.pending.take().is_some() {
            self.after = None;
        }
    }

    fn save_as_path(&mut self, path: Option<std::path::PathBuf>) {
        match path {
            Some(path) => match &mut self.pending {
                Some(pending) => pending.next = Some(path),
                None => self.begin_save(path),
            },
            None => self.after = None,
        }
    }

    fn request_new(&mut self) -> Expected {
        if self.dirty() {
            Expected {
                prompt: Some(Prompt::New),
                closed: false,
            }
        } else {
            self.reset();
            Expected::default()
        }
    }

    fn new_confirmed(&mut self, choice: ConfirmChoice) -> Expected {
        match choice {
            ConfirmChoice::Save => {
                self.after = Some(After::New);
                self.save();
            }
            ConfirmChoice::Discard => {
                self.after = None;
                self.reset();
            }
            ConfirmChoice::Cancel => self.after = None,
        }
        Expected::default()
    }

    fn close(&mut self) -> Expected {
        if self.dirty() {
            Expected {
                prompt: Some(Prompt::Close),
                closed: false,
            }
        } else {
            Expected {
                prompt: None,
                closed: true,
            }
        }
    }

    fn close_confirmed(&mut self, choice: ConfirmChoice) -> Expected {
        match choice {
            ConfirmChoice::Save => {
                self.after = Some(After::Close);
                self.save();
                Expected::default()
            }
            ConfirmChoice::Discard => {
                self.after = None;
                Expected {
                    prompt: None,
                    closed: true,
                }
            }
            ConfirmChoice::Cancel => {
                self.after = None;
                Expected::default()
            }
        }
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

fn random_choice(rng: &mut SplitMix64) -> ConfirmChoice {
    match rng.below(3) {
        0 => ConfirmChoice::Save,
        1 => ConfirmChoice::Discard,
        _ => ConfirmChoice::Cancel,
    }
}

#[test]
fn seeded_lifecycle_events_match_the_reference_model() {
    let mut rng = SplitMix64::new(0x5EED_0038);
    const CHARS: &[char] = &['a', 'b', 'c', ' ', 'x', 'y', 'z', '0', '1', 'é', '中', '🙂'];
    let save_path = scratch("new-model-save.md");
    // Coverage counters: the invariants below are only evidence if the
    // sequence actually reaches the prompt, the reset and a real write.
    let mut prompts = 0usize;
    let mut resets = 0usize;
    let mut writes = 0usize;
    for round in 0..6u64 {
        let document: String = (0..(4 + rng.below(8)))
            .map(|_| CHARS[rng.below(CHARS.len())])
            .collect();
        let mut app = app_with(&document, 240.0, 120.0);
        let mut model = Model::from_text(&document);
        for step in 0..150 {
            let event = match rng.below(16) {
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
                11 => Event::NewConfirmed(random_choice(&mut rng)),
                12 => Event::Close,
                13 => Event::CloseConfirmed(random_choice(&mut rng)),
                // The Ctrl+N key path is the same action as `Event::New`.
                14 => Event::Key(ctrl(Key::Char('n'))),
                _ => Event::Saved,
            };
            let before = (model.text.clone(), model.path.clone());
            let expected = match &event {
                // The generator already spliced the text into the model (it
                // had to place the caret first); the app does the same insert.
                Event::Text(_) => Expected::default(),
                Event::Saved => model.saved(),
                Event::SaveFailed(_) => {
                    model.save_failed();
                    Expected::default()
                }
                Event::Save => {
                    model.save();
                    Expected::default()
                }
                Event::SaveAsPath(path) => {
                    model.save_as_path(path.clone());
                    Expected::default()
                }
                Event::New | Event::Key(_) => model.request_new(),
                Event::NewConfirmed(choice) => model.new_confirmed(*choice),
                Event::Close => model.close(),
                Event::CloseConfirmed(choice) => model.close_confirmed(*choice),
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
            if effects
                .iter()
                .any(|effect| matches!(effect, Effect::Save { .. }))
            {
                writes += 1;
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
        prompts > 0 && resets > 0 && writes > 0,
        "the sequence must exercise the prompt, the reset and a write: \
         prompts {prompts}, resets {resets}, writes {writes}"
    );
}
