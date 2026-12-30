//! Input method ownership in the command, outline and recent file filters.

mod common;

use common::{app_with, key, scratch_dir};
use kern_shell::{App, CompositionEvent::*, Config, Effect, Event};
use kern_view::{Key, MockMetrics};

fn input(app: &mut App<MockMetrics>, event: kern_shell::CompositionEvent) {
    app.handle(Event::Composition(event));
}

fn query(app: &App<MockMetrics>) -> &str {
    app.picker().unwrap().1.query()
}

const SOURCE: &str = "# Intro\n\n## 한글\n\nend";

#[test]
fn composing_in_any_picker_only_filters_on_commit() {
    let dir = scratch_dir("ime-recents");
    let path = dir.join("한글.md");
    std::fs::write(&path, "recent").unwrap();
    for event in [
        Event::QuickOpenRequested,
        Event::OutlineRequested,
        Event::CommandPaletteRequested,
    ] {
        let mut app = app_with(SOURCE, 560., 360.).with_config(Config {
            recent_files: vec![path.to_string_lossy().into_owned()],
            ..Config::default()
        });
        let before = app.state().selection();
        app.handle(event);
        let initial = app.picker().unwrap().1.len();
        assert_ne!(initial, 0);
        input(&mut app, Start);
        input(&mut app, Update("ㅎ".into()));
        input(&mut app, Update("하".into()));
        assert_eq!(query(&app), "");
        let plan = app.paint_plan().overlay.unwrap();
        assert_eq!(plan.query, "하");
        assert_eq!(plan.filtered_count, initial);
        assert!(app.state().composition().is_none());
        // A single native message can commit a syllable and start the next
        // one, without another Start or an intervening Cancel.
        input(&mut app, Commit("한".into()));
        input(&mut app, Update("ㄱ".into()));
        assert_eq!(query(&app), "한");
        assert_eq!(app.paint_plan().overlay.unwrap().query, "한ㄱ");
        input(&mut app, Commit("글".into()));
        input(&mut app, Cancel);
        assert_eq!(query(&app), "한글");
        if app.command_palette().is_none() {
            assert_eq!(app.picker().unwrap().1.len(), 1);
            assert!(app
                .picker()
                .unwrap()
                .1
                .selected_item()
                .unwrap()
                .label
                .contains("한글"));
        }
        input(&mut app, Update("取消".into()));
        input(&mut app, Cancel);
        assert_eq!(app.paint_plan().overlay.unwrap().query, "한글");
        app.handle(Event::OverlayCancel);
        assert_eq!(app.state().selection(), before);
        assert_eq!(app.text(), SOURCE);
        assert!(!app.is_dirty());
    }
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn switching_or_closing_a_filter_rejects_the_previous_composition() {
    for change in [
        Event::CommandPaletteRequested,
        Event::OverlayCancel,
        Event::OverlayQueryChanged("new".into()),
        Event::Focus(false),
        Event::SettingsOpen,
    ] {
        let mut app = app_with(SOURCE, 540., 320.);
        app.handle(Event::OutlineRequested);
        input(&mut app, Start);
        input(&mut app, Update("にほ".into()));
        app.handle(change);
        app.handle(Event::SettingsClose);
        app.handle(Event::Focus(true));
        let before = app.picker().map(|(_, list)| list.query().to_owned());
        input(&mut app, Commit("日本".into()));
        input(&mut app, Update("ご".into()));
        input(&mut app, Commit("語".into()));
        input(&mut app, Cancel);
        assert_eq!(
            app.picker().map(|(_, list)| list.query().to_owned()),
            before
        );
        assert_eq!(app.text(), SOURCE);
        assert!(!app.is_dirty());
        assert!(app.state().composition().is_none());
        if !app.picker_open() {
            app.handle(Event::OutlineRequested);
        }
        input(&mut app, Start);
        input(&mut app, Commit("文".into()));
        assert!(query(&app).ends_with('文'));
    }
}

#[test]
fn pending_suffix_stays_visible_and_enter_does_not_accept() {
    use kern_view::TextMetrics;

    for width in [190., 240., 800.] {
        let mut app = app_with(SOURCE, width, 300.);
        app.handle(Event::OutlineRequested);
        input(&mut app, Start);
        input(&mut app, Update("中".into()));
        let before = app.picker().unwrap().1.selected();
        for k in [
            Key::Down,
            Key::Up,
            Key::Enter,
            Key::Backspace,
            Key::Char('中'),
        ] {
            key(&mut app, k);
            assert_eq!(app.picker().unwrap().1.selected(), before);
            assert_eq!(query(&app), "");
        }
        key(&mut app, Key::Escape);
        assert!(app.paint_plan().overlay.unwrap().preedit.is_none());
        input(&mut app, Commit("迟".into()));
        assert_eq!(query(&app), "");
        let prefix = "long prefix ".repeat(70);
        app.handle(Event::OverlayQueryChanged(prefix.clone()));
        input(&mut app, Start);
        input(&mut app, Update("한\n글".into()));
        let header = app.paint_plan().overlay.unwrap();
        let metric = app.state().metrics();
        let cell = header.preedit.unwrap();
        assert!(header.query.starts_with('…'), "{header:?}");
        assert!(header.query.ends_with("fix 한글"), "{header:?}");
        assert_eq!(cell.width, metric.run_advance("한글"));
        assert_eq!(cell.y, header.query_y);
        assert!(cell.right() + metric.run_advance(&header.count) < header.rect.right());
        assert_eq!(query(&app), prefix);
        input(&mut app, Cancel);
        assert_eq!(query(&app), prefix);
        assert_eq!(app.text(), SOURCE);
    }
}

#[test]
fn a_late_result_after_open_or_focus_loss_never_enters_the_new_target() {
    for event in [None, Some(Event::OutlineRequested), Some(Event::FindOpen)] {
        for reopen in [false, true] {
            let mut app = app_with(SOURCE, 480., 300.);
            if let Some(input_target) = event.clone() {
                app.handle(input_target);
            }
            input(&mut app, Start);
            input(&mut app, Update("消".into()));
            if reopen {
                app.open_text("other.md".into(), "second");
            } else {
                app.handle(Event::Focus(false));
                app.handle(Event::Focus(true));
            }
            input(&mut app, Commit("取消".into()));
            input(&mut app, Cancel);
            assert_eq!(app.text(), if reopen { "second" } else { SOURCE });
            assert!(!app.is_dirty());
            assert!(app.state().composition().is_none());
        }
    }
}

#[test]
fn backspace_removes_one_committed_grapheme_from_the_filter() {
    let mut app = app_with(SOURCE, 460., 240.);
    app.handle(Event::CommandPaletteRequested);
    app.handle(Event::Text("a".into()));
    for s in ["각", "か\u{3099}", "👩‍💻", "🇰🇷"] {
        input(&mut app, Start);
        input(&mut app, Commit(s.to_owned()));
        input(&mut app, Cancel);
        key(&mut app, Key::Backspace);
        assert_eq!(query(&app), "a");
    }
    assert_eq!(app.text(), SOURCE);
}

#[test]
fn document_preedit_cannot_move_to_the_outline_and_commit_there() {
    let mut app = app_with(SOURCE, 480., 320.);
    input(&mut app, Start);
    input(&mut app, Update("临时".into()));
    app.handle(Event::OutlineRequested);
    input(&mut app, Commit("临时".into()));
    assert_eq!(query(&app), "");
    input(&mut app, Start);
    input(&mut app, Update("한".into()));
    input(&mut app, Commit("한\n글".into()));
    assert_eq!(query(&app), "한글");
    let effects = key(&mut app, Key::Enter);
    assert!(effects.contains(&Effect::Repaint));
    assert!(!app.picker_open());
    assert_eq!(
        app.state().selection().range().start,
        SOURCE.find("한글").unwrap()
    );
    assert_eq!(app.text(), SOURCE);
    assert!(!app.is_dirty());
}
