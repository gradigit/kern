//! Horizontal scrolling is a viewport transformation local to a table.
use kern_layout::TableViewport;
use kern_shell::{App, BlockPaint, Event, MouseEvent, MouseKind, TabbedMetrics};
use kern_view::{Caret, Key, KeyEvent, MockMetrics, Modifiers};

type Editor = App<TabbedMetrics<MockMetrics>>;
fn editor(text: &str, width: f32) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        width,
        900.,
    )
}
fn wide(app: &mut Editor, on: bool) {
    let mut c = app.config().clone();
    c.horizontal_tables = on;
    app.handle(Event::SettingsChanged(c));
}
fn table(app: &Editor, word: &str) -> (usize, TableViewport, f32) {
    let pos = app.text().find(word).unwrap();
    let layout = app.state().layout();
    let block = layout.block_at_source(pos).unwrap();
    let rect = layout.caret_rect(pos).unwrap();
    let y = app.state().line_y(rect.y) + 2. - app.state().scroll();
    (block, layout.table_viewport(block).expect("wide table"), y)
}
fn mouse(app: &mut Editor, kind: MouseKind, x: f32, y: f32) {
    app.handle(Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        modifiers: Modifiers::NONE,
    }));
}
fn source() -> String {
    format!("First paragraph.\n\n| Left | Year | Tail |\n|---|---:|---|\n| {} | 2025 | final |\n\nMiddle.\n\n| A | B |\n|---|---|\n| {} | second |\n\nEnd.", "long words ".repeat(9),"word ".repeat(14))
}

#[test]
fn tables_scroll_independently_and_only_in_rendered_view() {
    let text = source();
    let mut app = editor(&text, 380.);
    let tail = text.find("final").unwrap();
    let prior = app.state().layout().caret_rect(tail).unwrap();
    assert!(prior.x <= app.state().width());
    assert!(!app.config().horizontal_tables);
    wide(&mut app, true);
    let (block, t, y) = table(&app, "final");
    assert!(t.extent() > 100.);
    let middle = text.find("Middle").unwrap();
    let rect = app.state().layout().caret_rect(middle).unwrap();
    let before = app.state().selection();
    let origin = app.state().layout().caret_rect(tail).unwrap();
    assert!(origin.x > t.right());
    for delta in [f32::NAN, f32::INFINITY, 42.5, 10000.] {
        app.handle(Event::PanTable {
            x: t.left + 10.,
            y,
            delta,
        });
    }
    let after = table(&app, "final").1;
    assert_eq!(after.offset, t.extent());
    assert_eq!(table(&app, "second").1.offset, 0.);
    assert_eq!(app.state().scroll(), 0.);
    assert_eq!(app.state().selection(), before);
    assert_eq!(app.state().layout().caret_rect(middle).unwrap(), rect);
    let moved = app.state().layout().caret_rect(tail).unwrap();
    assert!((moved.x - origin.x + t.extent()).abs() < 0.01);
    mouse(&mut app, MouseKind::Down, moved.x + 0.1, y);
    mouse(&mut app, MouseKind::Up, moved.x + 0.1, y);
    assert_eq!(app.state().caret().offset, tail);
    app.state().assert_invariants();
    let mut config = app.config().clone();
    config.source_mode = true;
    app.handle(Event::SettingsChanged(config));
    assert!(app.state().layout().table_viewport(block).is_none());
    assert_eq!(app.text(), text);
    assert!(!app.is_dirty());
}

#[test]
fn thumb_drag_and_keyboard_follow_share_the_same_geometry() {
    let text = source();
    let mut app = editor(&text, 380.);
    wide(&mut app, true);
    let mut bars = app
        .paint_plan()
        .lines
        .into_iter()
        .flat_map(|l| l.markers)
        .filter_map(|m| match m {
            BlockPaint::TableBar { track, thumb } => Some((track, thumb)),
            _ => None,
        });
    let (track, thumb) = bars.next().unwrap();
    assert_eq!(bars.count(), 1);
    let y = track.y + track.height * 0.5;
    let before = app.state().selection();
    mouse(&mut app, MouseKind::Down, thumb.x + 1., y);
    mouse(&mut app, MouseKind::Drag, track.right() + 100., y);
    mouse(&mut app, MouseKind::Up, track.right() + 100., y);
    let (_, v, _) = table(&app, "final");
    assert_eq!(v.offset, v.extent());
    assert_eq!(app.state().selection(), before);
    let at = Caret::before(text.find("long").unwrap());
    app.state_mut().set_selection_ends(at, at);
    assert_eq!(table(&app, "final").1.offset, 0.);
    for _ in 0..2 {
        app.handle(Event::Key(KeyEvent::new(Key::Tab)));
        let r = app.state().caret_rect().unwrap();
        assert!(r.x >= v.left && r.x < v.right(), "{r:?}");
    }
    assert!(table(&app, "final").1.offset > 0.);
    assert!(!app.is_dirty());
    wide(&mut app, false);
    assert!(!app.paint_plan().lines.iter().any(|l| l.clip.is_some()));
    assert_eq!(app.text(), text);
}

#[test]
fn paged_tables_share_measured_widths_and_scrolling() {
    let text = format!(
        "| A | B |\n|---|---|\n{}| {} | wide |\n{}",
        "| short | 12 |\n".repeat(165),
        "long ".repeat(20),
        "| short | 12 |\n".repeat(2500)
    );
    let mut app = editor(&text, 320.);
    wide(&mut app, true);
    let at = Caret::before(text.find("wide").unwrap());
    app.state_mut().set_selection_ends(at, at);
    let (_, end, _) = table(&app, "wide");
    let (_, first, _) = table(&app, "short");
    assert_eq!(first.key, end.key);
    assert_eq!(first.content_width, end.content_width);
    assert!(end.offset > 0.);
    assert_eq!(first.offset, end.offset);
    app.state().assert_invariants();
}

#[test]
fn code_and_narrow_tables_do_not_acquire_a_scrollbar() {
    let mut app=editor("```bash\na | b | c | d | e | f | g | h | i | j | k | l | m | n\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",250.);
    wide(&mut app, true);
    assert!(!app.paint_plan().lines.iter().any(|l| l.clip.is_some()));
}

#[test]
fn editing_a_scrolled_cell_keeps_the_active_column_in_place() {
    let text = source();
    let mut app = editor(&text, 380.);
    wide(&mut app, true);
    let pos = text.find("2025").unwrap();
    let at = Caret::before(pos);
    app.state_mut().set_selection_ends(at, at);
    let (b, t, _) = table(&app, "final");
    let wanted = (t.offset + 40.).min(t.extent());
    app.state_mut().pan_table(b, wanted - t.offset);
    let start = app.state().caret_rect().unwrap();
    assert!(
        start.x > t.left && start.x + 15. < t.right(),
        "{start:?} {t:?}"
    );
    app.handle(Event::Text("1".into()));
    let v = table(&app, "final").1;
    assert!(
        (v.offset - wanted).abs() < 0.1,
        "unexpected scroll {v:?} expected {wanted}"
    );
    assert_eq!(app.text(), text.replacen("2025", "12025", 1));
    app.handle(Event::Resize {
        width: 270.,
        height: 600.,
    });
    let r = app.state().caret_rect().unwrap();
    let v = table(&app, "final").1;
    assert!(r.x >= v.left && r.x < v.right());
    app.state_mut().apply(kern_view::Command::Undo);
    assert_eq!(app.text(), text);
    app.state().assert_invariants();
}

#[test]
fn table_pan_does_not_move_the_vertical_viewport_or_the_find_selection() {
    let text = source();
    let mut app = editor(&text, 380.).with_desktop();
    wide(&mut app, true);
    app.handle(Event::FindOpen);
    app.handle(Event::FindQueryChanged("final".into()));
    let (_, v, y) = table(&app, "final");
    assert!(v.offset > 0.);
    let origin = app.state().scroll();
    app.handle(Event::PanTable {
        x: v.left + 1.,
        y,
        delta: -5000.,
    });
    assert_eq!(app.state().scroll(), origin);
    assert_eq!(app.state().selected_source(), "final");
    assert_eq!(table(&app, "final").1.offset, 0.);
    assert_eq!(app.text(), text);
}

#[test]
fn clipped_links_do_not_activate_in_the_margin() {
    let text = format!(
        "| A | B |\n| --- | --- |\n| [a long link title](https://example.org) | {} |\n",
        "long ".repeat(12)
    );
    let mut app = editor(&text, 300.);
    wide(&mut app, true);
    let (block, t, y) = table(&app, "title");
    let at = text.find("long link").unwrap();
    let r = app.state().layout().caret_rect(at).unwrap();
    assert!(app.link_at_point(r.x + 1., y).is_some());
    app.state_mut().pan_table(block, r.x - t.left + 4.);
    assert!(app.link_at_point(t.left - 3., y).is_none());
    assert!(app.link_at_point(t.left + 4., y).is_some());
    assert_eq!(
        app.source_offset_at(t.left - 20., y),
        app.source_offset_at(t.left, y)
    );
}

#[test]
fn a_wide_imported_grid_keeps_columns_beyond_sixty_four() {
    let text = format!(
        "|{}tail |\n|{}--- |\n|{}last |\n",
        " c |".repeat(80),
        " --- |".repeat(80),
        " a |".repeat(80)
    );
    let mut app = editor(&text, 400.);
    wide(&mut app, true);
    let (_, v, y) = table(&app, "last");
    app.handle(Event::PanTable {
        x: v.left + 1.,
        y,
        delta: v.extent(),
    });
    let offset = text.find("last").unwrap();
    let rect = app.state().layout().caret_rect(offset).unwrap();
    assert!(rect.x >= v.left && rect.x < v.right());
    assert_eq!(app.source_offset_at(rect.x + 0.1, y), Some(offset));
    assert_eq!(app.state().layout().table_dividers(0).unwrap().len(), 80);
    assert_eq!(app.text(), text);
}
