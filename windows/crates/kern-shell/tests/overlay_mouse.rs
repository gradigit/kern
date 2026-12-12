//! Mouse policy for the list overlay: row hit testing against the paint plan,
//! click-to-select, click-again/double-click to accept, click-away to cancel,
//! wheel scrolling with clamping, the shared behavior of the three picker
//! pages, modal stacking and a seeded randomized mouse driver.
//!
//! Files go under `.swarm/scratch/KU-win-036/` inside the repo (never `/tmp`),
//! one directory per test invocation so parallel runs never share state.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use common::app_with;
use kern_core::rng::SplitMix64;
use kern_shell::{App, Config, Effect, Event, MouseEvent, MouseKind, OverlayPaint};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

/// Distinguishes scratch directories within one test process.
static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

/// A fresh scratch directory under the unit's repo scratch root.
fn scratch_dir(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.swarm/scratch/KU-win-036");
    let dir = root.join(format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT_SCRATCH.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// Write `text` to `dir/name` and return the path.
fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create fixture dir");
    }
    std::fs::write(&path, text).expect("write fixture");
    path
}

/// An app over `hello` whose settings remember `paths` as recent files.
fn app_with_recents(paths: &[PathBuf]) -> App<MockMetrics> {
    let config = Config {
        recent_files: paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        ..Config::default()
    };
    app_with("hello", 400.0, 240.0).with_config(config)
}

/// One mouse event with no modifiers.
fn mouse(kind: MouseKind, x: f32, y: f32) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        modifiers: Modifiers::NONE,
    })
}

/// A full click (press and release) at a point.
fn click(app: &mut App<MockMetrics>, x: f32, y: f32) -> Vec<Effect> {
    let mut effects = app.handle(mouse(MouseKind::Down, x, y));
    effects.extend(app.handle(mouse(MouseKind::Up, x, y)));
    effects
}

/// The painted overlay, asserted open.
fn overlay_paint(app: &App<MockMetrics>) -> OverlayPaint {
    app.paint_plan().overlay.expect("the overlay paints")
}

/// The center of the `offset`-th painted row.
fn row_center(paint: &OverlayPaint, offset: usize) -> (f32, f32) {
    let row = &paint.rows[offset];
    (
        paint.rect.x + paint.rect.width / 2.0,
        row.y + row.height / 2.0,
    )
}

/// The selected position, asserted open.
fn selected(app: &App<MockMetrics>) -> usize {
    app.picker()
        .expect("a picker is open")
        .1
        .selected()
        .unwrap()
}

/// The paths an effect list asks the host to open.
fn opened(effects: &[Effect]) -> Vec<PathBuf> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenPath(path) => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// Assert the paint window is consistent: one selected row, the selection
/// visible, every row hit-testing back to its filtered position.
fn assert_paint_window(app: &App<MockMetrics>) {
    let Some((_, list)) = app.picker() else {
        return;
    };
    let paint = overlay_paint(app);
    assert_eq!(paint.filtered_count, list.len());
    if list.is_empty() {
        assert!(paint.rows.is_empty());
        return;
    }
    let selected = list.selected().expect("a non-empty list has a selection");
    assert_eq!(
        paint.rows.iter().filter(|row| row.selected).count(),
        1,
        "exactly one selected row"
    );
    assert!(
        paint.offset_of(selected).is_some(),
        "the selection {selected} is in the painted window"
    );
    for (offset, row) in paint.rows.iter().enumerate() {
        let position = paint.window_start + offset;
        let rect = paint.row_rect(offset).unwrap();
        assert_eq!(
            paint.row_at(rect.x + 1.0, row.y + row.height / 2.0),
            Some(position),
            "row {offset} hit-tests to its filtered position"
        );
        assert!(
            row.y >= paint.rect.y && row.y + row.height <= paint.rect.y + paint.rect.height,
            "row {offset} stays in the panel"
        );
    }
    assert!(paint.row_at(paint.rect.x + 1.0, paint.query_y).is_none());
    assert!(paint.row_at(paint.rect.x + 1.0, paint.footer_y).is_none());
    assert!(!paint.is_inside_panel(paint.rect.x - 1.0, paint.rect.y - 1.0));
    assert!(paint.is_inside_panel(paint.rect.x, paint.rect.y));
}

// -- click policy ---------------------------------------------------------

#[test]
fn a_click_selects_a_row_and_the_next_click_accepts_it() {
    let dir = scratch_dir("click-select");
    let paths: Vec<PathBuf> = (0..4)
        .map(|index| file(&dir, &format!("file-{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);

    let (x, y) = row_center(&paint, 2);
    let effects = click(&mut app, x, y);
    assert_eq!(selected(&app), 2, "the press selects the row under it");
    assert!(opened(&effects).is_empty(), "one click only selects");

    // The selected row is clicked again: the release accepts it.
    let paint = overlay_paint(&app);
    let offset = paint.offset_of(2).expect("selected row visible");
    let (x, y) = row_center(&paint, offset);
    let effects = click(&mut app, x, y);
    assert_eq!(opened(&effects), vec![paths[2].clone()]);
    assert!(app.quick_open().is_none(), "accept closes the overlay");
}

#[test]
fn a_double_click_selects_and_accepts_the_row_under_it() {
    let dir = scratch_dir("double");
    let paths: Vec<PathBuf> = (0..4)
        .map(|index| file(&dir, &format!("file-{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);

    // A double click on an unselected row selects and accepts it in one go.
    let (x, y) = row_center(&paint, 3);
    let effects = app.handle(mouse(MouseKind::DoubleClick, x, y));
    assert_eq!(opened(&effects), vec![paths[3].clone()]);
    assert!(app.quick_open().is_none());
}

#[test]
fn a_click_away_cancels_and_the_header_and_footer_are_inert() {
    let dir = scratch_dir("inert");
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| file(&dir, &format!("file-{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayMove(2));
    let paint = overlay_paint(&app);

    // The query row and the footer are inside the panel: no selection change,
    // no cancel.
    let (x, y) = (
        paint.rect.x + 4.0,
        paint.query_y + paint.rows[0].height / 2.0,
    );
    click(&mut app, x, y);
    assert!(app.quick_open().is_some());
    assert_eq!(selected(&app), 2);
    click(&mut app, paint.rect.x + 4.0, paint.footer_y);
    assert!(app.quick_open().is_some());
    assert_eq!(selected(&app), 2);

    // Outside the panel: the press cancels, and the click does not also place
    // the caret in the editor behind it.
    let caret = app.state().caret();
    let effects = app.handle(mouse(
        MouseKind::Down,
        paint.rect.x - 1.0,
        paint.rect.y - 1.0,
    ));
    assert!(app.quick_open().is_none(), "click away cancels");
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn a_drag_between_press_and_release_does_not_accept() {
    let dir = scratch_dir("drag");
    let paths: Vec<PathBuf> = (0..6)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 2);
    app.handle(mouse(MouseKind::Down, x, y));
    assert_eq!(selected(&app), 2);

    // Drag to another row and release there: the press row and the release
    // row disagree, so nothing is accepted.
    let (drag_x, drag_y) = row_center(&paint, 4);
    app.handle(mouse(MouseKind::Drag, drag_x, drag_y));
    let effects = app.handle(mouse(MouseKind::Up, drag_x, drag_y));
    assert!(opened(&effects).is_empty());
    assert!(app.quick_open().is_some());
    assert_eq!(selected(&app), 2, "a drag never changes the selection");
}

#[test]
fn the_double_click_after_a_click_accept_is_swallowed() {
    let dir = scratch_dir("swallow");
    let paths: Vec<PathBuf> = (0..3)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    click(&mut app, x, y);
    assert!(app.quick_open().is_none(), "the click accepted the row");

    // Windows sends the double click of the same gesture next: it must not
    // select a word in the editor behind the closed overlay.
    let before = app.state().selection();
    app.handle(mouse(MouseKind::DoubleClick, 16.0, 5.0));
    assert_eq!(app.state().selection(), before);

    // A fresh gesture starts with a press, which clears the flag: its double
    // click acts on the editor again.
    app.handle(mouse(MouseKind::Down, 16.0, 5.0));
    app.handle(mouse(MouseKind::Up, 16.0, 5.0));
    app.handle(mouse(MouseKind::DoubleClick, 16.0, 5.0));
    assert_eq!(
        app.state().selection().range(),
        0..5,
        "the word is selected by a fresh double click"
    );
}

#[test]
fn a_double_click_accepts_the_pressed_row_not_the_one_under_the_moved_window() {
    // F-TR-001: the first click recenters the window, so the double click's
    // point resolves to a different row. The accept must use the press row.
    let dir = scratch_dir("double-target");
    let paths: Vec<PathBuf> = (0..20)
        .map(|index| file(&dir, &format!("item-{index:02}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);
    assert!(paint.rows.len() < 20, "the list is windowed");
    let (x, y) = row_center(&paint, 5);
    let pressed = paint.window_start + 5;

    app.handle(mouse(MouseKind::Down, x, y));
    assert_eq!(selected(&app), pressed);
    let moved = overlay_paint(&app);
    assert_ne!(moved.window_start, paint.window_start, "the window moved");
    assert_ne!(
        moved.row_at(x, y),
        Some(pressed),
        "the same point hits another row now"
    );
    app.handle(mouse(MouseKind::Up, x, y));

    let effects = app.handle(mouse(MouseKind::DoubleClick, x, y));
    assert_eq!(
        opened(&effects),
        vec![paths[pressed].clone()],
        "the pressed row is accepted, not the row under the moved window"
    );
    assert!(app.quick_open().is_none());
}

#[test]
fn the_rest_of_an_accepting_multi_click_gesture_never_reaches_the_editor() {
    // F-AR-001/F-TR-003: after an accept, the derived double click and the
    // third click of a triple click must not select a word or a line.
    let dir = scratch_dir("triple");
    let paths: Vec<PathBuf> = (0..3)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    let selection = app.state().selection();
    let caret = app.state().caret();

    // The row is already selected: the release accepts it.
    app.handle(mouse(MouseKind::Down, x, y));
    let effects = app.handle(mouse(MouseKind::Up, x, y));
    assert_eq!(opened(&effects), vec![paths[0].clone()]);
    assert!(app.quick_open().is_none());

    // The rest of the gesture: derived double click, up, third click, up.
    for kind in [
        MouseKind::DoubleClick,
        MouseKind::Up,
        MouseKind::TripleClick,
        MouseKind::Up,
    ] {
        let effects = app.handle(mouse(kind, x, y));
        assert!(effects.is_empty(), "{kind:?} leaked effects: {effects:?}");
    }
    assert_eq!(app.state().selection(), selection);
    assert_eq!(app.state().caret(), caret);
    assert_eq!(app.text(), "hello");
}

#[test]
fn a_double_click_away_dismisses_without_touching_the_editor() {
    // F-AR-003/F-TR-003: the press cancels the picker; the derived double
    // click must not then select a word in the editor.
    let dir = scratch_dir("away");
    let path = file(&dir, "only.md", "");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    // A point over the editor text but outside the centered panel.
    let (x, y) = (1.0, 5.0);

    app.handle(mouse(MouseKind::Down, x, y));
    assert!(app.quick_open().is_none(), "click away cancels");
    let selection = app.state().selection();
    for kind in [MouseKind::Up, MouseKind::DoubleClick, MouseKind::Up] {
        app.handle(mouse(kind, x, y));
    }
    assert_eq!(
        app.state().selection(),
        selection,
        "the dismissing gesture is consumed entirely"
    );
}

#[test]
fn a_click_that_dismisses_the_picker_does_not_also_focus_the_find_strip() {
    // F-AR-004: the press belongs to the picker (it cancels it); its release
    // must not be delivered to the find strip below.
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::FindOpen);
    assert!(app.find_focused());
    app.handle(Event::QuickOpenRequested);
    assert!(!app.find_focused(), "the picker took focus from find");

    let find = app.paint_plan().find.expect("the find strip paints");
    let (x, y) = (10.0, find.y + find.height / 2.0);
    app.handle(mouse(MouseKind::Down, x, y));
    assert!(app.quick_open().is_none(), "click away cancels");
    app.handle(mouse(MouseKind::Up, x, y));
    assert!(
        !app.find_focused(),
        "the release is consumed with its press"
    );
}

#[test]
fn a_pending_press_dies_when_another_layer_or_gesture_takes_over() {
    // F-AR-002: a press survives nothing - a sheet round trip, a drag off the
    // row or a wheel step all end the click gesture, so a later release can
    // never accept.
    let dir = scratch_dir("press-lifetime");
    let paths: Vec<PathBuf> = (0..8)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let line = app.state().metrics().line_height();

    // Settings sheet round trip.
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    app.handle(mouse(MouseKind::Down, x, y));
    app.handle(Event::SettingsOpen);
    app.handle(Event::SettingsClose);
    let effects = app.handle(mouse(MouseKind::Up, x, y));
    assert!(opened(&effects).is_empty(), "the sheet owned the mouse");
    assert!(app.quick_open().is_some());

    // Drag away and back.
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    let (ax, ay) = row_center(&paint, 3);
    app.handle(mouse(MouseKind::Down, x, y));
    app.handle(mouse(MouseKind::Drag, ax, ay));
    app.handle(mouse(MouseKind::Drag, x, y));
    let effects = app.handle(mouse(MouseKind::Up, x, y));
    assert!(opened(&effects).is_empty(), "the drag ended the press");
    assert!(app.quick_open().is_some());

    // Wheel away and back: the selection returns, the press does not.
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    app.handle(mouse(MouseKind::Down, x, y));
    app.handle(Event::Wheel(line));
    app.handle(Event::Wheel(-line));
    assert_eq!(selected(&app), 0, "the wheel moved back to the same row");
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    let effects = app.handle(mouse(MouseKind::Up, x, y));
    assert!(opened(&effects).is_empty(), "the wheel ended the press");
    assert!(app.quick_open().is_some());
}

#[test]
fn the_wheel_remainder_is_dropped_at_a_clamped_end() {
    // F-TR-006: a remainder that could not be applied must not cancel the
    // first row of a reversal.
    let dir = scratch_dir("wheel-remainder");
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let line = app.state().metrics().line_height();
    app.handle(Event::Key(KeyEvent::new(Key::End)));
    let last = app.quick_open().unwrap().len() - 1;
    assert_eq!(selected(&app), last);

    // Two fractional steps down accumulate past one row but cannot move.
    app.handle(Event::Wheel(0.6 * line));
    app.handle(Event::Wheel(0.6 * line));
    assert_eq!(selected(&app), last);
    // Reversing one full row responds immediately.
    app.handle(Event::Wheel(-line));
    assert_eq!(selected(&app), last - 1);
}

#[test]
fn the_empty_message_slot_does_nothing() {
    let dir = scratch_dir("empty-slot");
    let path = file(&dir, "only.md", "");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayQueryChanged("zzz".into()));
    assert!(app.quick_open().unwrap().is_empty());
    let paint = overlay_paint(&app);
    assert!(paint.rows.is_empty());
    // The first row slot holds the message: a click there is inside the panel
    // and does not cancel or select.
    let y = paint.query_y + 22.0 + 11.0;
    click(&mut app, paint.rect.x + 4.0, y);
    assert!(app.quick_open().is_some());
    assert_eq!(app.quick_open().unwrap().query(), "zzz");
}

// -- wheel ----------------------------------------------------------------

#[test]
fn the_wheel_moves_by_rows_and_clamps_at_both_ends() {
    let dir = scratch_dir("wheel");
    let paths: Vec<PathBuf> = (0..20)
        .map(|index| file(&dir, &format!("row-{index:02}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let line = app.state().metrics().line_height();

    // Up at the top: clamped, never wrapped to the last row.
    app.handle(Event::Wheel(-3.0 * line));
    assert_eq!(selected(&app), 0);
    assert_paint_window(&app);

    // One notch down is three rows, and the selection stays visible.
    app.handle(Event::Wheel(3.0 * line));
    assert_eq!(selected(&app), 3);
    assert_paint_window(&app);

    // Down past the end clamps on the last row.
    for _ in 0..20 {
        app.handle(Event::Wheel(3.0 * line));
        assert_paint_window(&app);
    }
    assert_eq!(selected(&app), 19);

    // Up past the top clamps on the first row.
    for _ in 0..20 {
        app.handle(Event::Wheel(-3.0 * line));
        assert_paint_window(&app);
    }
    assert_eq!(selected(&app), 0);
}

#[test]
fn fractional_wheel_deltas_accumulate_instead_of_being_lost() {
    let dir = scratch_dir("wheel-fraction");
    let paths: Vec<PathBuf> = (0..5)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    let line = app.state().metrics().line_height();

    app.handle(Event::Wheel(0.4 * line));
    assert_eq!(selected(&app), 0);
    app.handle(Event::Wheel(0.4 * line));
    assert_eq!(selected(&app), 0);
    app.handle(Event::Wheel(0.4 * line));
    assert_eq!(selected(&app), 1, "1.2 accumulated rows move one");
    // The remainder is kept: another 0.9 rows crosses the next row.
    app.handle(Event::Wheel(0.9 * line));
    assert_eq!(selected(&app), 2);
}

#[test]
fn the_wheel_on_an_empty_list_does_nothing() {
    let dir = scratch_dir("wheel-empty");
    let path = file(&dir, "only.md", "");
    let mut app = app_with_recents(&[path]);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayQueryChanged("zzz".into()));
    let line = app.state().metrics().line_height();
    app.handle(Event::Wheel(3.0 * line));
    assert!(app.quick_open().is_some());
    assert_eq!(app.quick_open().unwrap().selected(), None);
}

// -- the three pages share the policy -------------------------------------

#[test]
fn the_outline_takes_clicks_and_accepts_on_the_second() {
    let mut app = app_with("# One\n\n## Two\n\n### Three\n", 400.0, 240.0);
    app.handle(Event::OutlineRequested);
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 2);
    click(&mut app, x, y);
    assert_eq!(selected(&app), 2);
    let expected = app
        .outline()
        .unwrap()
        .selected_item()
        .unwrap()
        .id
        .parse::<usize>()
        .unwrap();

    let paint = overlay_paint(&app);
    let offset = paint.offset_of(2).unwrap();
    let (x, y) = row_center(&paint, offset);
    click(&mut app, x, y);
    assert!(app.outline().is_none(), "accept closes the outline");
    assert_eq!(app.state().caret().offset, expected, "accept jumps there");
}

#[test]
fn the_command_palette_takes_clicks_and_runs_on_the_second() {
    let mut app = app_with("hello", 400.0, 240.0);
    app.handle(Event::CommandPaletteRequested);
    let paint = overlay_paint(&app);
    // Row 1 is a real row: one click selects it.
    let (x, y) = row_center(&paint, 1);
    click(&mut app, x, y);
    assert_eq!(selected(&app), 1);

    // Narrow to `Settings`; its single row is selected, so one click accepts
    // and opens the sheet above the (now closed) palette.
    app.handle(Event::OverlayQueryChanged("settings".into()));
    let paint = overlay_paint(&app);
    assert_eq!(paint.rows.len(), 1);
    let (x, y) = row_center(&paint, 0);
    click(&mut app, x, y);
    assert!(app.command_palette().is_none());
    assert!(app.settings_open(), "the Settings command ran");
}

#[test]
fn a_filtered_list_accepts_the_clicked_row() {
    let dir = scratch_dir("filtered");
    let alpha = file(&dir, "alpha.md", "");
    let beta = file(&dir, "beta.md", "");
    let mut app = app_with_recents(&[alpha, beta.clone()]);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayQueryChanged("beta".into()));
    let paint = overlay_paint(&app);
    assert_eq!(paint.rows.len(), 1);
    let (x, y) = row_center(&paint, 0);
    let effects = click(&mut app, x, y);
    assert_eq!(opened(&effects), vec![beta]);
}

// -- stacking and the editor fallback -------------------------------------

#[test]
fn no_overlay_means_clicks_reach_the_editor_as_before() {
    let mut app = app_with("hello\nworld", 400.0, 240.0);
    assert!(!app.picker_open());
    let before = app.state().caret();
    app.handle(mouse(MouseKind::Down, 3.0 * 8.0, 5.0));
    app.handle(mouse(MouseKind::Up, 3.0 * 8.0, 5.0));
    assert_ne!(app.state().caret(), before, "the click placed the caret");
    assert_eq!(app.text(), "hello\nworld", "the click never edits");
}

#[test]
fn the_settings_sheet_above_the_picker_swallows_mouse_events() {
    let dir = scratch_dir("stacking");
    let paths: Vec<PathBuf> = (0..6)
        .map(|index| file(&dir, &format!("f{index}.md"), ""))
        .collect();
    let mut app = app_with_recents(&paths);
    app.handle(Event::QuickOpenRequested);
    app.handle(Event::OverlayMove(1));
    let paint = overlay_paint(&app);
    app.handle(Event::SettingsOpen);
    let before = selected(&app);
    let line = app.state().metrics().line_height();

    // Clicks and the wheel over the picker are dropped while the sheet is
    // topmost: it owns the mouse even where the picker is painted.
    let (x, y) = row_center(&paint, 3);
    click(&mut app, x, y);
    app.handle(Event::Wheel(3.0 * line));
    assert!(app.settings_open());
    assert_eq!(selected(&app), before, "the picker did not move");

    // Closing the sheet gives the mouse back to the picker.
    app.handle(Event::SettingsClose);
    let paint = overlay_paint(&app);
    let (x, y) = row_center(&paint, 0);
    click(&mut app, x, y);
    assert_eq!(selected(&app), paint.window_start);
}

// -- seeded randomized mouse driver ---------------------------------------

/// A random short query from the filter alphabet.
fn random_query(rng: &mut SplitMix64) -> String {
    const CHARS: [char; 8] = ['f', 'i', 'l', 'e', '-', '/', 'A', '0'];
    (0..rng.below(8))
        .map(|_| CHARS[rng.below(CHARS.len())])
        .collect()
}

/// A snapshot of the observable state a swallowed event must not change.
#[derive(Debug, PartialEq)]
struct Snapshot {
    text: String,
    selection: kern_view::Selection,
    caret: kern_view::Caret,
    picker: Option<(usize, Option<usize>)>,
}

impl Snapshot {
    fn of(app: &App<MockMetrics>) -> Self {
        Self {
            text: app.text(),
            selection: app.state().selection(),
            caret: app.state().caret(),
            picker: app.picker().map(|(_, list)| (list.len(), list.selected())),
        }
    }
}

/// The documented mouse policy, modelled independently of the app.
#[derive(Debug, Default)]
struct MouseModel {
    /// The rest of an accepted/dismissed gesture is swallowed until a press.
    suppress: bool,
    /// The pending press, if any.
    press: Option<PressModel>,
    /// Rows the wheel still owes the selection, in rows.
    wheel: f32,
}

/// One press in the model.
#[derive(Debug, Clone, Copy)]
struct PressModel {
    position: usize,
    was_selected: bool,
    x: f32,
    y: f32,
}

/// What one event is expected to do, per the model.
#[derive(Debug)]
enum Expected {
    /// Nothing beyond the general invariants.
    None,
    /// The event is swallowed: no observable state changes.
    Swallowed,
    /// A row press selects this filtered position.
    Selected(usize),
    /// The gesture accepts this filtered position.
    Accepted(usize),
    /// The gesture dismisses the picker.
    Cancelled,
    /// The wheel leaves this filtered position selected.
    Wheel(usize),
}

impl MouseModel {
    /// Predict one event from the model and the pre-event app state, updating
    /// the model. `paint` is the pre-event paint plan.
    fn step(&mut self, event: &Event, paint: &OverlayPaint, app: &App<MockMetrics>) -> Expected {
        let selected = app.quick_open().and_then(|overlay| overlay.selected());
        let len = app.quick_open().map_or(0, |overlay| overlay.len());
        match event {
            Event::Mouse(mouse) => {
                if self.suppress {
                    if mouse.kind != MouseKind::Down {
                        return Expected::Swallowed;
                    }
                    // A press starts a new gesture.
                    self.suppress = false;
                }
                let hit = paint.row_at(mouse.x, mouse.y);
                match mouse.kind {
                    MouseKind::Down => {
                        let was_selected = hit.is_some() && selected == hit;
                        self.press = hit.map(|position| PressModel {
                            position,
                            was_selected,
                            x: mouse.x,
                            y: mouse.y,
                        });
                        match hit {
                            Some(position) => Expected::Selected(position),
                            None if !paint.is_inside_panel(mouse.x, mouse.y) => {
                                self.suppress = true;
                                Expected::Cancelled
                            }
                            None => Expected::None,
                        }
                    }
                    MouseKind::Up => {
                        let Some(press) = self.press else {
                            return Expected::None;
                        };
                        if press.was_selected
                            && hit == Some(press.position)
                            && selected == Some(press.position)
                        {
                            self.press = None;
                            self.suppress = true;
                            Expected::Accepted(press.position)
                        } else {
                            Expected::None
                        }
                    }
                    MouseKind::DoubleClick => {
                        // The press wins over the hit when the window moved.
                        let pressed = self.press.take().filter(|press| {
                            (mouse.x - press.x).abs() <= 4.0 && (mouse.y - press.y).abs() <= 4.0
                        });
                        let position = pressed.map(|press| press.position).or(hit);
                        if let Some(position) = position {
                            self.suppress = true;
                            Expected::Accepted(position)
                        } else if !paint.is_inside_panel(mouse.x, mouse.y) {
                            self.suppress = true;
                            Expected::Cancelled
                        } else {
                            Expected::None
                        }
                    }
                    MouseKind::Drag => {
                        if let Some(press) = self.press {
                            if hit != Some(press.position) {
                                self.press = None;
                            }
                        }
                        Expected::None
                    }
                    MouseKind::TripleClick => Expected::None,
                }
            }
            Event::Wheel(delta) => {
                let line = app.state().metrics().line_height();
                self.wheel += delta / line;
                let whole = self.wheel.trunc();
                let steps = whole as i32 as i64;
                if steps != 0 {
                    // A whole-row step ends a pending press.
                    self.press = None;
                }
                let Some(current) = selected else {
                    // No rows: a whole step is dropped, a fraction kept.
                    if steps != 0 {
                        self.wheel = 0.0;
                    }
                    return Expected::None;
                };
                // Step row by row, independently of the app's trunc arithmetic.
                let next = (current as i64 + steps).clamp(0, len as i64 - 1) as usize;
                if steps != 0 {
                    if next == current {
                        // Clamped end: the unapplied remainder is dropped.
                        self.wheel = 0.0;
                    } else {
                        self.wheel -= whole;
                    }
                }
                Expected::Wheel(next)
            }
            // Keyboard and query edits end a pending press.
            _ => {
                self.press = None;
                Expected::None
            }
        }
    }
}

/// One random event over an open overlay, shaped by the model's pending state
/// so presses get paired with releases and double clicks.
fn random_mouse_event(rng: &mut SplitMix64, paint: &OverlayPaint, model: &MouseModel) -> Event {
    match rng.below(12) {
        0 | 1 => Event::Wheel((rng.below(160) as f32 - 80.0) * 0.5),
        2 => Event::OverlayQueryChanged(random_query(rng)),
        3 => Event::Key(KeyEvent::new(Key::Down)),
        4 => Event::Key(KeyEvent::new(Key::Up)),
        5 => Event::Key(KeyEvent::new(Key::PageDown)),
        6 if !paint.rows.is_empty() => {
            let (x, y) = row_center(paint, rng.below(paint.rows.len()));
            mouse(MouseKind::Down, x, y)
        }
        7 => model
            .press
            .map_or(Event::Key(KeyEvent::new(Key::Home)), |press| {
                mouse(MouseKind::Up, press.x, press.y)
            }),
        8 => model
            .press
            .map_or(Event::Key(KeyEvent::new(Key::End)), |press| {
                mouse(MouseKind::DoubleClick, press.x, press.y)
            }),
        9 if !paint.rows.is_empty() => {
            let (x, y) = row_center(paint, rng.below(paint.rows.len()));
            mouse(MouseKind::DoubleClick, x, y)
        }
        10 => mouse(MouseKind::Down, paint.rect.x - 1.0, paint.rect.y - 1.0),
        11 if !paint.rows.is_empty() => {
            let (x, y) = row_center(paint, rng.below(paint.rows.len()));
            mouse(MouseKind::Drag, x, y)
        }
        _ => mouse(
            MouseKind::Up,
            paint.rect.x + 2.0,
            paint.rows.first().map_or(paint.query_y, |row| row.y + 1.0),
        ),
    }
}

#[test]
fn seeded_randomized_mouse_events_match_the_policy_model() {
    let dir = scratch_dir("seeded");
    let paths: Vec<PathBuf> = (0..12)
        .map(|index| {
            file(
                &dir,
                &format!("doc-{index:02}.md"),
                &format!("document {index}"),
            )
        })
        .collect();
    let mut counts = Counts::default();
    for round in 0..6 {
        let mut rng = SplitMix64::new(0x5EED_0036 + round);
        let mut app = app_with_recents(&paths);
        let mut model = MouseModel::default();
        for step in 0..140 {
            let context = format!("round {round} step {step}");
            if app.quick_open().is_none() {
                app.handle(Event::QuickOpenRequested);
                // A new page is a new session for the press and the wheel
                // remainder; the gesture suppression survives (the derived
                // messages of the old gesture may still arrive).
                model.press = None;
                model.wheel = 0.0;
                continue;
            }
            let paint = overlay_paint(&app);
            let event = random_mouse_event(&mut rng, &paint, &model);
            let expected = model.step(&event, &paint, &app);
            let snapshot = Snapshot::of(&app);
            let expected_path = match expected {
                Expected::Accepted(position) => {
                    let overlay = app.quick_open().expect("accepted from a list");
                    Some(PathBuf::from(
                        &overlay.items()[overlay.filtered()[position]].id,
                    ))
                }
                _ => None,
            };
            let effects = app.handle(event.clone());
            match expected {
                Expected::None => {}
                Expected::Swallowed => {
                    counts.swallowed += 1;
                    assert_eq!(
                        Snapshot::of(&app),
                        snapshot,
                        "{context}: {event:?} must be swallowed"
                    )
                }
                Expected::Selected(position) => {
                    counts.selected += 1;
                    assert!(app.quick_open().is_some(), "{context}: {event:?}");
                    assert_eq!(selected(&app), position, "{context}: {event:?}");
                }
                Expected::Accepted(_) => {
                    counts.accepted += 1;
                    assert!(app.quick_open().is_none(), "{context}: {event:?}");
                    assert_eq!(
                        opened(&effects),
                        vec![expected_path.expect("an accepted row")],
                        "{context}: {event:?}"
                    );
                }
                Expected::Cancelled => {
                    counts.cancelled += 1;
                    assert!(app.quick_open().is_none(), "{context}: {event:?}");
                }
                Expected::Wheel(position) => {
                    counts.wheel += 1;
                    assert_eq!(selected(&app), position, "{context}: {event:?}");
                }
            }
            assert_paint_window(&app);
        }
    }
    // The seeds must exercise every policy branch, or the driver proves less
    // than it looks like it does.
    assert!(counts.swallowed > 0, "no swallowed gesture: {counts:?}");
    assert!(counts.accepted > 0, "no accept: {counts:?}");
    assert!(counts.cancelled > 0, "no click-away: {counts:?}");
    assert!(counts.selected > 0, "no row selection: {counts:?}");
    assert!(counts.wheel > 0, "no wheel: {counts:?}");
}

/// How many times the driver exercised each policy branch.
#[derive(Debug, Default)]
struct Counts {
    swallowed: usize,
    accepted: usize,
    cancelled: usize,
    selected: usize,
    wheel: usize,
}
