//! Search the same projection and native command paths as the Windows frame.
use kern_shell::{App, Event, ImageMetrics, ImageStore, TabbedMetrics};
use kern_view::{Caret, Key, KeyEvent, MockMetrics, Modifiers, Selection};

type Editor = App<ImageMetrics<TabbedMetrics<MockMetrics>>>;
fn open(source: &str) -> Editor {
    let metrics = ImageMetrics::new(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        ImageStore::new(),
    );
    App::from_text(metrics, source, 600., 420.).with_desktop()
}
fn search(app: &mut Editor, text: &str) {
    app.handle(Event::FindOpen);
    app.handle(Event::FindQueryChanged(text.into()));
}
fn ctrl(app: &mut Editor, key: char) {
    app.handle(Event::Key(
        KeyEvent::new(Key::Char(key)).with(Modifiers::CTRL),
    ));
}
fn replace_all(app: &mut Editor, text: &str) {
    app.handle(Event::FindReplaceChanged(text.into()));
    app.handle(Event::FindReplaceAll);
}

#[test]
fn rendered_find_and_source_find_use_their_own_revision() {
    let original = "# Café\n\n**CAFÉ** and [Cafe\u{301}](https://cafe.test/)\n";
    let mut app = open(original);
    search(&mut app, "CaFe");
    assert_eq!(app.find().unwrap().match_count(), 3);
    assert_eq!(app.state().selected_source(), "Café");
    app.handle(Event::FindNext);
    assert_eq!(app.state().selected_source(), "CAFÉ");
    let mut config = app.config().clone();
    config.source_mode = true;
    app.handle(Event::SettingsChanged(config.clone()));
    assert_eq!(app.find().unwrap().match_count(), 4);
    assert_eq!(app.find().unwrap().active_index(), Some(1));
    config.source_mode = false;
    app.handle(Event::SettingsChanged(config));
    assert_eq!(app.find().unwrap().match_count(), 3);
    replace_all(&mut app, "tea");
    assert_eq!(
        app.text(),
        "# tea\n\n**tea** and [tea](https://cafe.test/)\n"
    );
    assert_eq!(app.state().caret().offset, 2);
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), original);
    assert_eq!(app.state().selected_source(), "CAFÉ");
    app.state().assert_invariants();
}

#[test]
fn a_phrase_can_cross_hidden_syntax_without_leaving_an_orphan_delimiter() {
    let mut app = open("A **bold** idea and a **bold** idea.");
    let query = "bold idea";
    search(&mut app, query);
    assert_eq!(app.find().unwrap().match_count(), 2);
    assert_eq!(app.state().selected_display_text(), query);
    assert_eq!(app.state().selected_source(), "bold** idea");
    app.handle(Event::FindReplaceChanged("plan".into()));
    app.handle(Event::FindReplaceOne);
    assert_eq!(app.text(), "A **plan** and a **bold** idea.");
    assert_eq!(app.find().unwrap().match_count(), 1);
    app.handle(Event::FindReplaceOne);
    assert_eq!(app.text(), "A **plan** and a **plan**.");
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), "A **plan** and a **bold** idea.");
}

#[test]
fn selection_seeds_use_rendered_text_and_preserve_undo_for_unchanged_replacements() {
    let original = "a **blue** bird";
    let mut app = open(original);
    app.state_mut().set_selection(Selection::new(
        Caret::before(0),
        Caret::after(original.len()),
    ));
    ctrl(&mut app, 'f');
    assert_eq!(app.find().unwrap().query(), "a blue bird");
    app.handle(Event::FindQueryChanged("blue".into()));
    let selection = app.state().selection();
    replace_all(&mut app, "blue");
    assert_eq!(app.text(), original);
    assert!(!app.is_dirty());
    assert_eq!(app.state().selection(), selection);
    assert!(!app.state().can_undo());
}

#[test]
fn the_desktop_navigates_and_replaces_every_result_in_one_undo_step() {
    let n = 12_005;
    let original = "Cafe\u{301} α\n\n".repeat(n);
    let mut app = open(&original);
    search(&mut app, "CAFE");
    assert_eq!(app.find().unwrap().match_count(), n);
    assert!(!app.find().unwrap().truncated());
    app.handle(Event::FindPrev);
    assert_eq!(app.find().unwrap().active_index(), Some(n - 1));
    assert_eq!(app.state().selected_source(), "Cafe\u{301}");
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .flat_map(|l| &l.hits)
        .any(|hit| hit.active));
    replace_all(&mut app, "cafe cafe");
    assert_eq!(app.text(), "cafe cafe α\n\n".repeat(n));
    assert_eq!(app.find().unwrap().match_count(), 2 * n);
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), original);
    ctrl(&mut app, 'y');
    assert_eq!(app.text(), "cafe cafe α\n\n".repeat(n));
    app.state().assert_invariants();
}
