//! The DPI metrics seam: `EditorState::set_metrics` re-lays out, keeps the
//! caret's source offset, re-clamps the scroll and updates the viewport.

mod common;

use common::{assert_layout_is_fresh_with_metrics, assert_valid, state, state_with};
use kern_view::{Caret, MockMetrics, Selection, TextMetrics};

#[test]
fn set_metrics_preserves_the_caret_and_re_measures() {
    let text = "alpha beta gamma delta epsilon zeta eta theta iota";
    let mut state = state_with(text, 80.0, 120.0);
    state.set_caret(Caret::before(17));
    let offset = state.caret().offset;
    let old_height = state.layout().total_height();

    let outcome = state.set_metrics(
        MockMetrics::monospace()
            .with_line_height(40.0)
            .with_ascent(30.0),
    );
    assert!(outcome.layout_rebuilt, "the whole document re-measures");
    assert!(outcome.needs_repaint());
    assert_eq!(
        state.caret().offset,
        offset,
        "the source offset is preserved"
    );
    assert_eq!(state.selection().head, state.caret());
    for line in state.layout().lines() {
        assert_eq!(line.height, 40.0, "line {} uses the new height", line.block);
        assert_eq!(line.baseline, 30.0);
    }
    assert!(state.layout().total_height() > old_height);
    assert_eq!(state.viewport_height(), 120.0);
    assert_layout_is_fresh_with_metrics(&state);
    assert_valid(&state);
}

#[test]
fn set_metrics_re_clamps_the_scroll() {
    let long: String = (0..100).map(|line| format!("line {line}\n")).collect();
    let mut state = state_with(&long, 400.0, 100.0);
    state.scroll_to(f32::INFINITY);
    let bottom = state.scroll();
    assert!(bottom > 0.0);

    // A much shorter document: the old scroll is past the end.
    let outcome = state.set_metrics(MockMetrics::monospace().with_line_height(5.0));
    assert!(outcome.viewport_changed);
    assert!(
        state.scroll() < bottom,
        "scroll re-clamped: {}",
        state.scroll()
    );
    let max = (state.layout().total_height() - state.viewport_height()).max(0.0);
    assert!(state.scroll() <= max);
    assert!(state.viewport().top <= max);
}

#[test]
fn set_metrics_keeps_the_selection() {
    let mut state = state("alpha beta gamma delta");
    state.set_selection(Selection::new(Caret::before(3), Caret::before(20)));
    state.set_metrics(MockMetrics::proportional().with_line_height(24.0));
    assert_eq!(state.selection().range(), 3..20);
    assert_eq!(state.caret().offset, 20);
    assert_valid(&state);
}

#[test]
fn set_metrics_rewraps_with_new_advances() {
    // 12 px per 'm' in the proportional flavour vs 8 monospace: the same text
    // needs more lines at the same width.
    let text = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm";
    let mut state = state_with(text, 80.0, 400.0);
    let mono_lines = state.layout().line_count();
    state.set_metrics(MockMetrics::proportional());
    let proportional_lines = state.layout().line_count();
    assert!(
        proportional_lines > mono_lines,
        "wider advances wrap more: {mono_lines} -> {proportional_lines}"
    );
    assert_eq!(state.text(), text);
    assert_layout_is_fresh_with_metrics(&state);
}

#[test]
fn set_metrics_on_an_empty_document_still_repaints() {
    let mut state = state("");
    let outcome = state.set_metrics(MockMetrics::monospace().with_line_height(50.0));
    assert!(outcome.layout_rebuilt && outcome.needs_repaint());
    assert_eq!(state.metrics().line_height(), 50.0);
    assert_valid(&state);
}

#[test]
fn composition_paint_moves_with_the_metrics() {
    let mut state = state_with("mm hello", 400.0, 120.0);
    state.set_caret(Caret::before(3));
    state.set_composition(Some(kern_view::Composition {
        range: 3..3,
        text: "x".to_string(),
    }));
    // "mm " is 3 monospace chars: 24 px.
    assert_eq!(state.composition_paint().unwrap().x, 24.0);
    state.set_metrics(MockMetrics::proportional());
    // "mm " is 12 + 12 + 4 px.
    assert_eq!(state.composition_paint().unwrap().x, 28.0);
}

#[test]
fn composition_at_a_soft_wrap_boundary_paints_on_the_next_line() {
    let text = "aaaaaaaaaa bbbbbbbbbb";
    let mut state = state_with(text, 80.0, 200.0);
    let boundary = state.layout().line(0).unwrap().source.end;
    assert_eq!(boundary, 11, "the first line wraps after the space");
    state.set_composition(Some(kern_view::Composition {
        range: boundary..boundary,
        text: "x".to_string(),
    }));
    let paint = state.composition_paint().unwrap();
    assert_eq!(
        paint.line, 1,
        "the overlay sits where the committed text starts"
    );
    assert_eq!(paint.x, 0.0, "x is clamped into the owning line");
}

#[test]
fn composition_width_measures_tabs_from_the_anchor_pen() {
    let mut state = state_with("a\tb", 400.0, 100.0);
    state.set_caret(Caret::before(1)); // x = 8
    state.set_composition(Some(kern_view::Composition {
        range: 1..1,
        text: "\tx".to_string(),
    }));
    let paint = state.composition_paint().unwrap();
    assert_eq!(paint.x, 8.0);
    // The tab advances from pen 8 to stop 32 (24 px), then 'x' 8 px.
    assert_eq!(paint.width, 32.0);
}

#[test]
fn composition_paint_names_the_caret_line_not_a_y_lookup() {
    // Zero-height lines are skipped by y lookups: the paint line must still be
    // the line owning the anchor.
    let mut state = state_with("one\ntwo\nthree", 400.0, 100.0);
    state.set_metrics(MockMetrics::monospace().with_line_height(0.0));
    state.set_caret(Caret::before(5));
    state.set_composition(Some(kern_view::Composition {
        range: 5..5,
        text: "x".to_string(),
    }));
    assert_eq!(state.composition_paint().unwrap().line, 1);
}

#[test]
fn set_metrics_never_moves_the_selection_silently() {
    // A stored selection end can be a non-fixed point of normalization at
    // hidden runs (set_selection applies one pass); a metrics change must
    // either leave it alone or report the move.
    let text = "[ref]: /url\n- item \n**strong** word \n- item \n- item \n\n";
    let mut state = state_with(text, 64.0, 200.0);
    state.set_selection(Selection::new(Caret::after(0), Caret::after(39)));
    let anchor_before = state.selection().anchor;
    let head_before = state.selection().head;
    let document = state.text();
    let display = state.layout().display();

    let outcome = state.set_metrics(MockMetrics::proportional());
    let anchor_after = state.selection().anchor;
    assert_eq!(state.text(), document, "metrics never edit the document");
    assert_eq!(
        state.layout().display(),
        display,
        "display map is unchanged"
    );
    assert_eq!(state.selection().head, head_before, "the caret is kept");
    assert!(
        anchor_after == anchor_before || outcome.selection_changed,
        "the anchor moved from {anchor_before:?} to {anchor_after:?} without a flag"
    );
    // The reviewed case does move it: prove the test is not vacuous and that
    // the result is a fixed point (a second metrics change cannot move it).
    assert_ne!(
        anchor_after, anchor_before,
        "the reviewed hidden-run selection is re-normalized"
    );
    assert!(outcome.selection_changed);
    state.set_metrics(MockMetrics::proportional().with_line_height(21.0));
    assert_eq!(
        state.selection().anchor,
        anchor_after,
        "normalization settled on a fixed point"
    );
}
