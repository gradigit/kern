//! Readable-width insets in the editor view: the centered column, recentering
//! on width changes, caret preservation, empty-document composition, hit
//! testing inside and outside the column, selection geometry and seeded
//! randomized invariants.

mod common;

use common::{generate_markdown, state_with};
use kern_core::rng::SplitMix64;
use kern_layout::{centered_inset, content_width};
use kern_view::{
    Affinity, Caret, Command, Composition, EditorState, MockMetrics, Motion, Point, Selection,
};

/// The readable width the tests use; the default width is 40 px.
const READABLE: f32 = 200.0;

/// A state with a readable column set.
fn column_state(text: &str, width: f32, readable: Option<f32>) -> EditorState<MockMetrics> {
    let mut state = state_with(text, width, 200.0);
    state.set_readable_width(readable);
    state
}

#[test]
fn readable_width_centers_the_column() {
    let state = column_state("abcdefghij\nklmnopqrst", 400.0, Some(READABLE));
    assert_eq!(state.readable_width(), Some(READABLE));
    assert_eq!(state.inset(), 100.0);
    let layout = state.layout();
    assert_eq!(layout.inset(), 100.0);
    assert_eq!(layout.content_width(), 200.0);
    for line in layout.lines() {
        assert_eq!(line.x, 100.0);
    }
    // A 10-char line is 80 px, well inside the column: it is not wrapped.
    assert_eq!(layout.line_count(), 2);
}

#[test]
fn a_column_wider_than_the_window_has_no_margin() {
    let state = column_state("abcdefghij", 100.0, Some(READABLE));
    assert_eq!(state.inset(), 0.0);
    for line in state.layout().lines() {
        assert_eq!(line.x, 0.0);
    }
    // Exactly the window width: still no margin.
    let state = column_state("abcdefghij", READABLE, Some(READABLE));
    assert_eq!(state.inset(), 0.0);
}

#[test]
fn a_width_change_recenters_the_column() {
    let mut state = column_state("abcdefghij", 400.0, Some(READABLE));
    assert_eq!(state.inset(), 100.0);
    state.set_width(600.0);
    assert_eq!(state.inset(), 200.0);
    for line in state.layout().lines() {
        assert_eq!(line.x, 200.0);
    }
    state.set_width(100.0);
    assert_eq!(state.inset(), 0.0);
    state.set_width(400.0);
    assert_eq!(state.inset(), 100.0);
}

#[test]
fn clearing_the_readable_width_returns_to_full_width() {
    let mut state = column_state("abcdefghij", 400.0, Some(READABLE));
    assert_eq!(state.inset(), 100.0);
    state.set_readable_width(None);
    assert_eq!(state.readable_width(), None);
    assert_eq!(state.inset(), 0.0);
    for line in state.layout().lines() {
        assert_eq!(line.x, 0.0);
    }
}

#[test]
fn readable_width_sanitizes_non_finite_values() {
    // Config normalization drops these too: only a finite positive length is
    // a column.
    for readable in [Some(f32::NAN), Some(f32::INFINITY), Some(-5.0), Some(0.0)] {
        let state = column_state("abc", 400.0, readable);
        assert_eq!(state.readable_width(), None, "{readable:?}");
        assert_eq!(state.inset(), 0.0, "{readable:?}");
    }
}

#[test]
fn a_readable_width_change_preserves_the_caret() {
    let mut state = column_state("alpha beta gamma delta epsilon", 400.0, None);
    state.set_caret(Caret::before(10));
    let caret = state.caret();
    let selection = state.selection();
    let outcome = state.apply(Command::SetReadableWidth(Some(READABLE)));
    assert!(outcome.needs_repaint(), "the layout changed");
    assert_eq!(state.caret(), caret);
    assert_eq!(state.selection(), selection);
    assert_eq!(state.inset(), 100.0);
    // And clearing it preserves the caret too.
    state.apply(Command::SetReadableWidth(None));
    assert_eq!(state.caret(), caret);
    assert_eq!(state.inset(), 0.0);
}

#[test]
fn an_inset_change_rebases_the_desired_column() {
    // F-TR-001 / F-AR-001: `desired_x` is an absolute client column captured
    // on the first vertical motion. When the column moves, it must be
    // dropped - otherwise the next Down resolves that absolute x in the new
    // column (local 56 -> 80 here).
    let mut state = state_with("abcdefghij\nabcdefghij\nabcdefghij", 400.0, 300.0);
    state.set_readable_width(Some(200.0)); // inset 100
    state.set_caret(Caret::before(7));
    state.apply(Command::Move(Motion::Down));
    let local = |state: &EditorState<MockMetrics>| {
        state.caret_rect().expect("the caret paints").x - state.inset()
    };
    let before = local(&state);
    assert_eq!(before, 56.0);
    state.set_readable_width(Some(400.0)); // inset 0, same caret offset
    assert_eq!(state.inset(), 0.0);
    assert_eq!(state.desired_x(), None, "the absolute column is dropped");
    assert_eq!(local(&state), before, "the caret itself did not move");
    state.apply(Command::Move(Motion::Down));
    assert_eq!(local(&state), before, "the next Down keeps the text column");
}

#[test]
fn hit_testing_accounts_for_the_inset() {
    let state = column_state(
        "abcdefghij\nklmnop\n\n> quoted words here\n",
        400.0,
        Some(READABLE),
    );
    let layout = state.layout();
    for line in layout.lines() {
        let y = line.y + line.height / 2.0;
        let left = layout
            .offset_at_point_with(Point::new(line.x - 500.0, y), Affinity::Before)
            .unwrap();
        assert_eq!(
            left, line.source.start,
            "left margin clamps to the line start"
        );
        let right = layout
            .offset_at_point_with(Point::new(line.x + line.width + 500.0, y), Affinity::Before)
            .unwrap();
        assert_eq!(
            right, line.content_source.end,
            "right margin clamps to the line end"
        );
    }
}

#[test]
fn caret_round_trip_inside_the_column() {
    for document in [
        "plain text with spaces",
        "*em* **strong** `code` ![alt](i.png)\n",
        "> quote line one\n> quote line two\n",
        "é中🙂 mixed 🙂 text",
        "a\r\nb\r\nc",
    ] {
        for width in [200.0, 400.0, 1000.0] {
            for readable in [Some(40.0), Some(97.5), Some(READABLE)] {
                let state = column_state(document, width, readable);
                let layout = state.layout();
                let inset = state.inset();
                for line_index in 0..layout.line_count() {
                    let line = layout.line(line_index).unwrap();
                    for display in 0..=(line.display.end - line.display.start) {
                        let display = line.display.start + display;
                        let source = layout
                            .block_display_map(line.block)
                            .unwrap()
                            .display_to_source_with(display, Affinity::Before);
                        let Some(rect) = layout.caret_rect_with(source, Affinity::Before) else {
                            continue;
                        };
                        assert!(rect.x >= inset, "{document:?}@{width}: {rect:?}");
                        let back = layout
                            .offset_at_point_with(rect.caret_point(), Affinity::Before)
                            .unwrap();
                        if back != source {
                            let from = layout.display_at_source(source).unwrap();
                            let to = layout.display_at_source(back).unwrap();
                            // Same display position (hidden runs) or the
                            // same painted geometry (a break end) only.
                            assert!(
                                from == to || layout.caret_rect(source) == layout.caret_rect(back),
                                "{document:?}@{width} readable {readable:?}: {source} -> {back}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn selection_geometry_is_line_relative_inside_the_column() {
    let mut state = column_state("alpha beta gamma delta epsilon zeta", 400.0, Some(READABLE));
    state.set_selection(Selection::new(Caret::before(3), Caret::before(20)));
    let viewport = state.viewport();
    let spans = state.selection_lines(viewport.lines.clone());
    assert!(!spans.is_empty());
    for span in &spans {
        let line = state.layout().line(span.line).unwrap();
        assert_eq!(line.x, 100.0);
        assert!(span.x >= 0.0, "line-relative: {span:?}");
        assert!(
            span.x + span.width <= line.width.max(0.0) + f32::EPSILON,
            "inside the line: {span:?} vs {line:?}"
        );
    }
}

#[test]
fn empty_document_composition_uses_the_inset() {
    let mut state = column_state("", 400.0, Some(READABLE));
    assert_eq!(state.inset(), 100.0);
    state.set_composition(Some(Composition {
        range: 0..0,
        text: "ab".to_string(),
    }));
    let piece = state.composition_paint().expect("a composition piece");
    assert_eq!(piece.line, 0);
    assert_eq!(piece.x, 100.0);
    assert!(piece.width > 0.0);
}

#[test]
fn seeded_randomized_readable_widths() {
    let widths = [0.0f32, 1.0, 40.0, 97.5, 400.0, 1000.0];
    let readables = [
        None,
        Some(0.0f32),
        Some(6.0),
        Some(40.0),
        Some(200.0),
        Some(1000.0),
        Some(f32::NAN),
        Some(-5.0),
    ];
    let mut rng = SplitMix64::new(0x1D5E_7000_0031);
    for seed in 0..10u64 {
        let document = generate_markdown(&mut rng);
        let width = widths[rng.below(widths.len())];
        let readable = readables[rng.below(readables.len())];
        let mut state = state_with(&document, width, 300.0);
        state.set_readable_width(readable);
        let expected_readable = readable.filter(|value| value.is_finite() && *value > 0.0);
        let expected_inset = centered_inset(width, expected_readable);
        let context = format!("seed {seed} width {width} readable {readable:?}");
        assert_eq!(state.readable_width(), expected_readable, "{context}");
        assert_eq!(state.inset(), expected_inset, "{context}");
        {
            let layout = state.layout();
            assert_eq!(
                layout.content_width(),
                content_width(width, expected_inset),
                "{context}"
            );
            for line in layout.lines() {
                assert_eq!(line.x, expected_inset, "{context}");
            }
        }
        // The inset state is consistent (the checker now covers it).
        state.assert_invariants();
        // A resize re-derives the column.
        let new_width = widths[rng.below(widths.len())];
        state.set_width(new_width);
        assert_eq!(
            state.inset(),
            centered_inset(new_width, expected_readable),
            "{context} after resize"
        );
        state.assert_invariants();
        // Random points hit test to a legal caret inside the document.
        let end = state.byte_len();
        for _ in 0..20 {
            let point = Point::new(
                rng.below(1200) as f32 - 300.0,
                rng.below(4000) as f32 - 1000.0,
            );
            let offset = state
                .layout()
                .offset_at_point_with(point, Affinity::Before)
                .unwrap();
            assert!(offset <= end, "{context}: {offset} > {end}");
        }
        // A random edit keeps the column and re-lays out.
        let at = if end == 0 { 0 } else { rng.below(end) };
        state.apply(Command::Insert("zz".to_string()));
        state.set_caret(Caret::before(at.min(state.byte_len())));
        state.apply(Command::SetWidth(new_width));
        for line in state.layout().lines() {
            assert_eq!(line.x, state.inset(), "{context}");
        }
    }
}
