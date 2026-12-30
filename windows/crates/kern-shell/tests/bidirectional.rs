//! Exercise the geometry used by the native desktop, including real
//! Markdown projection. The mono mock gives each Hebrew letter eight pixels.
use kern_shell::{App, Event, MouseEvent, MouseKind, TabbedMetrics};
use kern_view::{Affinity, Caret, Key, KeyEvent, MockMetrics, Modifiers};

type Editor = App<TabbedMetrics<MockMetrics>>;
fn open(text: &str, width: f32) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        width,
        480.,
    )
    .with_desktop()
}
fn key(app: &mut Editor, key: Key) {
    app.handle(Event::Key(KeyEvent::new(key)));
    app.state().assert_invariants();
}
fn click(app: &mut Editor, x: f32, y: f32) {
    for kind in [MouseKind::Down, MouseKind::Up] {
        app.handle(Event::Mouse(MouseEvent {
            kind,
            x,
            y,
            modifiers: Modifiers::NONE,
        }));
    }
}

#[test]
fn rtl_paragraph_places_its_logical_start_on_the_right() {
    let mut app = open("אבגד", 400.);
    let line = app.state().layout().line(0).unwrap();
    let stops = app.state().line_stops(0).unwrap();
    assert!(stops.is_rtl());
    assert_eq!(line.x + line.width, 400. - app.state().layout().inset());
    assert_eq!(stops.x_at(0), 32.);
    assert_eq!(stops.x_at(4), 0.);
    assert_eq!(app.paint_plan().lines[0].runs.len(), 1);
    assert_eq!(app.paint_plan().lines[0].runs[0].text, "אבגד");
    for i in 0..=4 {
        click(&mut app, line.x + line.width - i as f32 * 8., line.y + 5.);
        assert_eq!(app.state().caret().offset, i * 2);
    }
}

#[test]
fn visual_word_commands_do_not_stop_after_a_combining_mark() {
    let word = "nai\u{308}ve";
    let text = format!("{word} next אבג");
    let mut app = open(&text, 440.);
    for (key, expected) in [(Key::Right, word.len() + 1), (Key::Left, 0)] {
        app.handle(Event::Key(KeyEvent::new(key).with(Modifiers::CTRL)));
        assert_eq!(app.state().caret().offset, expected);
        app.state().assert_invariants();
    }
}

#[test]
fn visual_word_commands_treat_hidden_styles_as_part_of_one_visible_word() {
    let text = "pre**view**er next אבג";
    let mut app = open(text, 440.);
    app.state_mut().set_reveal_syntax(false);
    for (key, expected) in [(Key::Right, text.find("next").unwrap()), (Key::Left, 0)] {
        app.handle(Event::Key(KeyEvent::new(key).with(Modifiers::CTRL)));
        assert_eq!(app.state().caret().offset, expected);
        app.state().assert_invariants();
    }
}

#[test]
fn mixed_runs_leave_both_edges_reachable() {
    let mut app = open("ab אב cd", 400.);
    let stops = app.state().line_stops(0).unwrap();
    assert!(stops.is_bidirectional());
    assert!(!stops.is_rtl());
    assert_eq!(stops.x_at_with(3, Affinity::Before), 24.);
    assert_eq!(stops.x_at_with(3, Affinity::After), 40.);
    assert_eq!(stops.x_at_with(4, Affinity::Before), 32.);
    assert_eq!(stops.x_at_with(5, Affinity::Before), 24.);
    assert_eq!(stops.x_at_with(5, Affinity::After), 40.);
    let line = app.state().layout().line(0).unwrap();
    for (i, target) in [(20.5, 3), (25., 7), (31., 5), (39., 3), (42., 7)] {
        click(&mut app, line.x + i, line.y + 6.);
        assert_eq!(app.state().caret().offset, target, "click {i}");
        assert!((app.state().caret_rect().unwrap().x - line.x - i).abs() <= 4.);
    }
}

#[test]
fn moving_visually_preserves_logical_edits_and_undo() {
    let mut app = open("אבגד", 400.);
    key(&mut app, Key::Left);
    assert_eq!(app.state().caret().offset, 2);
    key(&mut app, Key::Backspace);
    assert_eq!(app.text(), "בגד");
    app.handle(Event::Key(
        KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
    ));
    assert_eq!(app.text(), "אבגד");
    assert_eq!(app.state().caret().offset, 2);
    key(&mut app, Key::Right);
    assert_eq!(app.state().caret().offset, 0);
    key(&mut app, Key::Delete);
    assert_eq!(app.text(), "בגד");
}

#[test]
fn crossing_direction_boundaries_always_advances_visually() {
    for (s, forward, backward, sign) in [
        ("ab אב cd", Key::Right, Key::Left, 1.),
        ("אב ab גד", Key::Left, Key::Right, -1.),
    ] {
        let mut app = open(s, 400.);
        for (key_type, dir) in [(forward, sign), (backward, -sign)] {
            for _ in s.chars() {
                let prev = app.state().caret_rect().unwrap().x;
                key(&mut app, key_type);
                assert_eq!(app.state().caret_rect().unwrap().x - prev, dir * 8., "{s}");
            }
        }
        assert_eq!(app.state().caret().offset, 0);
    }
}

#[test]
fn a_contiguous_match_can_paint_disjoint_rectangles() {
    let mut app = open("ab אב cd", 400.);
    app.handle(Event::FindOpen);
    app.handle(Event::FindQueryChanged("b א".into()));
    assert_eq!(app.state().selected_source(), "b א");
    let plan = app.paint_plan();
    let line = &plan.lines[0];
    for spans in [
        line.selection
            .iter()
            .map(|s| (s.x, s.width))
            .collect::<Vec<_>>(),
        line.hits.iter().map(|s| (s.x, s.width)).collect::<Vec<_>>(),
    ] {
        let inset = app.state().layout().inset();
        assert_eq!(spans, [(inset + 8., 16.), (inset + 32., 8.)]);
    }
}

#[test]
fn hidden_markers_and_destinations_do_not_choose_direction() {
    let s = "[אב](https://example.org) **גד** 2026";
    let mut app = open(s, 400.);
    assert!(app.state().line_stops(0).unwrap().is_rtl());
    let plan = app.paint_plan();
    assert!(plan.lines[0].runs.iter().any(|r| r.text == "אב"));
    assert!(plan.lines[0].runs.iter().any(|r| r.text == "גד"));
    assert!(plan.lines[0].runs.iter().any(|r| r.text == "2026"));
    app.state_mut().set_caret(Caret::before(0));
    assert_eq!(app.text(), s);
}

#[test]
fn direction_is_resolved_per_cell_and_before_soft_wrapping() {
    let app = open("| אחד | two |\n|---|---|\n| שלום | world |", 440.);
    let layout = app.state().layout();
    let cells: Vec<_> = layout.cell_lines(0).unwrap().collect();
    assert_eq!(cells.len(), 2);
    assert!(cells[0].stops.is_rtl());
    assert!(!cells[1].stops.is_bidirectional());
    let app = open("א abcdefghijklmnopqrs", 64.);
    let layout = app.state().layout();
    assert!(layout.line_count() > 1);
    for i in 0..layout.line_count() {
        assert!(app.state().line_stops(i).unwrap().is_rtl());
        let line = layout.line(i).unwrap();
        assert!((line.x + line.width - (64. - layout.inset())).abs() < 0.01);
    }
}
