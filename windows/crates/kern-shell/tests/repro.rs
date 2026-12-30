//! Regression tests for the accepted review findings F-AR-001, F-AR-003 and
//! F-AR-004 (fix round 1). Each test is named after its finding.

mod common;

use std::path::PathBuf;

use common::{app_with, scratch, type_text};
use kern_shell::{App, ConfirmChoice, Discard, Effect, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

/// A faithful replay of `win32::apply_effects`: effects in order, a `Save`
/// writes and dispatches its result *before* the outer batch continues, a
/// dialog answers from the script, and the window title is whatever the last
/// applied `SetTitle` said.
///
/// This is the order that produced F-AR-001/F-TR-003: the app-level effect
/// list looks fine until the recursive confirmation is interleaved.
struct ReplayHost {
    window_title: String,
    write_ok: bool,
    save_as: Option<Option<PathBuf>>,
    closed: bool,
}

impl ReplayHost {
    fn new(app: &App<MockMetrics>) -> Self {
        Self {
            window_title: app.title(),
            write_ok: true,
            save_as: None,
            closed: false,
        }
    }

    /// Apply one effect list, recursing exactly like the host.
    fn apply(&mut self, app: &mut App<MockMetrics>, effects: Vec<Effect>) {
        for effect in effects {
            if self.closed {
                break;
            }
            match effect {
                Effect::SetTitle(title) => self.window_title = title,
                Effect::Save { .. } => {
                    let event = if self.write_ok {
                        Event::Saved
                    } else {
                        Event::SaveFailed("disk full".into())
                    };
                    let nested = app.handle(event);
                    self.apply(app, nested);
                }
                Effect::SaveAsDialog => {
                    let answer = self.save_as.take().unwrap_or(None);
                    let nested = app.handle(Event::SaveAsPath(answer));
                    self.apply(app, nested);
                }
                Effect::ConfirmClose => {
                    let nested = app.handle(Event::CloseConfirmed(ConfirmChoice::Cancel));
                    self.apply(app, nested);
                }
                Effect::ConfirmNew => {
                    let nested = app.handle(Event::NewConfirmed(ConfirmChoice::Cancel));
                    self.apply(app, nested);
                }
                Effect::Close => self.closed = true,
                Effect::CutToClipboard { target, .. } => {
                    let nested = app.handle(Event::CutCopied(target));
                    self.apply(app, nested);
                }
                Effect::OpenPath(path) => {
                    // Quick open's accept round trip, like the real host.
                    let nested = app.handle(Event::OpenPath(Some(path)));
                    self.apply(app, nested);
                }
                Effect::OpenDialog
                | Effect::QuickOpenDialog(_)
                | Effect::Window(_)
                | Effect::ConfirmDiscard(_)
                | Effect::Repaint
                | Effect::ShowError(_)
                | Effect::ShowWarning(_)
                | Effect::SetClipboard(_)
                | Effect::SetCodeClipboard { .. }
                | Effect::RequestClipboard
                | Effect::RequestPlainClipboard
                | Effect::SetMarkdownClipboard(_)
                | Effect::SetRichClipboard { .. }
                | Effect::SetScrollInfo(_)
                | Effect::SetFindStrip(_)
                | Effect::SetPalette(_)
                | Effect::SaveConfig(_)
                | Effect::EditLink(_)
                | Effect::Preferences
                | Effect::ChooseFont
                | Effect::ExportDialog
                | Effect::FollowDocument(_)
                | Effect::OpenUrl(_) => {}
            }
        }
    }

    /// Send one event, like the host's `dispatch`.
    fn dispatch(&mut self, app: &mut App<MockMetrics>, event: Event) {
        let effects = app.handle(event);
        self.apply(app, effects);
    }
}

/// F-AR-001 / F-TR-003: after a Save As from a dirty document the window title
/// is the clean one - the outer dirty `SetTitle` must not land after the nested
/// confirmation's clean one.
#[test]
fn f_ar_001_save_as_ends_with_the_clean_title() {
    let first = scratch("replay-title-first.md");
    std::fs::write(&first, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &first, 320.0, 120.0).expect("open fixture");
    type_text(&mut app, "x");
    let second = scratch("replay-title-second.md");

    let mut host = ReplayHost::new(&app);
    host.save_as = Some(Some(second.clone()));
    host.dispatch(&mut app, Event::SaveAsRequested);

    assert_eq!(
        host.window_title,
        app.title(),
        "the window title agrees with the app after the batch"
    );
    assert_eq!(host.window_title, "replay-title-second.md - Kern");
    assert_eq!(app.path(), Some(second.as_path()));
    assert!(!app.is_dirty());
}

/// F-AR-001 / F-TR-003, the most ordinary flow: the first save of an untitled
/// document goes through Save As and the window ends clean.
#[test]
fn f_tr_003_the_first_save_of_an_untitled_document_ends_with_the_clean_title() {
    let mut app = app_with("draft", 320.0, 120.0);
    type_text(&mut app, "x");
    let target = scratch("replay-untitled.md");

    let mut host = ReplayHost::new(&app);
    host.save_as = Some(Some(target.clone()));
    host.dispatch(&mut app, Event::Save);

    assert_eq!(host.window_title, app.title());
    assert_eq!(host.window_title, "replay-untitled.md - Kern");
    assert_eq!(app.path(), Some(target.as_path()));
}

/// F-AR-001 failure half through the host order: a failed Save As keeps the
/// dirty title in the window and in the app.
#[test]
fn f_ar_001_a_failed_save_as_keeps_the_dirty_title() {
    let first = scratch("replay-fail-first.md");
    std::fs::write(&first, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &first, 320.0, 120.0).expect("open fixture");
    type_text(&mut app, "x");
    let second = scratch("replay-fail-second.md");

    let mut host = ReplayHost::new(&app);
    host.write_ok = false;
    host.save_as = Some(Some(second));
    host.dispatch(&mut app, Event::SaveAsRequested);

    assert_eq!(host.window_title, app.title());
    assert_eq!(host.window_title, "*replay-fail-first.md - Kern");
    assert!(app.is_dirty());
    assert_eq!(
        app.path(),
        Some(first.as_path()),
        "a failed save keeps the path"
    );
}

/// F-AR-001: the host applies effects in order and a failed `Effect::Save`
/// dispatches `SaveFailed` recursively (exactly like `win32.rs`); the window
/// title must never end clean while the document is dirty.
#[test]
fn f_ar_001_a_failed_save_never_leaves_a_clean_title() {
    let path = scratch("repro-effects.md");
    std::fs::write(&path, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open fixture");
    type_text(&mut app, "x");
    assert!(app.is_dirty());
    // The host applied the edit's title effect: the window is dirty now.
    let mut window_title = app.title();
    assert_eq!(window_title, "*repro-effects.md - Kern");
    let effects = app.handle(Event::Key(ctrl(Key::Char('s'))));
    assert_eq!(
        effects,
        vec![Effect::Save {
            path: path.clone(),
            contents: b"xabc".to_vec(),
        }],
        "a save request does not claim the document is saved"
    );
    for effect in effects {
        match effect {
            Effect::Save { .. } => {
                // The real host: the write fails, then the failure is
                // dispatched before the outer batch ends.
                for inner in app.handle(Event::SaveFailed("disk full".into())) {
                    if let Effect::SetTitle(title) = inner {
                        window_title = title;
                    }
                }
            }
            Effect::SetTitle(title) => window_title = title,
            _ => {}
        }
    }
    assert!(app.is_dirty(), "a failed save leaves the document dirty");
    assert_eq!(
        window_title,
        app.title(),
        "the window title must agree with the app after a failed save"
    );
    assert_eq!(window_title, "*repro-effects.md - Kern");
}

/// F-AR-001 success half: the clean title is only emitted after the host
/// confirms the write.
#[test]
fn f_ar_001_a_confirmed_save_clears_the_title() {
    let path = scratch("repro-effects-ok.md");
    std::fs::write(&path, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open fixture");
    type_text(&mut app, "x");
    let effects = app.handle(Event::Key(ctrl(Key::Char('s'))));
    assert_eq!(
        effects,
        vec![Effect::Save {
            path: path.clone(),
            contents: b"xabc".to_vec(),
        }]
    );
    assert!(app.is_dirty());
    let effects = app.handle(Event::Saved);
    assert!(
        effects.contains(&Effect::SetTitle("repro-effects-ok.md - Kern".into())),
        "the clean title follows the confirmation: {effects:?}"
    );
    assert!(!app.is_dirty());
}

/// F-AR-003: an empty document always paints one caret line.
#[test]
fn f_ar_003_an_empty_document_paints_a_caret_line() {
    for text in ["", "\n", "\n\n", " ", "\r\n"] {
        let app = app_with(text, 320.0, 120.0);
        let plan = app.paint_plan();
        assert_eq!(plan.lines.len(), 1, "one line for {text:?}");
        assert!(plan.lines[0].caret.is_some(), "caret for {text:?}");
        assert!(plan.caret().is_some(), "plan caret for {text:?}");
    }
    // Deleting everything keeps the caret.
    let mut app = app_with("hello", 320.0, 120.0);
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    app.handle(Event::Key(KeyEvent::new(Key::Backspace)));
    assert_eq!(app.text(), "");
    let plan = app.paint_plan();
    assert_eq!(plan.lines.len(), 1);
    assert!(plan.caret().is_some());
}

/// F-AR-004: opening a file over unsaved edits asks first and keeps the work
/// until the answer.
#[test]
fn f_ar_004_opening_over_a_dirty_document_is_not_silent() {
    let path = scratch("repro-open-guard.md");
    std::fs::write(&path, "other document").expect("write fixture");
    let mut app = app_with("hello", 320.0, 120.0);
    type_text(&mut app, "!");
    let before = app.text();
    let effects = app.handle(Event::Open(path.clone()));
    assert_eq!(
        effects,
        vec![Effect::ConfirmDiscard(Discard::Open(path.clone()))],
        "opening over unsaved edits asks for confirmation"
    );
    assert_eq!(app.text(), before, "nothing is discarded before the answer");

    // The confirmed answer really opens the file.
    let effects = app.handle(Event::OpenDiscarding(path.clone()));
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.text(), "other document");
    assert!(!app.is_dirty());
}

/// F-AR-004 close half: closing a dirty window asks first.
#[test]
fn f_ar_004_closing_a_dirty_window_asks_first() {
    let mut app = app_with("hello", 320.0, 120.0);
    type_text(&mut app, "!");
    assert_eq!(app.handle(Event::Close), vec![Effect::ConfirmClose]);
    // Cancel keeps the app (and its work) alive.
    assert_eq!(
        app.handle(Event::CloseConfirmed(kern_shell::ConfirmChoice::Cancel)),
        Vec::new()
    );
    assert_eq!(app.text(), "!hello");
    // Discard closes.
    assert_eq!(
        app.handle(Event::CloseConfirmed(kern_shell::ConfirmChoice::Discard)),
        vec![Effect::Close]
    );
    let mut clean = app_with("hello", 320.0, 120.0);
    assert_eq!(clean.handle(Event::Close), vec![Effect::Close]);
}
