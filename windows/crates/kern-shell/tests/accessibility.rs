//! Accessibility requests must take the same history, save and layout paths
//! as the editor. The Windows client also drives the actual COM provider.
use kern_shell::{AccessibleAction as Action, App, Event, TabbedMetrics};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};
use std::ops::Range;
type Editor = App<TabbedMetrics<MockMetrics>>;

fn open(text: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        380.,
        224.,
    )
    .with_desktop()
}
fn request(app: &mut Editor, action: Action) {
    app.handle(Event::Accessible(action));
}
fn ctrl(app: &mut Editor, key: char) {
    app.handle(Event::Key(
        KeyEvent::new(Key::Char(key)).with(Modifiers::CTRL),
    ));
}

#[test]
fn value_edits_are_whole_source_single_undo_and_preserve_saved_state() {
    let original = "# Title\n\nA [link](url) and 한🙂.";
    for raw in [
        "**Other**\r\n\r끝",
        "",
        "a\n",
        "aa👩‍💻 é\n\n![alt](file.png)\n",
    ] {
        let mut app = open(original);
        let at = original.find('한').unwrap();
        request(&mut app, Action::Select(at..original.len() - 1));
        assert_eq!(app.state().selected_source(), "한🙂");
        assert!(!app.is_dirty());
        request(&mut app, Action::SetValue(raw.into()));
        let expected = raw.replace("\r\n", "\n").replace('\r', "\n");
        assert_eq!(app.text(), expected);
        assert!(app.is_dirty());
        ctrl(&mut app, 'z');
        assert_eq!(app.text(), original);
        assert_eq!(app.state().selected_source(), "한🙂");
        assert!(!app.is_dirty());
        ctrl(&mut app, 'y');
        assert_eq!(app.text(), expected);
        app.state().assert_invariants();
    }
}

#[test]
fn edits_refresh_visible_matches_without_writing_into_the_find_field() {
    let mut app = open("one [target](url)");
    app.handle(Event::FindOpen);
    app.handle(Event::FindQueryChanged("target".into()));
    request(
        &mut app,
        Action::SetValue("**target** *target* [link](target)".into()),
    );
    assert_eq!(app.find().unwrap().query(), "target");
    assert_eq!(app.find().unwrap().match_count(), 2);
    request(&mut app, Action::Select(2..8));
    assert_eq!(app.state().selected_source(), "target");
    request(&mut app, Action::Select(2..2));
    assert_eq!(app.state().caret().offset, 2);
    assert_eq!(app.state().selected_source(), "");
    app.handle(Event::Text("pre".to_owned()));
    assert!(app.text().starts_with("**pretarget"));
}

fn align(app: &mut Editor, range: Range<usize>, top: bool) {
    let selection = app.state().selection();
    request(
        app,
        Action::Scroll {
            range: range.clone(),
            top,
        },
    );
    assert_eq!(selection, app.state().selection());
    assert!(!app.is_dirty());
    let state = app.state();
    let rect = state.layout().caret_rect(range.start).unwrap();
    let y = state.line_y(rect.y) - state.scroll();
    let difference = if top {
        y
    } else {
        y + rect.height - state.viewport_height()
    };
    assert!(
        difference.abs() < 1.0,
        "expected align_top={top} but {y} {rect:?} {}",
        state.scroll()
    );
    app.state().assert_invariants();
}

#[test]
fn scroll_to_range_preserves_caret_across_sparse_pages_in_both_modes() {
    let source = format!(
        "anchor\n\n{}this target inside a **bold** sentence\n\n{}",
        "many words wrap across two lines and into the next. ".repeat(156),
        "more words\n\n".repeat(1800)
    );
    for large in [false, true] {
        let text = if large {
            format!("{}{}", "first note\n\n".repeat(1400), source)
        } else {
            source.clone()
        };
        let start = text.find("target").unwrap();
        let mut app = open(&text);
        request(&mut app, Action::Select(0..4));
        for mode in [false, true] {
            let mut c = app.config().clone();
            c.source_mode = mode;
            app.handle(Event::SettingsChanged(c));
            for top in [true, false, true] {
                align(&mut app, start..start + 6, top);
            }
        }
    }
}

#[test]
fn horizontal_range_request_only_pans_its_own_table() {
    let text = format!(
        "start\n\n| a | b |\n|---|---|\n| {} | target |\n\nend",
        "long words ".repeat(10)
    );
    let mut app = open(&text);
    let mut c = app.config().clone();
    c.horizontal_tables = true;
    app.handle(Event::SettingsChanged(c));
    let before = app.state().selection();
    let start = text.find("target").unwrap();
    request(
        &mut app,
        Action::Scroll {
            range: start..start + 6,
            top: true,
        },
    );
    let layout = app.state().layout();
    let table = layout.block_at_source(start).unwrap();
    let port = layout.table_viewport(table).unwrap();
    assert!(port.offset > 0.);
    assert_eq!(app.state().selection(), before);
    let x = layout.caret_rect(start).unwrap().x;
    assert!(x >= port.left && x <= port.right());
}
