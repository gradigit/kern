//! Seeded randomized checks over generated Markdown.

mod common;

use std::ops::Range;

use common::{assert_tiling, block_char_boundaries, index, is_break_end, is_caret_position};
use kern_core::{rng::SplitMix64, Affinity};
use kern_layout::{Layout, MockMetrics, Point};

/// A pseudo-random Markdown document mixing every construct the display map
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
    let fragments = 8 + rng.below(30);
    for _ in 0..fragments {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        if rng.below(4) == 0 {
            document.push('\n');
        }
    }
    document
}

/// Naive viewport oracle over the line heights.
fn naive_viewport(layout: &Layout, scroll: f32, height: f32) -> (f32, Range<usize>) {
    let heights: Vec<f32> = layout.lines().iter().map(|line| line.height).collect();
    let total: f32 = heights.iter().sum();
    let max_top = (total - height).max(0.0);
    let top = scroll.clamp(0.0, max_top);
    let bottom = top + height;
    let mut prefix = 0.0f32;
    let mut first = 0;
    let mut last = 0;
    for (line, &line_height) in heights.iter().enumerate() {
        if prefix + line_height <= top {
            first = line + 1;
        }
        if prefix < bottom {
            last = line + 1;
        }
        prefix += line_height;
    }
    (
        top,
        first.min(heights.len())..last.max(first).min(heights.len()),
    )
}

#[test]
fn seeded_random_documents() {
    let mut rng = SplitMix64::new(0x00C0_FFEE);
    let widths = [0.5f32, 4.0, 8.0, 13.5, 24.0, 40.0, 97.0, 400.0];
    for seed in 0..16u64 {
        let mut document_rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(13));
        let document = generate(&mut document_rng);
        let block_index = index(&document);
        for _ in 0..3 {
            let width = widths[rng.below(widths.len())];
            let metrics = if rng.below(2) == 0 {
                MockMetrics::monospace()
            } else {
                MockMetrics::proportional()
            };
            let layout = Layout::build_with_metrics(&block_index, width, metrics);

            // Structural invariants.
            assert_tiling(&layout);

            // Viewport at random scroll offsets equals the naive prefix scan.
            for _ in 0..5 {
                let scroll = rng.below(4000) as f32 - 1000.0;
                let height = rng.below(400) as f32;
                let viewport = layout.viewport(scroll, height);
                let (top, lines) = naive_viewport(&layout, scroll, height);
                assert_eq!(viewport.top, top, "seed {seed} width {width}");
                assert_eq!(viewport.lines, lines, "seed {seed} width {width}");
                if !viewport.lines.is_empty() {
                    let first_block = layout.lines()[viewport.lines.start].block;
                    let last_block = layout.lines()[viewport.lines.end - 1].block + 1;
                    assert_eq!(viewport.blocks, first_block..last_block);
                }
            }

            // Hit testing round trip at every caret position.
            let document_end = layout.blocks().last().map_or(0, |block| block.source.end);
            for offsets in block_char_boundaries(&block_index) {
                for &source in &offsets {
                    if !is_caret_position(&layout, source) {
                        continue;
                    }
                    let rect = layout.caret_rect(source).unwrap();
                    let back = layout.offset_at_point(rect.caret_point()).unwrap();
                    assert!(
                        is_caret_position(&layout, back),
                        "hit test returned {back}, not a caret position"
                    );
                    if back == source {
                        continue;
                    }
                    let from = layout.display_at_source(source).unwrap();
                    let to = layout.display_at_source(back).unwrap();
                    if from == to {
                        // A collapsed display run: Before is the smallest
                        // preimage.
                        let block = layout.lines()[layout.line_at_source(source).unwrap()].block;
                        let map = layout.display_map(block).unwrap();
                        assert_eq!(
                            map.display_to_source_with(from, Affinity::Before),
                            back,
                            "seed {seed} width {width}: {source} -> {back}"
                        );
                    } else {
                        // A visible break end shares x with the content end.
                        assert!(
                            is_break_end(&layout, source),
                            "seed {seed} width {width}: {source} -> {back}"
                        );
                        assert_eq!(layout.caret_rect(source), layout.caret_rect(back));
                    }
                }
            }

            // Random points always clamp into the document.
            let source_end = document_end;
            for _ in 0..20 {
                let point = Point::new(
                    rng.below(2000) as f32 - 500.0,
                    rng.below(8000) as f32 - 1000.0,
                );
                let offset = layout.offset_at_point(point).unwrap();
                assert!(offset <= source_end, "seed {seed}: {offset} > {source_end}");
                assert!(is_caret_position(&layout, offset));
            }
        }
    }
}
