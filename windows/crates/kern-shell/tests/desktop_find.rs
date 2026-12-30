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
fn close_keeps_the_current_match_selected_for_editing_and_f3() {
    for source in [false, true] {
        for escape in [false, true] {
            let original = "a?b and c?d";
            let mut app = open(original);
            app.state_mut().set_source_mode(source);
            search(&mut app, "?");
            assert_eq!(app.state().selection().range(), 1..2);
            if escape {
                app.handle(Event::Key(KeyEvent::new(Key::Escape)));
            } else {
                app.handle(Event::FindClose);
            }
            assert!(app.find().is_none());
            assert_eq!(app.state().selection().range(), 1..2);
            app.handle(Event::FindCommand(kern_shell::desktop::FindCommand::Next));
            app.handle(Event::FindClose);
            assert_eq!(app.state().selection().range(), 9..10);
            app.handle(Event::Text("!".into()));
            assert_eq!(app.text(), "a?b and c!d");
            ctrl(&mut app, 'z');
            assert_eq!(app.text(), original);
            assert_eq!(app.state().selection().range(), 9..10);
        }
    }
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

fn open_async(source: &str) -> (Editor, std::sync::mpsc::Receiver<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (
        open(source).with_background_find(move || {
            let _ = tx.send(());
        }),
        rx,
    )
}

fn collect(app: &mut Editor, rx: &std::sync::mpsc::Receiver<()>) {
    while app.find().unwrap().searching() {
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("a complete search");
        app.handle(Event::FindReady);
    }
    app.state().assert_invariants();
}

#[test]
fn latest_query_wins_and_navigation_retains_its_anchor() {
    use kern_shell::desktop::FindCommand;
    let source = "**Édit** and [edit](./edit)\n\n".repeat(1400);
    let (mut app, rx) = open_async(&source);
    search(&mut app, "obsolete");
    for s in ["edi", "ed", "e", "Edi", "edit"] {
        app.handle(Event::FindQueryChanged(s.into()));
    }
    assert!(app.find().unwrap().searching());
    assert_eq!(app.find().unwrap().query(), "edit");
    app.handle(Event::FindNext);
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().match_count(), 2800);
    assert_eq!(app.find().unwrap().active_index(), Some(1));
    assert_eq!(app.state().selected_source(), "edit");
    app.handle(Event::FindClose);
    app.handle(Event::FindCommand(FindCommand::Next));
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().active_index(), Some(2));
    assert_eq!(app.state().selected_source(), "Édit");
    app.handle(Event::FindClose);
    app.handle(Event::FindCommand(FindCommand::Previous));
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().active_index(), Some(1));
    assert_eq!(app.state().selected_source(), "edit");
    app.handle(Event::FindCommand(FindCommand::Previous));
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().active_index(), Some(0));
    app.handle(Event::FindCommand(FindCommand::Previous));
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().active_index(), Some(2799));
    app.handle(Event::FindQueryChanged("and".into()));
    app.handle(Event::FindQueryChanged(String::new()));
    app.handle(Event::FindReady);
    assert_eq!(app.find().unwrap().match_count(), 0);
    assert!(!app.find().unwrap().searching());
    app.handle(Event::FindClose);
}

#[test]
fn deferred_actions_run_on_the_correct_query_and_replace_in_one_undo_step() {
    let source = "**one** a\n\n".repeat(3200);
    let (mut app, rx) = open_async(&source);
    search(&mut app, "one");
    replace_all(&mut app, "two");
    assert!(app.find().unwrap().searching());
    assert_eq!(app.text(), source);
    collect(&mut app, &rx);
    assert_eq!(app.text(), source.replace("one", "two"));
    assert_eq!(app.find().unwrap().status(), Some("Replaced 3200 matches"));
    assert_eq!(app.find().unwrap().match_count(), 0);
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), source);
    search(&mut app, "one");
    app.handle(Event::FindReplaceChanged("one one".into()));
    app.handle(Event::FindReplaceOne);
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().active_index(), Some(2));
    assert_eq!(app.text(), source.replacen("one", "one one", 1));
    app.handle(Event::FindClose);
}

#[test]
fn undo_with_find_open_can_replace_the_restored_match_immediately() {
    use kern_shell::{MouseEvent, MouseKind};
    let source = format!(
        "This **editor** test uses editneedle once.\n\n{}\n\n[ref]: /next\n",
        "more **words** in a [link][ref]\n\n".repeat(5200)
    );
    let (mut app, rx) = open_async(&source);
    app.handle(Event::FindToggleReplace);
    app.handle(Event::FindReplaceChanged("z".into()));
    app.handle(Event::FindQueryChanged("editneedle".into()));
    let edited = source.replacen("editneedle", "z", 1);
    app.handle(Event::FindReplaceOne);
    while app.text() == source {
        rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        app.handle(Event::FindReady);
    }
    assert!(app.text() == edited);
    for kind in [MouseKind::Down, MouseKind::Up] {
        app.handle(Event::Mouse(MouseEvent {
            kind,
            x: 21.0,
            y: 155.0,
            modifiers: Modifiers::NONE,
        }));
    }
    ctrl(&mut app, 'z');
    assert!(app.text() == source);
    assert!(app.find().unwrap().searching());
    app.handle(Event::FindReplaceOne);
    collect(&mut app, &rx);
    assert!(app.text() == edited);
    assert_eq!(app.find().unwrap().match_count(), 0);
    ctrl(&mut app, 'z');
    collect(&mut app, &rx);
    assert!(app.text() == source);
    assert_eq!(app.find().unwrap().match_count(), 1);
}

#[test]
fn closing_or_changing_a_search_cannot_apply_a_late_replacement() {
    let source = "[one](./one) two\n\n".repeat(2000);
    let (mut app, rx) = open_async(&source);
    for round in 0..5 {
        search(&mut app, "one");
        replace_all(&mut app, "bad");
        assert!(app.find().unwrap().searching());
        match round {
            0 => {
                rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
                app.handle(Event::FindClose);
                app.handle(Event::FindReady);
                assert!(app.find().is_none());
            }
            1 => {
                app.handle(Event::FindQueryChanged("two".into()));
                collect(&mut app, &rx);
                assert_eq!(app.state().selected_source(), "two");
            }
            2 => {
                app.handle(Event::FindReplaceChanged("other".into()));
                collect(&mut app, &rx);
                assert_eq!(app.find().unwrap().match_count(), 2000);
            }
            3 => {
                let mut config = app.config().clone();
                config.source_mode = true;
                app.handle(Event::SettingsChanged(config));
                collect(&mut app, &rx);
                assert_eq!(app.find().unwrap().match_count(), 4000);
            }
            _ => {
                app.handle(Event::FindQueryChanged(String::new()));
                app.handle(Event::FindReady);
            }
        }
        assert_eq!(app.text(), source);
        app.handle(Event::FindClose);
    }
}

#[test]
fn each_visible_match_in_a_fraction_can_be_edited_separately() {
    let original = r"$\frac{x}{x} + x^2$";
    let mut app = open(original);
    search(&mut app, "x");
    assert_eq!(app.find().unwrap().match_count(), 3);
    app.handle(Event::FindCommand(kern_shell::desktop::FindCommand::Next));
    assert_eq!(app.find().unwrap().active_index(), Some(1));
    app.handle(Event::FindReplaceChanged("y".into()));
    app.handle(Event::FindReplaceOne);
    assert_eq!(app.text(), r"$\frac{x}{y} + x^2$");
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), original);
    app.state().assert_invariants();
}

#[test]
fn replacing_a_nested_fraction_in_an_indexed_root_is_one_undoable_source_edit() {
    let original = r"Cost $\sqrt[3]{\frac{ax}{bc}} + \frac{\alpha}{bc}$";
    let mut app = open(original);
    search(&mut app, "³√((ax)⁄(bc))");
    assert_eq!(app.find().unwrap().match_count(), 1);
    app.handle(Event::FindQueryChanged("bc".into()));
    assert_eq!(app.find().unwrap().match_count(), 2);
    app.handle(Event::FindReplaceChanged("d".into()));
    app.handle(Event::FindReplaceAll);
    assert_eq!(
        app.text(),
        r"Cost $\sqrt[3]{\frac{ax}{d}} + \frac{\alpha}{d}$"
    );
    app.handle(Event::FindClose);
    ctrl(&mut app, 'z');
    assert_eq!(app.text(), original);
    app.state().assert_invariants();
}

#[test]
fn typing_during_projection_preserves_only_the_current_revision() {
    use kern_shell::{MouseEvent, MouseKind};
    let source = format!(
        "begin here\n\n{}the end",
        "**needle** [link](a) \n\n".repeat(52_000)
    );
    let (mut app, rx) = open_async(&source);
    search(&mut app, "needle");
    for kind in [MouseKind::Down, MouseKind::Up] {
        app.handle(Event::Mouse(MouseEvent {
            kind,
            x: 12.,
            y: 9.,
            modifiers: Modifiers::NONE,
        }));
    }
    for _ in 0..15 {
        app.handle(Event::Text("needle ".into()));
    }
    let mut config = app.config().clone();
    config.horizontal_tables = !config.horizontal_tables;
    app.handle(Event::SettingsChanged(config));
    collect(&mut app, &rx);
    assert_eq!(app.find().unwrap().match_count(), 52_015);
    // Each multi-character text commit has its own undo group.
    for _ in 0..15 {
        ctrl(&mut app, 'z');
    }
    collect(&mut app, &rx);
    assert!(app.text() == source);
    assert_eq!(app.find().unwrap().match_count(), 52_000);
}
