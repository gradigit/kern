//! Content insets: the centered readable column, its wrap width, hit testing
//! in and out of the column, the incremental engine's inset state and seeded
//! randomized invariants.
//!
//! The genuine A/B oracle for the default (no inset) path is the existing
//! `wrap_equivalence` golden: it was captured from the pre-change tree and the
//! default constructors must reproduce it byte for byte (this suite cannot
//! re-bless it). `inset_zero_pins_the_default_constructors` only pins that the
//! zero-inset entry point delegates to the same path; the new inset geometry is
//! checked against an independently written oracle - the same document laid
//! out uninset at the literal column width `width - 2*inset`.

mod common;

use common::{assert_tiling, block_char_boundaries, index, is_break_end, is_caret_position, mono};
use kern_core::rng::SplitMix64;
use kern_core::{Affinity, BlockIndex, Reveal};
use kern_layout::{
    centered_inset, content_width, Layout, LayoutEngine, LineBox, MockMetrics, Point,
};

/// Documents covering every display-map construct the fixture set knows.
const DOCUMENTS: [&str; 9] = [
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

/// Widths spanning one-atom lines, fractional wrapping and no wrapping.
const WIDTHS: [f32; 7] = [0.0, 8.0, 20.0, 40.0, 64.0, 97.5, 1000.0];

/// One line of `a` must equal `b` after zeroing the inset origin.
fn assert_line_without_x(line: &LineBox, oracle: &LineBox, inset: f32, context: &str) {
    assert_eq!(line.x, inset, "{context}");
    let mut line = line.clone();
    line.x = 0.0;
    assert_eq!(&line, oracle, "{context}");
}

/// Every line of `layout` is `inset` pixels in and matches `oracle` otherwise.
fn assert_column_equivalent(layout: &Layout, oracle: &Layout, inset: f32, context: &str) {
    assert_eq!(layout.block_count(), oracle.block_count(), "{context}");
    assert_eq!(layout.line_count(), oracle.line_count(), "{context}");
    assert_eq!(layout.display(), oracle.display(), "{context}");
    assert_eq!(layout.total_height(), oracle.total_height(), "{context}");
    assert_eq!(layout.blocks(), oracle.blocks(), "{context}");
    for (line, expected) in layout.lines().iter().zip(oracle.lines()) {
        assert_line_without_x(line, expected, inset, context);
    }
}

/// The column width written out literally: the independent oracle formula,
/// never the implementation's `content_width`.
fn literal_column_width(width: f32, inset: f32) -> f32 {
    (width - 2.0 * inset).max(0.0)
}

/// A pseudo-random Markdown document mixing the constructs the display map
/// distinguishes.
fn generate(rng: &mut SplitMix64) -> String {
    const FRAGMENTS: &[&str] = &[
        "plain text ",
        "**strong** ",
        "*em* ",
        "`code` ",
        "[link](https://example.com) ",
        "![image](pic.png) ",
        "é中🙂 ",
        "combining é ",
        "tab\there ",
        "a\r\nb\r\n",
        "> quote ",
        "- item ",
        "# heading ",
        "[ref]: /url\n",
        "```\ncode\n```\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n",
        "\n",
        "word ",
        "averylongwordwithoutanyspaces ",
        "trailing   ",
    ];
    let mut document = String::new();
    for _ in 0..(6 + rng.below(20)) {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        if rng.below(4) == 0 {
            document.push('\n');
        }
    }
    document
}

fn metrics_for(rng: &mut SplitMix64) -> MockMetrics {
    if rng.below(2) == 0 {
        MockMetrics::monospace()
    } else {
        MockMetrics::proportional()
    }
}

#[test]
fn inset_zero_pins_the_default_constructors() {
    // The default constructors delegate with inset 0; this pins that the
    // delegation is exact on every observable, non-finite widths included.
    // It is a delegation pin, not an independent A/B: the pre-change golden in
    // `wrap_equivalence` is the A/B oracle.
    for document in DOCUMENTS {
        let index = index(document);
        for width in WIDTHS.into_iter().chain([f32::INFINITY, f32::NEG_INFINITY]) {
            for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                for reveal in [Reveal::NONE, Reveal::caret(3)] {
                    let plain =
                        Layout::build_with_metrics_and_reveal(&index, width, metrics, reveal);
                    let zero = Layout::build_with_inset(&index, width, metrics, reveal, 0.0);
                    assert_eq!(zero.width(), plain.width());
                    assert_eq!(zero.inset(), 0.0);
                    assert_eq!(zero.content_width(), plain.width());
                    assert_eq!(zero.lines(), plain.lines());
                    assert_eq!(zero.blocks(), plain.blocks());
                    assert_eq!(zero.total_height(), plain.total_height());
                    assert_eq!(zero.display(), plain.display());
                }
            }
        }
    }
}

#[test]
fn an_inset_layout_is_the_uninset_layout_at_the_column_width() {
    // Independent oracle: wrapping, breaks, heights and widths are exactly
    // the uninset layout at the narrower column; only `x` differs.
    let insets = [1.0, 7.5, 40.0, 200.0];
    for document in DOCUMENTS {
        let index = index(document);
        for width in WIDTHS.into_iter().chain([f32::INFINITY]) {
            for inset in insets {
                for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                    let layout =
                        Layout::build_with_inset(&index, width, metrics, Reveal::NONE, inset);
                    let oracle = Layout::build_with_metrics_and_reveal(
                        &index,
                        literal_column_width(width, inset),
                        metrics,
                        Reveal::NONE,
                    );
                    assert_eq!(layout.content_width(), oracle.width());
                    assert_column_equivalent(
                        &layout,
                        &oracle,
                        inset,
                        &format!("{document:?} width {width} inset {inset}"),
                    );
                }
            }
        }
    }
}

#[test]
fn an_inset_wider_than_the_window_wraps_at_zero() {
    // No negative wrap width: the column collapses, one atom per line, and
    // lines still start at the inset (they may hang outside the window).
    let layout = Layout::build_with_inset(
        &index("abc"),
        20.0,
        MockMetrics::monospace(),
        Reveal::NONE,
        50.0,
    );
    assert_eq!(layout.inset(), 50.0);
    assert_eq!(layout.content_width(), 0.0);
    assert_eq!(layout.line_count(), 3);
    for line in layout.lines() {
        assert_eq!(line.x, 50.0);
        assert_eq!(line.width, 8.0);
    }
    assert_eq!(layout.offset_at_point(Point::new(-10.0, 5.0)), Some(0));
    assert_eq!(layout.offset_at_point(Point::new(500.0, 5.0)), Some(1));
    // Exactly half: a zero-width column too.
    let half = Layout::build_with_inset(
        &index("abc"),
        100.0,
        MockMetrics::monospace(),
        Reveal::NONE,
        50.0,
    );
    assert_eq!(half.content_width(), 0.0);
}

#[test]
fn non_finite_and_negative_insets_are_no_inset() {
    for inset in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -8.0] {
        let layout = Layout::build_with_inset(
            &index("abc"),
            100.0,
            MockMetrics::monospace(),
            Reveal::NONE,
            inset,
        );
        assert_eq!(layout.inset(), 0.0, "inset {inset}");
        assert_eq!(layout.lines(), mono("abc", 100.0).lines(), "inset {inset}");
    }
}

#[test]
fn centered_inset_math() {
    assert_eq!(centered_inset(1000.0, None), 0.0);
    assert_eq!(centered_inset(1000.0, Some(600.0)), 200.0);
    assert_eq!(centered_inset(1001.0, Some(600.0)), 200.5);
    assert_eq!(centered_inset(1000.0, Some(1000.0)), 0.0, "exact fit");
    assert_eq!(
        centered_inset(1000.0, Some(2000.0)),
        0.0,
        "wider than window"
    );
    for width in [0.0, -100.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(centered_inset(width, Some(600.0)), 0.0, "width {width}");
    }
    for readable in [0.0, -5.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(
            centered_inset(1000.0, Some(readable)),
            0.0,
            "readable {readable}"
        );
    }
}

#[test]
fn content_width_math() {
    assert_eq!(content_width(1000.0, 0.0), 1000.0);
    // The zero-inset path is exact, negative and infinite widths included.
    for width in [-5.0, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(content_width(width, 0.0), width, "width {width}");
    }
    assert_eq!(content_width(f32::INFINITY, 10.0), f32::INFINITY);
    assert_eq!(content_width(1000.0, 100.0), 800.0);
    assert_eq!(content_width(100.0, 100.0), 0.0);
    assert_eq!(content_width(100.0, 150.0), 0.0, "clamped, never negative");
    // Non-finite insets are no inset.
    assert_eq!(content_width(1000.0, f32::NAN), 1000.0);
    assert_eq!(content_width(1000.0, f32::INFINITY), 1000.0);
}

#[test]
fn margins_clamp_to_the_line_edges() {
    let layout = Layout::build_with_inset(
        &index("abcdef\nghijkl\n\nwrapped words here"),
        40.0,
        MockMetrics::monospace(),
        Reveal::NONE,
        12.0,
    );
    for (number, line) in layout.lines().iter().enumerate() {
        let y = line.y + line.height / 2.0;
        // Clamped to the line's first caret. (At a soft-wrap boundary the
        // Before affinity paints that offset at the end of the previous line;
        // the offset is still this line's start.)
        let left = layout
            .offset_at_point(Point::new(line.x - 1000.0, y))
            .unwrap();
        assert_eq!(
            left, line.source.start,
            "line {number}: left margin clamps to the line start"
        );
        // Clamped to the line's last caret before its break.
        let right = layout
            .offset_at_point(Point::new(line.x + line.width + 1000.0, y))
            .unwrap();
        assert_eq!(
            right, line.content_source.end,
            "line {number}: right margin clamps to the line end"
        );
        let right_rect = layout.caret_rect(right).unwrap();
        assert_eq!(
            right_rect.x,
            line.x + line.width,
            "line {number}: right margin clamps in"
        );
        assert_eq!(right_rect.y, line.y, "line {number}: stays on its line");
    }
}

#[test]
fn caret_round_trip_inside_the_column() {
    for document in DOCUMENTS {
        let index = index(document);
        for width in [40.0, 97.5, 1000.0] {
            for inset in [3.0, 17.5, 60.0] {
                let layout = Layout::build_with_inset(
                    &index,
                    width,
                    MockMetrics::monospace(),
                    Reveal::NONE,
                    inset,
                );
                for offsets in block_char_boundaries(&index) {
                    for &source in &offsets {
                        if !is_caret_position(&layout, source) {
                            continue;
                        }
                        let Some(rect) = layout.caret_rect(source) else {
                            continue;
                        };
                        // The caret is inside the column, on the line it
                        // actually paints on (at a soft-wrap boundary Before
                        // paints at the previous line's end).
                        let line = layout
                            .lines()
                            .iter()
                            .find(|line| line.y == rect.y)
                            .expect("the caret is on a line");
                        assert!(rect.x >= line.x, "{document:?} width {width} inset {inset}");
                        assert!(rect.x <= line.x + line.width.max(0.0));
                        // ...and the point round-trips to it, or to the
                        // documented collapse.
                        let back = layout.offset_at_point(rect.caret_point()).unwrap();
                        if back == source {
                            continue;
                        }
                        let from = layout.display_at_source(source).unwrap();
                        let to = layout.display_at_source(back).unwrap();
                        if from == to {
                            let block = line.block;
                            let map = layout.display_map(block).unwrap();
                            assert_eq!(
                                map.display_to_source_with(from, Affinity::Before),
                                back,
                                "{document:?} width {width} inset {inset}: {source} -> {back}"
                            );
                        } else {
                            assert!(
                                is_break_end(&layout, source),
                                "{document:?} width {width} inset {inset}: {source} -> {back}"
                            );
                            assert_eq!(layout.caret_rect(source), layout.caret_rect(back));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_engine_carries_the_inset() {
    let document = "# heading\n\nalpha beta gamma delta\n\n- one\n- two\n";
    let index = index(document);
    let mut engine = LayoutEngine::new(&index, 120.0, MockMetrics::monospace());
    engine.set_inset(24.0);
    // Staged, not applied: the view must not mix a new origin with old
    // wrapping before the sync.
    assert_eq!(engine.inset(), 0.0);
    assert_eq!(engine.layout().inset(), 0.0);
    assert_eq!(engine.layout().line(0).unwrap().x, 0.0);
    let stats = engine.sync(&index, 120.0, Reveal::NONE);
    assert_eq!(engine.inset(), 24.0);
    assert!(stats.inset_changed);
    assert!(stats.blocks_rewrapped > 0, "{stats:?}");
    assert_eq!(stats.blocks_reused, 0);
    let view = engine.layout();
    let oracle =
        Layout::build_with_inset(&index, 120.0, MockMetrics::monospace(), Reveal::NONE, 24.0);
    assert_eq!(view.inset(), 24.0);
    assert_eq!(view.line_count(), oracle.line_count());
    assert_eq!(view.total_height(), oracle.total_height());
    for line in 0..oracle.line_count() {
        assert_eq!(view.line(line).unwrap(), oracle.lines()[line]);
    }
    // The inset is part of the layout key: a second sync is idle.
    let idle = engine.sync(&index, 120.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
    // Margin clicks clamp to the line edges through the view too.
    let view = engine.layout();
    for line in view.lines() {
        let y = line.y + line.height / 2.0;
        let left = view.offset_at_point(Point::new(line.x - 500.0, y)).unwrap();
        let right = view
            .offset_at_point(Point::new(line.x + line.width + 500.0, y))
            .unwrap();
        assert_eq!(left, line.source.start);
        assert_eq!(right, line.content_source.end);
        assert_eq!(view.caret_rect(right).unwrap().x, line.x + line.width);
    }
}

#[test]
fn the_view_reports_the_synced_inset_not_a_staged_one() {
    let index = index("alpha beta gamma");
    let mut engine = LayoutEngine::new(&index, 120.0, MockMetrics::monospace());
    engine.set_inset(40.0);
    // Not synced: the view keeps the old origin and the old wrapping.
    assert_eq!(engine.layout().inset(), 0.0);
    assert_eq!(engine.layout().content_width(), 120.0);
    for line in engine.layout().lines() {
        assert_eq!(line.x, 0.0);
    }
    // Staging the applied value back cancels the pending change.
    engine.set_inset(0.0);
    let idle = engine.sync(&index, 120.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
    engine.set_inset(40.0);
    let stats = engine.sync(&index, 120.0, Reveal::NONE);
    assert!(stats.inset_changed, "{stats:?}");
    assert_eq!(engine.layout().inset(), 40.0);
    for line in engine.layout().lines() {
        assert_eq!(line.x, 40.0);
    }
}

#[test]
fn a_non_finite_engine_inset_is_no_inset() {
    let index = index("abc");
    let mut engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
    for inset in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -4.0] {
        engine.set_inset(inset);
        assert_eq!(engine.inset(), 0.0, "inset {inset}");
    }
    engine.set_inset(0.0);
    let idle = engine.sync(&index, 100.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

/// Apply one random edit (insert, delete, split or merge) to `index`.
fn random_edit(rng: &mut SplitMix64, index: &mut BlockIndex) {
    if index.blocks().is_empty() {
        index.apply_edit(0..0, "seed text\n");
        return;
    }
    let block = &index.blocks()[rng.below(index.blocks().len())];
    let (start, end) = (block.range.start, block.range.end);
    let at = start + rng.below(end - start + 1);
    match rng.below(6) {
        0 => index.apply_edit(at..at, "x"),
        1 => index.apply_edit(at..at, "\n"),
        2 => index.apply_edit(at..(at + 1).min(end), ""),
        3 => index.apply_edit(at..at, "**bold** "),
        4 => index.apply_edit(at..at, "[foo]: /url\n"),
        _ => index.apply_edit(at..(at + 5).min(end), ""),
    }
}

#[test]
fn seeded_randomized_insets() {
    // 0.5 is the smallest width the pre-existing randomized suite uses: a
    // literal zero width has a pre-existing CRLF hit-test corner unrelated to
    // insets (the dedicated wrap-width-zero test above covers the inset case).
    let widths = [
        0.5f32,
        1.0,
        8.0,
        13.5,
        24.0,
        40.0,
        97.0,
        400.0,
        f32::INFINITY,
    ];
    let readables = [
        None,
        Some(0.0f32),
        Some(6.0),
        Some(17.5),
        Some(40.0),
        Some(400.0),
        Some(1000.0),
        Some(f32::NAN),
        Some(-5.0),
    ];
    let mut rng = SplitMix64::new(0x1D5E_7000_0030);
    for seed in 0..12u64 {
        let document = generate(&mut rng);
        let mut index = index(&document);
        for _ in 0..4 {
            let width = widths[rng.below(widths.len())];
            let readable = readables[rng.below(readables.len())];
            let inset = centered_inset(width, readable);
            let metrics = metrics_for(&mut rng);
            let context = format!("seed {seed} width {width} readable {readable:?}");

            // A fresh layout, checked against the uninset oracle.
            let layout = Layout::build_with_inset(&index, width, metrics, Reveal::NONE, inset);
            assert_tiling(&layout);
            assert_eq!(layout.inset(), inset, "{context}");
            for line in layout.lines() {
                assert_eq!(line.x, inset, "{context}");
            }
            let oracle = Layout::build_with_metrics_and_reveal(
                &index,
                literal_column_width(width, inset),
                metrics,
                Reveal::NONE,
            );
            assert_eq!(layout.content_width(), oracle.width(), "{context}");
            assert_column_equivalent(&layout, &oracle, inset, &context);

            // Hit testing inside the column round-trips at every caret.
            for offsets in block_char_boundaries(&index) {
                for &source in &offsets {
                    if !is_caret_position(&layout, source) {
                        continue;
                    }
                    let Some(rect) = layout.caret_rect(source) else {
                        continue;
                    };
                    let back = layout.offset_at_point(rect.caret_point()).unwrap();
                    if back != source {
                        let from = layout.display_at_source(source).unwrap();
                        let to = layout.display_at_source(back).unwrap();
                        // A hit may collapse to another source offset only
                        // when that is the same display position (hidden
                        // runs) or the same painted geometry (a break end,
                        // and the pre-existing tiny-width CRLF interior,
                        // which reproduces at inset 0 on the pre-change
                        // tree).
                        assert!(
                            from == to
                                || is_break_end(&layout, source)
                                || layout.caret_rect(source) == layout.caret_rect(back),
                            "{context}: {source} -> {back}, display {from} -> {to}, rect {rect:?}"
                        );
                    }
                }
            }

            // The engine agrees with the materialized layout, also after an
            // edit and re-sync.
            let mut engine = LayoutEngine::new(&index, width, metrics);
            engine.set_inset(inset);
            let stats = engine.sync(&index, width, Reveal::NONE);
            assert_eq!(stats.inset_changed, inset != 0.0, "{context}");
            let view = engine.layout();
            assert_eq!(view.line_count(), layout.line_count(), "{context}");
            assert_eq!(view.total_height(), layout.total_height(), "{context}");
            for line in 0..layout.line_count() {
                assert_eq!(view.line(line).unwrap(), layout.lines()[line], "{context}");
            }
            random_edit(&mut rng, &mut index);
            let stats = engine.sync(&index, width, Reveal::NONE);
            assert!(!stats.is_empty(), "{context}: the edit did work");
            let oracle = Layout::build_with_inset(&index, width, metrics, Reveal::NONE, inset);
            let view = engine.layout();
            assert_eq!(view.line_count(), oracle.line_count(), "{context}");
            for line in 0..oracle.line_count() {
                assert_eq!(view.line(line).unwrap(), oracle.lines()[line], "{context}");
            }
        }
    }
}
