//! IME composition and DPI events through the headless app: the provisional
//! string is painted as an underlined overlay, never inserted until commit,
//! and a metrics change re-lays out while keeping the caret.

mod common;

use common::{app_with, repaints};
use kern_shell::{CompositionEvent, Effect, Event, Style};
use kern_view::{Caret, MockMetrics, Selection, TextMetrics};

fn composition_event(event: CompositionEvent) -> Event {
    Event::Composition(event)
}

#[test]
fn ime_composition_paints_underlined_and_commits_once() {
    let mut app = app_with("hello world", 400.0, 120.0);
    app.state_mut().set_caret(Caret::before(5));

    let effects = app.handle(composition_event(CompositionEvent::Start));
    assert!(repaints(&effects), "start repaints: {effects:?}");
    assert_eq!(app.text(), "hello world");

    let effects = app.handle(composition_event(CompositionEvent::Update("にほ".into())));
    assert!(repaints(&effects), "update repaints: {effects:?}");
    assert_eq!(
        app.text(),
        "hello world",
        "the provisional text is not in the document"
    );
    let plan = app.paint_plan();
    let run = plan.lines[0]
        .composition
        .clone()
        .expect("the composition paints on the caret line");
    assert_eq!(run.text, "にほ");
    assert_eq!(
        run.style,
        Style::Composition,
        "the run is the underlined overlay"
    );
    assert_eq!(run.x, 5.0 * MockMetrics::MONOSPACE_ADVANCE);
    assert_eq!(run.width, 2.0 * MockMetrics::MONOSPACE_ADVANCE);

    let effects = app.handle(composition_event(CompositionEvent::Commit("にほん".into())));
    assert!(repaints(&effects), "commit repaints: {effects:?}");
    assert_eq!(app.text(), "helloにほん world", "committed exactly once");
    assert!(app.state().composition().is_none());
    let plan = app.paint_plan();
    assert!(
        plan.lines.iter().all(|line| line.composition.is_none()),
        "the overlay is gone after commit"
    );
}

#[test]
fn ime_cancel_drops_the_overlay() {
    let mut app = app_with("abc", 400.0, 120.0);
    app.state_mut().set_caret(Caret::before(1));
    app.handle(composition_event(CompositionEvent::Start));
    app.handle(composition_event(CompositionEvent::Update("xy".into())));
    let effects = app.handle(composition_event(CompositionEvent::Cancel));
    assert!(repaints(&effects));
    assert_eq!(app.text(), "abc");
    assert!(app.state().composition().is_none());
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .all(|line| line.composition.is_none()));
}

#[test]
fn ime_commit_replaces_the_selection_anchored_at_start() {
    let mut app = app_with("hello world", 400.0, 120.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    app.handle(composition_event(CompositionEvent::Start));
    app.handle(composition_event(CompositionEvent::Update("bye".into())));
    app.handle(composition_event(CompositionEvent::Commit("bye".into())));
    assert_eq!(app.text(), "bye world");
}

#[test]
fn ime_commit_without_start_is_trusted_text() {
    let mut app = app_with("ab", 400.0, 120.0);
    app.state_mut().set_caret(Caret::before(1));
    app.handle(composition_event(CompositionEvent::Commit("X".into())));
    assert_eq!(app.text(), "aXb");
}

#[test]
fn ime_over_the_find_bar_never_reaches_the_document() {
    let mut app = app_with("abc", 400.0, 120.0);
    app.handle(Event::FindOpen);
    app.handle(composition_event(CompositionEvent::Start));
    app.handle(composition_event(CompositionEvent::Update("に".into())));
    app.handle(composition_event(CompositionEvent::Commit("に".into())));
    assert_eq!(app.text(), "abc", "the find fields own the keyboard");
    assert!(app.state().composition().is_none());
}

#[test]
fn dpi_metrics_change_re_lays_out_and_keeps_the_caret() {
    let long: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let mut app = app_with(&long, 400.0, 100.0);
    app.state_mut().set_caret(Caret::before(200));
    app.handle(Event::Wheel(500.0));
    let offset = app.state().caret().offset;
    let height = app.state().layout().total_height();

    let outcome = app.set_metrics(MockMetrics::monospace().with_line_height(40.0));
    assert!(outcome.layout_rebuilt && outcome.needs_repaint());
    assert_eq!(
        app.state().caret().offset,
        offset,
        "caret source offset kept"
    );
    assert!(app.state().layout().total_height() > height);
    assert_eq!(app.state().metrics().line_height(), 40.0);
    let max = (app.state().layout().total_height() - app.state().viewport_height()).max(0.0);
    assert!(app.state().scroll() <= max, "scroll re-clamped");
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .all(|line| line.height == 40.0));
}

#[test]
fn dpi_changed_event_records_the_scale_and_repaints() {
    let mut app = app_with("abc", 400.0, 120.0);
    assert_eq!(app.dpi(), 96);
    let effects = app.handle(Event::DpiChanged(144));
    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(app.dpi(), 144);
    assert_eq!(app.text(), "abc");
}

#[test]
fn dpi_with_the_find_bar_open_resizes_the_strip() {
    let long: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let mut app = app_with(&long, 400.0, 200.0);
    app.handle(Event::FindOpen);
    let strip_before = app.find_strip_height();
    let viewport_before = app.state().viewport_height();
    assert_eq!(viewport_before, 200.0 - strip_before - app.status_height());

    app.set_metrics(MockMetrics::monospace().with_line_height(40.0));
    let strip_after = app.find_strip_height();
    assert!(
        strip_after > strip_before,
        "a taller line makes a taller strip"
    );
    assert_eq!(
        app.state().viewport_height(),
        (200.0 - strip_after - app.status_height()).max(0.0),
        "the editor viewport shrinks by the taller strip and status line"
    );
}

#[test]
fn composition_paints_on_an_empty_document() {
    // F-TR-001: the very first IME composition in a new file must be visible.
    let mut app = app_with("", 400.0, 120.0);
    app.handle(composition_event(CompositionEvent::Start));
    let effects = app.handle(composition_event(CompositionEvent::Update("に".into())));
    assert!(repaints(&effects));
    assert_eq!(app.text(), "", "still an overlay");

    let plan = app.paint_plan();
    let line = plan
        .lines
        .first()
        .expect("the empty document paints a caret line");
    let run = line
        .composition
        .clone()
        .expect("the composition paints on the fallback line");
    assert_eq!(run.text, "に");
    assert_eq!(run.style, Style::Composition);
    assert_eq!(run.x, 0.0);
    assert_eq!(run.width, MockMetrics::MONOSPACE_ADVANCE);

    app.handle(composition_event(CompositionEvent::Commit("に".into())));
    assert_eq!(app.text(), "に");
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .all(|line| line.composition.is_none()));
}

#[test]
fn focus_loss_cancels_a_live_composition() {
    // F-AR-010: an IME that does not cancel on deactivation must not leave
    // the overlay (and the character guard) alive.
    let mut app = app_with("abc", 400.0, 120.0);
    app.state_mut().set_caret(Caret::before(1));
    app.handle(composition_event(CompositionEvent::Start));
    app.handle(composition_event(CompositionEvent::Update("に".into())));
    assert!(app.state().composition().is_some());

    let effects = app.handle(Event::Focus(false));
    assert!(repaints(&effects));
    assert!(app.state().composition().is_none(), "focus loss ends it");
    assert_eq!(app.text(), "abc");
}

#[test]
fn find_focus_cancels_the_editor_composition_with_a_repaint() {
    // F-TR-005 / F-AR-009 / F-RR-001: Cancel used to return before cancelling
    // and the outcome was discarded, so the overlay could stay on screen.
    let mut app = app_with("abc", 400.0, 120.0);
    app.state_mut().set_caret(Caret::before(1));
    app.handle(composition_event(CompositionEvent::Start));
    app.handle(composition_event(CompositionEvent::Update("に".into())));
    app.handle(Event::FindOpen);
    assert!(app.find_focused());

    let effects = app.handle(composition_event(CompositionEvent::Cancel));
    assert!(
        repaints(&effects),
        "dropping the overlay repaints: {effects:?}"
    );
    assert!(app.state().composition().is_none());
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .all(|line| line.composition.is_none()));
}

#[test]
fn composing_in_find_or_replace_only_commits_to_the_original_field() {
    let mut app = app_with("한글 example 한글", 520.0, 260.0);
    app.handle(Event::FindOpen);
    for (commit, update) in [("한", "하"), ("글", "ㄱ")] {
        app.handle(composition_event(CompositionEvent::Start));
        let before = app.find().unwrap().query().to_owned();
        app.handle(composition_event(CompositionEvent::Update(update.into())));
        assert_eq!(
            app.paint_plan().find.unwrap().query,
            format!("{before}{update}")
        );
        assert_eq!(app.find().unwrap().query(), before);
        app.handle(composition_event(CompositionEvent::Commit(commit.into())));
    }
    assert_eq!(app.find().unwrap().query(), "한글");
    assert_eq!(app.find().unwrap().state().match_count(), 2);
    app.handle(Event::FindToggleReplace);
    app.handle(composition_event(CompositionEvent::Update("替".into())));
    assert_eq!(app.paint_plan().find.unwrap().replace, "替");
    app.handle(composition_event(CompositionEvent::Commit("替え".into())));
    assert_eq!(app.paint_plan().find.unwrap().replace, "替え");
    app.handle(composition_event(CompositionEvent::Update("取消".into())));
    app.handle(Event::FindClose);
    app.handle(composition_event(CompositionEvent::Commit("取消".into())));
    assert_eq!(app.text(), "한글 example 한글");
    assert!(!app.is_dirty());
}

#[test]
fn pasting_into_a_focused_find_field_leaves_the_document_alone() {
    let mut app = app_with("hello 한글", 480.0, 200.0);
    app.handle(Event::FindOpen);
    let paste =
        kern_view::KeyEvent::new(kern_view::Key::Char('v')).with(kern_view::Modifiers::CTRL);
    let effects = app.handle(Event::Key(paste));
    assert!(effects.contains(&Effect::RequestClipboard));
    app.handle(Event::Clipboard(Some("한글\n".into())));
    assert_eq!(app.find().unwrap().query(), "한글");
    assert_eq!(app.text(), "hello 한글");
    assert!(!app.is_dirty());
}

#[test]
fn a_commit_without_text_or_start_cannot_erase_a_selection() {
    let mut app = app_with("한글 text", 480.0, 200.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::after(6)));
    app.handle(composition_event(CompositionEvent::Commit(String::new())));
    assert_eq!(app.text(), "한글 text");
    assert_eq!(app.state().selected_source(), "한글");
}
