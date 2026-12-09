//! Regression tests for the accepted review findings F-AR-001, F-AR-003 and
//! F-AR-004 (fix round 1). Each test is named after its finding.

mod common;

use common::{app_with, scratch, type_text};
use kern_shell::{App, Discard, Effect, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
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
        vec![Effect::Save(path.clone())],
        "a save request does not claim the document is saved"
    );
    for effect in effects {
        match effect {
            Effect::Save(_) => {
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
    assert_eq!(effects, vec![Effect::Save(path.clone())]);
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
    assert_eq!(
        app.handle(Event::Close),
        vec![Effect::ConfirmDiscard(Discard::Quit)]
    );
    let mut clean = app_with("hello", 320.0, 120.0);
    assert_eq!(clean.handle(Event::Close), vec![Effect::Quit]);
}
