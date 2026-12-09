//! Viewport: the scroll offset follows the caret and clamps at the document
//! bounds.

mod common;

use common::state_with;
use kern_view::{Caret, Command, Motion};

/// 40 source lines, one paragraph, 20 px per line.
fn document() -> String {
    let mut text = String::new();
    for line in 0..40 {
        text.push_str(&format!("line {line}\n"));
    }
    text
}

fn caret_visible(state: &kern_view::EditorState) -> bool {
    let Some(rect) = state.caret_rect() else {
        return true;
    };
    rect.y >= state.scroll() - 0.01
        && rect.bottom() <= state.scroll() + state.viewport_height() + 0.01
}

#[test]
fn scroll_follows_the_caret_down_and_up() {
    let mut state = state_with(&document(), 400.0, 100.0);
    assert_eq!(state.scroll(), 0.0);
    state.set_caret(Caret::before(0));
    for _ in 0..20 {
        state.apply(Command::Move(Motion::Down));
        assert!(
            caret_visible(&state),
            "caret left the viewport at {:?}",
            state.caret()
        );
    }
    assert!(state.scroll() > 0.0, "the view scrolled to follow");
    for _ in 0..30 {
        state.apply(Command::Move(Motion::Up));
        assert!(caret_visible(&state));
    }
    assert_eq!(
        state.scroll(),
        0.0,
        "back at the top the scroll clamps to 0"
    );
}

#[test]
fn scroll_clamps_at_the_document_bounds() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::ScrollTo(-100.0));
    assert_eq!(state.scroll(), 0.0);
    state.apply(Command::ScrollTo(1e9));
    let max = state.layout().total_height() - state.viewport_height();
    assert!(
        (state.scroll() - max).abs() < 0.01,
        "{} vs {max}",
        state.scroll()
    );
    state.apply(Command::Scroll(1e9));
    assert!((state.scroll() - max).abs() < 0.01);
    state.apply(Command::Scroll(-1e9));
    assert_eq!(state.scroll(), 0.0);
}

#[test]
fn document_end_scrolls_to_the_bottom() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::Move(Motion::DocumentEnd));
    let max = (state.layout().total_height() - state.viewport_height()).max(0.0);
    assert!((state.scroll() - max).abs() < 0.01);
}

#[test]
fn an_explicit_scroll_is_kept_until_the_next_motion() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::Move(Motion::DocumentEnd));
    assert!(state.scroll() > 0.0);
    state.apply(Command::ScrollTo(0.0));
    assert_eq!(state.scroll(), 0.0, "an explicit scroll is not fought");
    // The next motion follows the caret again, which is at the document end.
    state.apply(Command::Move(Motion::Right));
    assert!(state.scroll() > 0.0, "the view jumped back to the caret");
}

#[test]
fn viewport_height_changes_reclamp() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::ScrollTo(1e9));
    assert!(state.scroll() > 0.0);
    state.apply(Command::SetViewportHeight(10_000.0));
    assert_eq!(state.scroll(), 0.0, "everything fits: no scroll");
    let viewport = state.viewport();
    assert_eq!(viewport.top, 0.0);
    assert_eq!(viewport.lines.start, 0);
    assert_eq!(viewport.lines.end, state.layout().line_count());
}

#[test]
fn viewport_lists_the_visible_lines() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::ScrollTo(200.0));
    let viewport = state.viewport();
    assert_eq!(viewport.top, 200.0);
    assert_eq!(viewport.height, 100.0);
    assert!(!viewport.lines.is_empty());
    for line in state
        .layout()
        .lines()
        .skip(viewport.lines.start)
        .take(viewport.lines.len())
    {
        assert!(line.bottom() > viewport.top);
        assert!(line.y < viewport.top + viewport.height);
    }
}

#[test]
fn set_width_command_keeps_the_caret_in_view() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::Move(Motion::DocumentEnd));
    state.apply(Command::SetWidth(20.0));
    assert!(
        caret_visible(&state),
        "narrowing must keep the caret in view (scroll {}, caret {:?})",
        state.scroll(),
        state.caret_rect()
    );

    // The setter and the command agree.
    let mut setter = state_with(&document(), 400.0, 100.0);
    setter.apply(Command::Move(Motion::DocumentEnd));
    setter.set_width(20.0);
    assert_eq!(setter.scroll(), state.scroll());
    assert_eq!(setter.caret(), state.caret());
}

#[test]
fn shrinking_the_viewport_keeps_the_caret_in_view() {
    let mut state = state_with(&document(), 400.0, 100.0);
    state.apply(Command::Move(Motion::DocumentEnd));
    state.apply(Command::SetViewportHeight(20.0));
    assert!(caret_visible(&state), "caret {:?}", state.caret_rect());
}

#[test]
fn outcome_flags_cover_every_repaint_cause() {
    let mut state = state_with(&document(), 400.0, 100.0);
    let outcome = state.apply(Command::Scroll(10.0));
    assert!(outcome.viewport_changed);
    assert!(outcome.needs_repaint());

    let outcome = state.apply(Command::Scroll(-10.0));
    assert!(outcome.viewport_changed, "scrolled back to the top");

    let outcome = state.apply(Command::Scroll(-10.0));
    assert!(
        !outcome.viewport_changed,
        "already at the top: nothing moved"
    );
    assert!(!outcome.needs_repaint());

    let outcome = state.apply(Command::SetViewportHeight(120.0));
    assert!(outcome.viewport_changed, "the visible window changed");
    assert!(outcome.needs_repaint());

    let outcome = state.apply(Command::Move(Motion::Right));
    assert!(outcome.selection_changed);
    assert!(outcome.needs_repaint());

    state.apply(Command::Move(Motion::DocumentStart));
    let outcome_at_start = state.apply(Command::Move(Motion::Left));
    assert!(!outcome_at_start.needs_repaint(), "nothing changed at 0");
}
