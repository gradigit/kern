//! Caret geometry and point hit testing.

mod common;

use common::{block_char_boundaries, index, is_break_end, is_caret_position, mono};
use kern_core::Affinity;
use kern_layout::Point;

#[test]
fn caret_rect_walks_x_with_the_line() {
    let layout = mono("abc\ndef", 1000.0);
    // Line 0: "abc\n" at y 0, line 1: "def" at y 20.
    for (source, expected) in [
        (0, (0.0, 0.0)),
        (1, (8.0, 0.0)),
        (2, (16.0, 0.0)),
        (3, (24.0, 0.0)),
    ] {
        let rect = layout.caret_rect(source).unwrap();
        assert_eq!((rect.x, rect.y), expected, "source {source}");
        assert_eq!(rect.height, 20.0);
    }
    // The line start after the break belongs to the second line.
    for (source, expected) in [(4, (0.0, 20.0)), (5, (8.0, 20.0)), (7, (24.0, 20.0))] {
        let rect = layout.caret_rect(source).unwrap();
        assert_eq!((rect.x, rect.y), expected, "source {source}");
    }
}

#[test]
fn caret_rect_clamps_out_of_range_offsets() {
    let layout = mono("abc", 1000.0);
    assert_eq!(layout.caret_rect(0).unwrap().x, 0.0);
    let end = layout.caret_rect(usize::MAX).unwrap();
    assert_eq!(end.x, 24.0);
    assert_eq!(end.y, 0.0);
    // An offset in a gap between blocks clamps to the previous block's end
    // (the blank line has no line box of its own), so it paints at the end of
    // that block's last line; the next block starts on its own line.
    let layout = mono("abc\n\ndef", 1000.0);
    let gap = layout.caret_rect(4).unwrap();
    assert_eq!(gap.x, 24.0);
    assert_eq!(gap.y, 0.0);
    let next = layout.caret_rect(5).unwrap();
    assert_eq!(next.x, 0.0);
    assert_eq!(next.y, 20.0);
}

#[test]
fn offset_at_point_clamps_far_points() {
    let layout = mono("abc\ndef", 1000.0);
    assert_eq!(
        layout.offset_at_point(Point::new(-1000.0, -1000.0)),
        Some(0)
    );
    let last = layout.offset_at_point(Point::new(1000.0, 1000.0)).unwrap();
    assert_eq!(last, 7, "clamped to the document end");
}

#[test]
fn x_inside_a_line_maps_to_the_nearest_caret() {
    let layout = mono("abc", 1000.0);
    // Caret stops at x 0, 8, 16, 24.
    let source = |x: f32| layout.offset_at_point(Point::new(x, 0.0)).unwrap();
    assert_eq!(source(1.0), 0);
    assert_eq!(source(4.0), 0, "tie goes left for Before");
    assert_eq!(source(5.0), 1);
    assert_eq!(source(12.0), 1, "tie goes left");
    assert_eq!(source(13.0), 2);
    assert_eq!(source(100.0), 3);
    // After resolves ties to the right.
    let after = |x: f32| {
        layout
            .offset_at_point_with(Point::new(x, 0.0), Affinity::After)
            .unwrap()
    };
    assert_eq!(after(4.0), 1);
    assert_eq!(after(12.0), 2);
}

#[test]
fn hidden_runs_resolve_by_affinity() {
    // "*em*": hidden [0,1) at display 0, text "em", hidden [3,4) at display 2.
    let layout = mono("*em*", 1000.0);
    assert_eq!(layout.caret_rect(0).unwrap().x, 0.0);
    assert_eq!(layout.caret_rect(1).unwrap().x, 0.0);
    assert_eq!(layout.caret_rect(3).unwrap().x, 16.0);
    assert_eq!(layout.caret_rect(4).unwrap().x, 16.0);
    let point = Point::new(0.0, 5.0);
    assert_eq!(layout.offset_at_point(point), Some(0), "Before: smallest");
    assert_eq!(
        layout.offset_at_point_with(point, Affinity::After),
        Some(1),
        "After: largest"
    );
    let end = Point::new(16.0, 5.0);
    assert_eq!(layout.offset_at_point(end), Some(3));
    assert_eq!(layout.offset_at_point_with(end, Affinity::After), Some(4));
}

#[test]
fn widgets_hit_their_edges_not_their_interior() {
    let text = "x ![alt](i.png) y";
    let layout = mono(text, 1000.0);
    let map = layout.display_map(0).unwrap();
    let widget = map
        .entries()
        .iter()
        .find(|entry| matches!(entry.kind, kern_core::DisplayKind::Widget { .. }))
        .unwrap()
        .source
        .clone();
    // Widget occupies x 16..40.
    let inside = layout.offset_at_point(Point::new(32.0, 5.0)).unwrap();
    assert!(
        !(widget.start < inside && inside < widget.end),
        "inside widget"
    );
    assert_eq!(inside, widget.end, "right half resolves to the right edge");
    let left_half = layout.offset_at_point(Point::new(18.0, 5.0)).unwrap();
    assert_eq!(
        left_half, widget.start,
        "left half resolves to the left edge"
    );
    // Source offsets strictly inside the widget collapse to its start.
    let middle = widget.start + 1;
    assert_eq!(layout.caret_rect(middle).unwrap().x, 16.0);
    assert_eq!(
        layout.caret_rect_with(middle, Affinity::After).unwrap().x,
        40.0
    );
}

#[test]
fn astral_pairs_have_no_interior_caret() {
    let layout = mono("a🙂b", 1000.0);
    // Monospace: every char is 8 px, the pair is one atom of 2 display units.
    // Stops at x 0, 8, 16, 24.
    let source = |x: f32| layout.offset_at_point(Point::new(x, 0.0)).unwrap();
    assert_eq!(source(4.0), 0, "tie goes left");
    assert_eq!(source(12.0), 1, "tie between pair start and end goes left");
    assert_eq!(source(16.0), 5, "pair end is an exact stop");
    assert_eq!(source(20.0), 5, "tie goes left");
    // Caret at the pair start is x 8; at the pair end x 16.
    assert_eq!(layout.caret_rect(1).unwrap().x, 8.0);
    assert_eq!(layout.caret_rect(5).unwrap().x, 16.0);
}

#[test]
fn soft_wrap_boundary_resolves_by_affinity() {
    let layout = mono("abcdef", 20.0);
    // Display offset 2 is the end of line 0 and the start of line 1.
    let before = layout.caret_rect_with(2, Affinity::Before).unwrap();
    assert_eq!((before.x, before.y), (16.0, 0.0), "Before stays upstream");
    let after = layout.caret_rect_with(2, Affinity::After).unwrap();
    assert_eq!((after.x, after.y), (0.0, 20.0), "After takes the next line");
    // caret_rect defaults to Before; line_at_display keeps the later-line rule.
    assert_eq!(layout.caret_rect(2).unwrap(), before);
    assert_eq!(layout.line_at_display(2), Some(1));
    assert_eq!(layout.line_at_display_with(2, Affinity::Before), Some(0));
    assert_eq!(layout.line_at_display_with(2, Affinity::After), Some(1));
}

#[test]
fn round_trip_in_display_space_for_every_caret() {
    let documents = [
        "plain text with spaces",
        "*em* **strong** `code` ![alt](i.png)\n",
        "> quote line one\n> quote line two\n",
        "- item one\n- item two\n",
        "# heading\n\ntext after\n",
        "a\r\nb\r\nc",
        "é中🙂 mixed 🙂 text",
        "[foo]: /url\n\nuse [foo] here\n",
        "```\nfenced code\n```\n",
    ];
    for document in documents {
        for width in [8.0, 20.0, 64.0, 1000.0] {
            let layout = mono(document, width);
            let index = index(document);
            for offsets in block_char_boundaries(&index) {
                for &source in &offsets {
                    if !is_caret_position(&layout, source) {
                        continue;
                    }
                    let Some(rect) = layout.caret_rect(source) else {
                        continue;
                    };
                    let point = rect.caret_point();
                    let back = layout.offset_at_point(point).unwrap();
                    if layout.display_at_source(source) == layout.display_at_source(back) {
                        continue;
                    }
                    // A visible break end shares x with the content end of the
                    // same line; x-only hit testing resolves the tie to the
                    // content end.
                    assert!(
                        is_break_end(&layout, source),
                        "{document:?} width {width}: {source} -> {back} is not a break end"
                    );
                    assert!(back < source);
                    assert_eq!(
                        layout.caret_rect(source),
                        layout.caret_rect(back),
                        "same caret geometry"
                    );
                }
            }
        }
    }
}

#[test]
fn far_x_on_a_wrapped_line_stays_on_that_line() {
    // The F-AR-001 repro exactly: "abcdef" at width 20 is three lines,
    // ab / cd / ef. A point past line 0's end must resolve to line 0's end,
    // not to a stop of line 1 or 2.
    let layout = mono("abcdef", 20.0);
    assert_eq!(layout.offset_at_point(Point::new(21.0, 5.0)), Some(2));
    assert_eq!(layout.offset_at_point(Point::new(100.0, 5.0)), Some(2));
    assert_eq!(layout.caret_rect(2).unwrap().x, 16.0);
    // Same on the middle line.
    assert_eq!(layout.offset_at_point(Point::new(21.0, 25.0)), Some(4));
    assert_eq!(layout.offset_at_point(Point::new(100.0, 25.0)), Some(4));
}

#[test]
fn a_point_on_line_k_resolves_no_further_than_line_k() {
    // The F-AR-001 property: the stop walk is bounded to the clicked line, so
    // no x on line k can pick a caret of a later line.
    let documents = [
        "abcdefghij",
        "the quick brown fox jumps over the lazy dog",
        "*em* and **strong** and `code` text",
        "é中🙂 mixed 🙂 text",
        "a\r\nb\r\nc",
        "> quoted line\n> second line\n",
    ];
    for document in documents {
        for width in [8.0, 16.0, 24.0, 40.0, 64.0] {
            let layout = mono(document, width);
            for (k, line) in layout.lines().iter().enumerate() {
                let y = line.y + line.height / 2.0;
                for x in [
                    0.0,
                    1.0,
                    line.width / 2.0,
                    line.width,
                    line.width + 1.0,
                    1e6,
                ] {
                    let back = layout.offset_at_point(Point::new(x, y)).unwrap();
                    let caret = layout.caret_rect_with(back, Affinity::Before).unwrap();
                    assert!(
                        caret.y <= line.y,
                        "{document:?}@{width}: point ({x}, {y}) on line {k} \
                         resolved to {back} with caret y {}",
                        caret.y
                    );
                }
            }
        }
    }
}

#[test]
fn empty_display_lines_have_geometry_of_their_own() {
    // Blocks 0 and 1 are hidden-only reference definitions: zero display
    // width, one 20 px line each, then "abc".
    let layout = mono("[a]: /x\n\n[b]: /y\n\nabc\n", 1000.0);
    assert_eq!(layout.block_count(), 3);
    assert_eq!(layout.caret_rect(0).unwrap().y, 0.0);
    let second = layout.blocks()[1].source.start;
    assert_eq!(layout.caret_rect(second).unwrap().y, 20.0);
    // Clicking each line returns an offset whose caret is on that line.
    for y in [5.0, 25.0, 45.0] {
        let back = layout.offset_at_point(Point::new(0.0, y)).unwrap();
        assert_eq!(layout.caret_rect(back).unwrap().y, y - 5.0, "click at {y}");
    }
    // A hidden marker split onto its own line at width 0 keeps its caret.
    let layout = mono("*a*", 0.0);
    assert_eq!(layout.caret_rect(0).unwrap().y, 0.0);
}

#[test]
fn inter_block_blank_offsets_clamp_to_the_previous_line() {
    // The blank line at source 4 belongs to no block and has no line box:
    // its offsets clamp to the end of the previous block's last line.
    let layout = mono("abc\n\ndef", 1000.0);
    let gap = layout.caret_rect(4).unwrap();
    assert_eq!((gap.x, gap.y), (24.0, 0.0));
    // A point at that end agrees with the clamped caret.
    let back = layout.offset_at_point(Point::new(24.0, 5.0)).unwrap();
    assert_eq!(layout.caret_rect(back).unwrap(), gap);
    // The next block starts on its own line.
    let next = layout.caret_rect(5).unwrap();
    assert_eq!((next.x, next.y), (0.0, 20.0));
}

#[test]
fn before_round_trip_is_exact_or_the_documented_collapse() {
    let documents = [
        "plain text with spaces",
        "*em* **strong** `code` ![alt](i.png)\n",
        "> quote\n> lines\n",
        "é中🙂 mixed text",
        "a\r\nb\r\nc",
    ];
    for document in documents {
        for width in [16.0, 40.0, 1000.0] {
            let layout = mono(document, width);
            let index = index(document);
            for offsets in block_char_boundaries(&index) {
                for &source in &offsets {
                    if !is_caret_position(&layout, source) {
                        continue;
                    }
                    let Some(rect) = layout.caret_rect(source) else {
                        continue;
                    };
                    let back = layout
                        .offset_at_point_with(rect.caret_point(), Affinity::Before)
                        .unwrap();
                    if back == source {
                        continue;
                    }
                    assert_eq!(
                        layout.offset_at_point(rect.caret_point()),
                        Some(back),
                        "Before is the default at {source}"
                    );
                    let from = layout.display_at_source(source).unwrap();
                    let to = layout.display_at_source(back).unwrap();
                    if from == to {
                        // A collapsed display run (hidden markers): Before is
                        // the smallest preimage of the shared offset.
                        let block = layout.lines()[layout.line_at_source(source).unwrap()].block;
                        let map = layout.display_map(block).unwrap();
                        assert_eq!(
                            map.display_to_source_with(from, Affinity::Before),
                            back,
                            "{document:?} width {width}: {source} -> {back}"
                        );
                    } else {
                        // A visible break end shares x with the content end.
                        assert!(
                            is_break_end(&layout, source),
                            "{document:?} width {width}: {source} -> {back}"
                        );
                        assert_eq!(layout.caret_rect(source), layout.caret_rect(back));
                    }
                }
            }
        }
    }
}
