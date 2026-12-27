//! Motion matrix: every motion from every caret position of generated
//! documents stays legal, monotone and on the same visual position when it
//! should.

mod common;

use common::{
    assert_caret_legal, assert_valid, char_boundaries, generate_markdown, random_affinity, state,
    state_with, MOTIONS,
};
use kern_core::rng::SplitMix64;
use kern_view::{Affinity, Caret, Command, EditorState, Motion};

#[test]
fn every_motion_from_every_caret_stays_legal() {
    let mut rng = SplitMix64::new(0x5EED_0014);
    let widths = [13.5f32, 40.0, 97.0, 400.0];
    for seed in 0..4u64 {
        let mut document_rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(5));
        let document = generate_markdown(&mut document_rng);
        for &width in &widths {
            let mut state = state_with(&document, width, 120.0);
            let doc_end = state.byte_len();
            for offset in char_boundaries(&state) {
                let affinity = random_affinity(&mut rng);
                for &motion in MOTIONS {
                    // Independent: every motion starts from the intended caret,
                    // never from the previous motion's result.
                    state.set_caret(Caret::new(offset, affinity));
                    let before = state.caret();
                    state.apply(Command::Move(motion));
                    assert_valid(&state);
                    assert_caret_legal(&state, state.caret());
                    let after = state.caret();
                    let before_y = state.caret_rect().map(|rect| rect.y);
                    let backwards = matches!(
                        motion,
                        Motion::Left
                            | Motion::WordLeft
                            | Motion::LineStart
                            | Motion::HardLineStart
                            | Motion::DocumentStart
                            | Motion::Up
                    );
                    // Line and page motions are neutral in source: page moves
                    // keep the column and clamp, line ends come back from the
                    // break.
                    let neutral = matches!(
                        motion,
                        Motion::LineEnd | Motion::HardLineEnd | Motion::PageUp | Motion::PageDown
                    );
                    if backwards {
                        assert!(
                            after.offset <= before.offset,
                            "seed {seed} width {width}: {motion:?} moved {before:?} -> {after:?}"
                        );
                    } else if !neutral {
                        assert!(
                            after.offset >= before.offset,
                            "seed {seed} width {width}: {motion:?} moved {before:?} -> {after:?}"
                        );
                    }
                    // Vertical motions never move the painted caret against
                    // their direction.
                    let after_y = state.caret_rect().map(|rect| rect.y);
                    if let (Some(before_y), Some(after_y)) = (before_y, after_y) {
                        match motion {
                            Motion::Up | Motion::PageUp => assert!(
                                after_y <= before_y,
                                "seed {seed} width {width}: {motion:?} moved down {before_y} -> {after_y}"
                            ),
                            Motion::Down | Motion::PageDown => assert!(
                                after_y >= before_y,
                                "seed {seed} width {width}: {motion:?} moved up {before_y} -> {after_y}"
                            ),
                            _ => {}
                        }
                    }
                    // Stuck detection: a motion that changes nothing is only
                    // acceptable at the end it moves towards.
                    let stuck = after == before;
                    let at_extreme = if backwards {
                        before.offset == 0
                    } else {
                        before.offset == doc_end
                    };
                    let strict = matches!(
                        motion,
                        Motion::Left
                            | Motion::Right
                            | Motion::Up
                            | Motion::Down
                            | Motion::WordLeft
                            | Motion::WordRight
                            | Motion::DocumentStart
                            | Motion::DocumentEnd
                    );
                    if strict && stuck && !at_extreme {
                        panic!(
                            "seed {seed} width {width}: {motion:?} is stuck at {before:?} \
                             (document end {doc_end})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn every_select_motion_keeps_the_selection_legal() {
    let mut rng = SplitMix64::new(0x5E1EC7);
    let mut document_rng = SplitMix64::new(0x0D0C);
    let document = generate_markdown(&mut document_rng);
    let mut state = state_with(&document, 40.0, 120.0);
    for offset in char_boundaries(&state) {
        let affinity = random_affinity(&mut rng);
        for &motion in MOTIONS {
            state.set_caret(Caret::new(offset, affinity));
            state.apply(Command::Select(motion));
            assert_valid(&state);
            assert_caret_legal(&state, state.caret());
            assert_caret_legal(&state, state.selection().anchor);
            let range = state.selection().range();
            assert!(range.start <= range.end);
            assert_eq!(state.caret(), state.selection().head);
        }
    }
}

#[test]
fn left_and_right_are_monotone_on_markdown() {
    let mut rng = SplitMix64::new(0x1EF7);
    for seed in 0..8u64 {
        let mut document_rng = SplitMix64::new(seed.wrapping_mul(104_729).wrapping_add(1));
        let document = generate_markdown(&mut document_rng);
        let mut state = state(&document);
        for offset in char_boundaries(&state) {
            state.set_caret(Caret::new(offset, random_affinity(&mut rng)));
            let start = state.caret();
            state.apply(Command::Move(Motion::Right));
            let right = state.caret();
            assert_caret_legal(&state, right);
            assert!(
                right.offset >= start.offset,
                "seed {seed}: right moved source backwards {start:?} -> {right:?}"
            );
            state.apply(Command::Move(Motion::Left));
            let back = state.caret();
            assert_caret_legal(&state, back);
            assert!(
                back.offset <= right.offset,
                "seed {seed}: left({right:?}) = {back:?} moved source forwards"
            );
        }
    }
}

#[test]
fn left_and_right_round_trip_on_plain_text() {
    // Without markers or widgets a round trip is exact, except at block
    // boundaries where a shared source offset belongs to two lines.
    let mut rng = SplitMix64::new(0x9A11);
    for seed in 0..8u64 {
        let document = common::generate_plain_text(&mut rng);
        let mut state = state(&document);
        for offset in char_boundaries(&state) {
            let in_block = state
                .layout()
                .blocks()
                .any(|block| block.source.start < offset && offset < block.source.end);
            if !in_block {
                continue;
            }
            for affinity in [Affinity::Before, Affinity::After] {
                state.set_caret(Caret::new(offset, affinity));
                let start = state.caret();
                state.apply(Command::Move(Motion::Right));
                state.apply(Command::Move(Motion::Left));
                assert_eq!(
                    state.caret().offset,
                    start.offset,
                    "seed {seed}: left(right({start:?})) at {:?}",
                    &document[..]
                );
                state.apply(Command::Move(Motion::Left));
                state.apply(Command::Move(Motion::Right));
                assert_eq!(
                    state.caret().offset,
                    start.offset,
                    "seed {seed}: right(left({start:?}))"
                );
            }
        }
    }
}

#[test]
fn one_press_crosses_a_hidden_marker_run() {
    // `[x](destination)` hides the brackets and the destination; a right press
    // never stops strictly inside a hidden run of the current layout (the run
    // is crossed atomically, and a reveal can turn it into text).
    let text = "a [x](destination) b\n";
    let mut state = state(text);
    state.set_caret(Caret::before(0));
    for _ in 0..text.len() + 2 {
        state.apply(Command::Move(Motion::Right));
        let caret = state.caret();
        assert_caret_legal(&state, caret);
        let Some(block) = state.block_at_source(caret.offset) else {
            continue;
        };
        let layout = state.layout();
        let map = layout.block_display_map(block).unwrap();
        let base = map.block().start;
        if caret.offset < map.block().start || caret.offset > map.block().end {
            continue;
        }
        for entry in map.entries() {
            if matches!(entry.kind, kern_core::DisplayKind::Hidden(_)) {
                assert!(
                    !(base + entry.source.start < caret.offset
                        && caret.offset < base + entry.source.end),
                    "right stopped inside hidden run {:?} at {caret:?}",
                    entry.source
                );
            }
        }
    }
    assert_eq!(state.caret().offset, text.len(), "the walk reached the end");
}

#[test]
fn widgets_are_atomic() {
    let text = "x ![alt](pic.png) y\n";
    let mut state = state(text);

    // Walking right from the start: the caret is never strictly inside a
    // widget of the current layout (a widget near the caret is revealed as
    // text, so the check is against the layout as it is, not a saved range).
    state.set_caret(Caret::before(0));
    let mut saw_widget = false;
    for _ in 0..text.len() + 2 {
        state.apply(Command::Move(Motion::Right));
        let caret = state.caret();
        assert_caret_legal(&state, caret);
        let Some(block) = state.block_at_source(caret.offset) else {
            continue;
        };
        let layout = state.layout();
        let map = layout.block_display_map(block).unwrap();
        let base = map.block().start;
        for entry in map.entries() {
            if matches!(entry.kind, kern_core::DisplayKind::Widget { .. }) {
                saw_widget = true;
                assert_eq!(
                    entry.display.end - entry.display.start,
                    1,
                    "a widget is one display unit"
                );
                assert!(
                    !(base + entry.source.start < caret.offset
                        && caret.offset < base + entry.source.end),
                    "caret {caret:?} is inside widget {:?}",
                    entry.source
                );
            }
        }
    }
    assert!(saw_widget, "the walk never saw a widget");
    assert_eq!(state.caret().offset, text.len(), "the walk reached the end");
}

#[test]
fn up_and_down_preserve_the_column() {
    // Three lines of identical width: a column in the middle round-trips.
    let text = "abcdefghij\nabcdefghij\nabcdefghij\n";
    let mut state = state_with(text, 400.0, 100.0);
    let column = 5;
    state.set_caret(Caret::before(column));
    let start = state.caret();
    assert_eq!(start.offset, column);
    state.apply(Command::Move(Motion::Down));
    assert_eq!(state.caret().offset, 11 + column, "one visual line down");
    state.apply(Command::Move(Motion::Down));
    assert_eq!(state.caret().offset, 22 + column);
    state.apply(Command::Move(Motion::Up));
    state.apply(Command::Move(Motion::Up));
    assert_eq!(state.caret().offset, column, "the column was preserved");
}

#[test]
fn vertical_motion_keeps_the_column_across_short_lines() {
    // Line 1 is shorter than the desired column: the caret clamps to its end,
    // and coming back restores the desired column.
    let text = "abcdefghij\nabc\nabcdefghij\n";
    let mut state = state_with(text, 400.0, 100.0);
    state.set_caret(Caret::before(8));
    state.apply(Command::Move(Motion::Down));
    assert_eq!(state.caret().offset, 14, "clamped to the short line's end");
    state.apply(Command::Move(Motion::Down));
    assert_eq!(state.caret().offset, 15 + 8, "the desired column came back");
}

#[test]
fn home_and_end_soft_versus_hard() {
    // One long source line wrapped at a narrow width: soft Home/End stop at the
    // visual line, hard ones at the source line.
    let text = "aaa bbb ccc ddd eee fff\nsecond\n";
    let mut state = state_with(text, 40.0, 100.0);
    let first_block_lines = state.layout().block(0).unwrap().lines;
    assert!(
        first_block_lines.end - first_block_lines.start > 1,
        "the first block wraps"
    );
    // Caret in the middle of the first visual line.
    state.set_caret(Caret::before(2));
    state.apply(Command::Move(Motion::LineStart));
    assert_eq!(
        state.caret().offset,
        0,
        "soft home is the visual line start"
    );
    state.apply(Command::Move(Motion::LineEnd));
    let soft_end = state.caret().offset;
    assert!(soft_end < 23, "soft end stays on the wrapped line");
    state.apply(Command::Move(Motion::HardLineEnd));
    assert_eq!(state.caret().offset, 23, "hard end is the source line end");
    state.apply(Command::Move(Motion::HardLineStart));
    assert_eq!(state.caret().offset, 0);
}

#[test]
fn document_start_and_end() {
    let text = "first\n\nsecond\n";
    let mut state = state(text);
    state.apply(Command::Move(Motion::DocumentEnd));
    assert_eq!(state.caret().offset, text.len());
    state.apply(Command::Move(Motion::DocumentStart));
    assert_eq!(state.caret().offset, 0);
    // Down at the last line goes to the document end; up at the first to the
    // start.
    state.apply(Command::Move(Motion::DocumentEnd));
    state.apply(Command::Move(Motion::Down));
    assert_eq!(state.caret().offset, text.len());
    state.apply(Command::Move(Motion::DocumentStart));
    state.apply(Command::Move(Motion::Up));
    assert_eq!(state.caret().offset, 0);
}

#[test]
fn page_motion_uses_the_viewport() {
    let mut text = String::new();
    for line in 0..60 {
        text.push_str(&format!("line {line}\n"));
    }
    let mut state = state_with(&text, 400.0, 100.0); // 5 lines of 20 px
    state.set_caret(Caret::before(0));
    let down = {
        state.apply(Command::Move(Motion::PageDown));
        state.caret().offset
    };
    assert!(down > 0);
    state.apply(Command::Move(Motion::PageUp));
    assert_eq!(state.caret().offset, 0, "page up returns to the top");
    // A page moves several lines but stays inside the document.
    state.apply(Command::Move(Motion::PageDown));
    let once = state.caret().offset;
    state.apply(Command::Move(Motion::PageDown));
    let twice = state.caret().offset;
    assert!(twice > once);
    assert!(twice <= text.len());
}

#[test]
fn selection_extends_orders_and_collapses() {
    let text = "hello world\nsecond line\n";
    let mut state = state(text);
    state.set_caret(Caret::before(0));
    state.apply(Command::Select(Motion::WordRight));
    assert_eq!(state.selection().range(), 0..6, "selects the first word");
    assert!(!state.selection().is_collapsed());
    state.apply(Command::Select(Motion::Right));
    assert_eq!(state.selection().range(), 0..7);
    // Extending backwards keeps the anchor and orders the range.
    state.apply(Command::Select(Motion::Left));
    state.apply(Command::Select(Motion::Left));
    assert_eq!(state.selection().range(), 0..5);
    assert_eq!(state.selection().anchor.offset, 0);
    assert_eq!(state.selection().head.offset, 5);
    // A plain move collapses the selection without moving further.
    state.apply(Command::Move(Motion::Left));
    assert!(state.selection().is_collapsed());
    assert_eq!(state.caret().offset, 0, "left from head 5 collapses to 0");
    // Extending past the anchor and back collapses the selection.
    state.apply(Command::Select(Motion::Right));
    state.apply(Command::Select(Motion::Left));
    assert!(state.selection().is_collapsed());
}

#[test]
fn affinity_round_trips_through_hidden_runs() {
    // "*em*" hides both markers when the caret is away; the display run at 0
    // has preimages 0 and 1.
    let text = "*em*\n";
    let mut state = state(text);
    state.set_caret(Caret::before(text.len())); // away from the emphasis
    let layout = state.layout();
    let map = layout.block_display_map(0).unwrap();
    let display = map.source_to_display(0, Affinity::Before);
    let before = map.display_to_source_with(display, Affinity::Before);
    let after = map.display_to_source_with(display, Affinity::After);
    assert!(before < after, "the hidden run has two preimages");
    state.set_caret(Caret::after(after));
    assert_eq!(state.caret().offset, after, "After survives normalization");
    state.set_caret(Caret::before(before));
    assert_eq!(
        state.caret().offset,
        before,
        "Before survives normalization"
    );
}

#[test]
fn affinity_splits_a_soft_wrap() {
    // A long line wraps at width 40 (5 monospace chars per visual line).
    let text = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n";
    let state = state_with(text, 40.0, 100.0);
    let line = state.layout().line(0).unwrap();
    assert_eq!(line.block, 0);
    let boundary = line.source.end;
    assert!(boundary < text.len(), "the first visual line wraps");
    let before = state
        .layout()
        .caret_rect_with(boundary, Affinity::Before)
        .expect("a caret");
    let after = state
        .layout()
        .caret_rect_with(boundary, Affinity::After)
        .expect("a caret");
    assert_eq!(
        before.y, line.y,
        "Before stays at the end of the first line"
    );
    assert_eq!(
        after.y,
        line.y + line.height,
        "After takes the start of the next line"
    );
}

/// A 32-char line at width 40 wraps into 5-char visual lines.
fn wrapped_line() -> EditorState {
    state_with("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n", 40.0, 200.0)
}

#[test]
fn vertical_motion_respects_the_painted_line() {
    // F-AR-001: Up from a soft boundary must move one painted line up, Down
    // must not skip a line, and Down from column 0 must stay at column 0.
    let mut state = wrapped_line();
    state.set_caret(Caret::before(15));
    assert_eq!(state.caret_rect().unwrap().y, 40.0, "painted on line 2");
    state.apply(Command::Move(Motion::Up));
    assert_eq!(state.caret().offset, 10, "one painted line up");
    assert_eq!(state.caret_rect().unwrap().y, 20.0);

    state.set_caret(Caret::before(10));
    assert_eq!(state.caret_rect().unwrap().y, 20.0, "painted on line 1");
    state.apply(Command::Move(Motion::Down));
    assert_eq!(
        state.caret_rect().unwrap().y,
        40.0,
        "Down moves exactly one painted line"
    );

    state.set_caret(Caret::before(0));
    state.apply(Command::Move(Motion::Down));
    let rect = state.caret_rect().unwrap();
    assert_eq!((rect.x, rect.y), (0.0, 20.0), "column 0 stays column 0");
}

#[test]
fn down_then_up_round_trips_after_set_caret() {
    let mut state = wrapped_line();
    for offset in [0usize, 3, 7, 12, 18, 25, 30] {
        state.set_caret(Caret::before(offset));
        let start = state.caret();
        let start_rect = state.caret_rect().unwrap();
        state.apply(Command::Move(Motion::Down));
        state.apply(Command::Move(Motion::Up));
        assert_eq!(state.caret(), start, "Down then Up from {start:?}");
        assert_eq!(state.caret_rect().unwrap(), start_rect);
    }
}

#[test]
fn repeated_down_visits_distinct_lines() {
    let mut state = wrapped_line();
    state.set_caret(Caret::before(0));
    let mut previous_y = state.caret_rect().unwrap().y;
    let mut visited = 1;
    for _ in 0..6 {
        state.apply(Command::Move(Motion::Down));
        let y = state.caret_rect().unwrap().y;
        if y > previous_y {
            visited += 1;
            assert!(
                y - previous_y <= state.layout().line(0).unwrap().height + 0.01,
                "Down skipped a line: {previous_y} -> {y}"
            );
        }
        previous_y = y;
    }
    assert!(visited >= 6, "Down visited only {visited} lines");
}

#[test]
fn home_and_end_paint_on_their_own_line() {
    // F-AR-002, the four measured cases. Line 0 is 0..5, line 1 5..10,
    // line 2 10..15, line 3 15..20 on a 32-char wrapped line.
    let mut state = wrapped_line();
    let line_y = |state: &EditorState, line: usize| state.layout().line(line).unwrap().y;

    // Home@line1
    state.set_caret(Caret::before(7));
    state.apply(Command::Move(Motion::LineStart));
    assert_eq!(state.caret().offset, 5);
    assert_eq!(state.caret_rect().unwrap().y, line_y(&state, 1));

    // End@line0
    state.set_caret(Caret::before(2));
    state.apply(Command::Move(Motion::LineEnd));
    assert_eq!(state.caret().offset, 5);
    assert_eq!(state.caret_rect().unwrap().y, line_y(&state, 0));

    // Home@line3
    state.set_caret(Caret::before(17));
    state.apply(Command::Move(Motion::LineStart));
    assert_eq!(state.caret().offset, 15);
    assert_eq!(state.caret_rect().unwrap().y, line_y(&state, 3));

    // End@line3
    state.set_caret(Caret::before(17));
    state.apply(Command::Move(Motion::LineEnd));
    assert_eq!(state.caret().offset, 20);
    assert_eq!(state.caret_rect().unwrap().y, line_y(&state, 3));
}

#[test]
fn motions_hold_with_proportional_metrics() {
    // The generic metrics path: fractional advances and non-monospace widths.
    use kern_view::{BlockIndex, MockMetrics};
    let mut rng = SplitMix64::new(0xA11);
    let mut document_rng = SplitMix64::new(0x2B);
    let document = generate_markdown(&mut document_rng);
    let mut state = kern_view::EditorState::new(
        BlockIndex::new(&document),
        57.0,
        150.0,
        MockMetrics::proportional(),
    );
    for offset in char_boundaries(&state) {
        for &motion in MOTIONS {
            state.set_caret(Caret::new(offset, random_affinity(&mut rng)));
            state.apply(Command::Move(motion));
            assert_valid(&state);
            assert_caret_legal(&state, state.caret());
        }
    }
}
