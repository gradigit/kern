//! Scripted app scenarios: a list of events drives the app and every result is
//! asserted through the document text, the effects or the paint plan.

mod common;

use common::{app, app_with, key, key_with, repaints, scratch, type_text};
use kern_shell::{App, Effect, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

#[test]
fn open_type_move_undo_save_resize_scroll() {
    let path = scratch("scripted-session.md");
    std::fs::write(&path, "alpha\nbeta\n").expect("write fixture");

    // Open a document from a path.
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    assert_eq!(app.text(), "alpha\nbeta\n");
    assert_eq!(app.title(), "scripted-session.md - Kern");
    assert!(!app.is_dirty());
    assert_eq!(app.path(), Some(path.as_path()));

    // Open is also an event, with its own title effect.
    let other = scratch("other-document.md");
    std::fs::write(&other, "# Other\n").expect("write fixture");
    let effects = app.handle(Event::Open(other.clone()));
    assert!(repaints(&effects), "opening repaints: {effects:?}");
    assert!(
        effects.contains(&Effect::SetTitle("other-document.md - Kern".into())),
        "opening retitles: {effects:?}"
    );
    assert_eq!(app.text(), "# Other\n");

    // Back to the first document for the rest of the script.
    app.handle(Event::Open(path.clone()));

    // End of the first line, then type two characters: they group into one
    // undo step.
    let effects = key(&mut app, Key::End);
    assert!(repaints(&effects));
    type_text(&mut app, "!");
    type_text(&mut app, "?");
    assert_eq!(app.text(), "alpha!?\nbeta\n");
    assert!(app.is_dirty());
    assert_eq!(app.title(), "*scripted-session.md - Kern");

    // One undo removes the grouped run, redo puts it back.
    let effects = app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert!(repaints(&effects), "undo repaints");
    assert_eq!(app.text(), "alpha\nbeta\n");
    let effects = app.handle(Event::Key(ctrl(Key::Char('y'))));
    assert!(repaints(&effects), "redo repaints");
    assert_eq!(app.text(), "alpha!?\nbeta\n");

    // Shift+Left extends the selection by one caret stop ('?', one byte).
    key_with(&mut app, Key::Left, Modifiers::SHIFT);
    assert_eq!(app.state().selection().range().len(), 1);
    assert!(!app.state().selection().is_collapsed());

    // Save is a request for the path; the dirty marker only goes away when
    // the host confirms the write.
    let effects = app.handle(Event::Key(ctrl(Key::Char('s'))));
    assert_eq!(
        effects,
        vec![Effect::Save {
            path: path.clone(),
            contents: b"alpha!?\nbeta\n".to_vec(),
        }],
        "save requests the file and claims nothing yet"
    );
    assert!(app.is_dirty(), "still dirty until the write is confirmed");
    let effects = app.handle(Event::Saved);
    assert!(effects.contains(&Effect::SetTitle("scripted-session.md - Kern".into())));
    assert!(!app.is_dirty());

    // A host write failure keeps the dirty flag and reports once. Make an
    // edit first: the failure must preserve the real save-point difference,
    // not invent one.
    type_text(&mut app, "more");
    app.handle(Event::Key(ctrl(Key::Char('s'))));
    let effects = app.handle(Event::SaveFailed("disk full".into()));
    assert!(app.is_dirty());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ShowError(_))),
        "save failure reports: {effects:?}"
    );
    // A retry succeeds.
    app.handle(Event::Key(ctrl(Key::Char('s'))));
    app.handle(Event::Saved);
    assert!(!app.is_dirty());

    // Resize drives the view's width and viewport height.
    let effects = app.handle(Event::Resize {
        width: 200.0,
        height: 60.0,
    });
    assert!(repaints(&effects));
    assert_eq!(app.state().width(), 200.0);
    assert_eq!(app.state().viewport_height(), 60.0 - app.status_height());

    // A zero height hides everything but the width still applies.
    app.handle(Event::Resize {
        width: 160.0,
        height: 0.0,
    });
    assert_eq!(app.state().width(), 160.0);
    assert_eq!(app.state().viewport_height(), 0.0);
    // A zero width (minimized) is ignored.
    app.handle(Event::Resize {
        width: 0.0,
        height: 60.0,
    });
    assert_eq!(app.state().width(), 160.0);

    // Wheel scrolls a long document and repaints.
    let long = (0..80)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    let mut app = app_with(&long, 400.0, 100.0);
    assert_eq!(app.state().scroll(), 0.0);
    let effects = app.handle(Event::Wheel(50.0));
    assert!(repaints(&effects));
    assert_eq!(app.state().scroll(), 50.0);
    let plan = app.paint_plan();
    let viewport = app.state().viewport();
    let first = app.state().layout().line(viewport.lines.start).unwrap();
    assert_eq!(plan.lines.first().unwrap().y, first.y - viewport.top);
    assert!(
        plan.caret().is_none(),
        "the caret scrolled out of view at the top"
    );

    // Quit is an effect the host runs.
    let effects = app.handle(Event::Quit);
    assert!(effects.contains(&Effect::Close));
}

#[test]
fn untitled_save_asks_for_a_path() {
    let mut app = app(320.0, 120.0);
    let effects = app.handle(Event::Key(ctrl(Key::Char('s'))));
    assert_eq!(
        effects,
        vec![Effect::SaveAsDialog],
        "no path: the host is asked for one"
    );
    assert_eq!(app.path(), None, "nothing is claimed before the dialog");
    assert!(!app.is_dirty());
}

#[test]
fn keymap_dispatches_into_the_view() {
    // A plain move walks one caret stop; Shift+move extends.
    let mut app = app_with("hello", 320.0, 120.0);
    key(&mut app, Key::Right);
    assert_eq!(app.state().caret().offset, 1);
    key_with(&mut app, Key::Right, Modifiers::SHIFT);
    assert_eq!(app.state().caret().offset, 2);
    assert_eq!(app.state().selection().range(), 1..2);
    // A plain move collapses the selection.
    key(&mut app, Key::Left);
    assert!(app.state().selection().is_collapsed());
    // Ctrl+A selects everything, typed text replaces it.
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    assert_eq!(app.state().selection().range(), 0..5);
    type_text(&mut app, "bye");
    assert_eq!(app.text(), "bye");
    // Ctrl+Home/End are document edges.
    app.handle(Event::Key(ctrl(Key::Home)));
    assert_eq!(app.state().caret().offset, 0);
    app.handle(Event::Key(ctrl(Key::End)));
    assert_eq!(app.state().caret().offset, 3);
}

#[test]
fn plain_text_left_steps_one_caret_stop() {
    // The reference-model replay in `randomized.rs` relies on this: in plain
    // text every character is one caret stop.
    let mut app = app_with("beta theta delta", 320.0, 120.0);
    app.state_mut().set_caret(kern_view::Caret::before(11));
    for expected in [10, 9, 8] {
        key(&mut app, Key::Left);
        assert_eq!(app.state().caret().offset, expected);
    }
}

#[test]
fn undo_back_to_the_savepoint_clears_dirty() {
    let path = scratch("savepoint.md");
    std::fs::write(&path, "abc").expect("write fixture");
    let mut app = App::open(MockMetrics::monospace(), &path, 320.0, 120.0).expect("open");
    type_text(&mut app, "x");
    assert!(app.is_dirty());
    app.handle(Event::Key(ctrl(Key::Char('s'))));
    app.handle(Event::Saved);
    assert!(!app.is_dirty());
    type_text(&mut app, "y");
    assert!(app.is_dirty());
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert!(!app.is_dirty(), "undo back to the saved text is clean");
    app.handle(Event::Key(ctrl(Key::Char('y'))));
    assert!(
        app.is_dirty(),
        "redo away from the savepoint is dirty again"
    );
}

#[test]
fn a_stale_save_failure_is_ignored() {
    let mut app = app(320.0, 120.0);
    assert!(!app.is_dirty());
    let effects = app.handle(Event::SaveFailed("stale".into()));
    assert!(effects.is_empty(), "no pending save: {effects:?}");
    assert!(!app.is_dirty());
    assert_eq!(app.error(), None);
}
