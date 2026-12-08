//! Viewport assembly: scroll offset to visible line/block range.

mod common;

use common::mono;

#[test]
fn viewport_at_document_start() {
    // Ten lines of 20 px: 0..200.
    let layout = mono("a\nb\nc\nd\ne\nf\ng\nh\ni\nj", 1000.0);
    assert_eq!(layout.line_count(), 10);
    let viewport = layout.viewport(0.0, 45.0);
    assert_eq!(viewport.top, 0.0);
    assert_eq!(viewport.lines, 0..3);
    assert_eq!(viewport.blocks, 0..1);
}

#[test]
fn viewport_at_an_interior_offset() {
    let layout = mono("a\nb\nc\nd\ne\nf\ng\nh\ni\nj", 1000.0);
    let viewport = layout.viewport(20.0, 40.0);
    assert_eq!(viewport.top, 20.0);
    // Lines starting before 60: 0, 1, 2 -> exclusive end 3; line 0 ends at 20
    // so it is not visible.
    assert_eq!(viewport.lines, 1..3);
}

#[test]
fn viewport_at_document_end_clamps_the_scroll() {
    let layout = mono("a\nb\nc\nd\ne\nf\ng\nh\ni\nj", 1000.0);
    // Total 200, viewport 50 -> the scroll clamps to 150.
    let viewport = layout.viewport(f32::MAX, 50.0);
    assert_eq!(viewport.top, 150.0);
    assert_eq!(viewport.lines, 7..10);
    // A height larger than the document clamps to the top.
    let viewport = layout.viewport(100.0, 1000.0);
    assert_eq!(viewport.top, 0.0);
    assert_eq!(viewport.lines, 0..10);
}

#[test]
fn viewport_negative_scroll_and_height() {
    let layout = mono("a\nb\nc", 100.0);
    let viewport = layout.viewport(-50.0, 20.0);
    assert_eq!(viewport.top, 0.0);
    assert_eq!(viewport.lines, 0..1);
    let viewport = layout.viewport(10.0, -5.0);
    assert_eq!(viewport.height, 0.0);
    // A zero-height viewport still shows the line containing the offset.
    assert_eq!(viewport.lines, 0..1);
    assert_eq!(viewport.blocks, 0..1);
}

#[test]
fn viewport_with_zero_height_blocks() {
    // A reference definition has zero display width but a full line height;
    // with a zero line height every block is zero-height.
    let layout = kern_layout::Layout::build_with_metrics(
        &common::index("a\n\nb\n\nc"),
        100.0,
        kern_layout::MockMetrics::monospace().with_line_height(0.0),
    );
    assert_eq!(layout.line_count(), 3);
    assert_eq!(layout.total_height(), 0.0);
    let viewport = layout.viewport(0.0, 100.0);
    // Every line ends at 0, so none intersects [0, 100): the range is empty.
    assert_eq!(viewport.top, 0.0);
    assert_eq!(viewport.lines, 3..3);
    // Hit testing still clamps into the document.
    assert_eq!(layout.block_at_y(0.0), Some(2), "clamped to the last line");
    assert_eq!(layout.block_at_y(-10.0), Some(0));
}

#[test]
fn viewport_spans_blocks_and_includes_empty_display_blocks_between() {
    // Block 0 "ab", block 1 is a hidden reference definition (zero display),
    // block 2 "cd". All have height 20.
    let text = "ab\n\n[foo]: /url\n\ncd";
    let layout = mono(text, 1000.0);
    assert_eq!(layout.block_count(), 3);
    assert_eq!(layout.total_height(), 60.0);
    let viewport = layout.viewport(0.0, 60.0);
    assert_eq!(viewport.lines, 0..3);
    assert_eq!(viewport.blocks, 0..3);
    // The middle line is zero-width but occupies its 20 px of height.
    assert_eq!(layout.lines()[1].width, 0.0);
    let viewport = layout.viewport(20.0, 20.0);
    assert_eq!(viewport.lines, 1..2);
    assert_eq!(viewport.blocks, 1..2);
}

#[test]
fn height_summary_rebuilds_exactly_after_block_insertion_and_removal() {
    // `HeightSummary` has rebuild and point `update` only - no splice - so a
    // structural edit rebuilds it (O(n)). This pins that the rebuild after an
    // edit is exact, not that the update is incremental (that is the next
    // unit).
    let mut index = common::index("aaa\n\nbbb\n\nccc");
    let layout = kern_layout::Layout::build(&index, 100.0);
    assert_eq!(layout.block_count(), 3);
    let ys: Vec<f32> = layout.lines().iter().map(|line| line.y).collect();
    assert_eq!(ys, vec![0.0, 20.0, 40.0]);

    // Insert a new one-line block before "bbb" (char offset 5).
    index.apply_edit(5..5, "ddd\n\n");
    let layout = kern_layout::Layout::build(&index, 100.0);
    assert_eq!(layout.block_count(), 4);
    let ys: Vec<f32> = layout.lines().iter().map(|line| line.y).collect();
    assert_eq!(ys, vec![0.0, 20.0, 40.0, 60.0]);
    assert_eq!(layout.total_height(), 80.0);
    assert_eq!(layout.blocks()[2].source, 10..14, "\"bbb\\n\"");

    // Remove it again: every offset shifts back exactly.
    index.apply_edit(5..10, "");
    let layout = kern_layout::Layout::build(&index, 100.0);
    assert_eq!(layout.block_count(), 3);
    let ys: Vec<f32> = layout.lines().iter().map(|line| line.y).collect();
    assert_eq!(ys, vec![0.0, 20.0, 40.0]);
    assert_eq!(layout.total_height(), 60.0);
}

#[test]
fn viewport_ranges_match_a_naive_prefix_scan() {
    let document = (0..40)
        .map(|i| format!("line {i} {}", "word ".repeat(i % 5)))
        .collect::<Vec<_>>()
        .join("\n\n");
    let layout = mono(&document, 120.0);
    let heights: Vec<f32> = layout.lines().iter().map(|line| line.height).collect();
    let total: f32 = heights.iter().sum();
    for step in 0..40 {
        let scroll = step as f32 * 37.0 - 100.0;
        let height = (step % 7) as f32 * 13.0;
        let viewport = layout.viewport(scroll, height);
        let max_top = (total - height).max(0.0);
        let top = scroll.clamp(0.0, max_top);
        let bottom = top + height;
        // Naive: count lines ending at or before top / starting before bottom.
        let mut first = 0;
        let mut last = 0;
        let mut prefix = 0.0f32;
        for (line, &line_height) in heights.iter().enumerate() {
            if prefix + line_height <= top {
                first = line + 1;
            }
            if prefix < bottom {
                last = line + 1;
            }
            prefix += line_height;
        }
        assert_eq!(viewport.top, top, "step {step}");
        assert_eq!(
            viewport.lines.start,
            first.min(heights.len()),
            "step {step}"
        );
        assert_eq!(
            viewport.lines.end,
            last.max(first).min(heights.len()),
            "step {step}"
        );
    }
}
