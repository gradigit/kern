//! Shared helpers for the kern-layout integration tests.

#![allow(dead_code)]

use kern_core::BlockIndex;
use kern_layout::{Layout, MockMetrics};

/// Index of `text`.
pub fn index(text: &str) -> BlockIndex {
    BlockIndex::new(text)
}

/// Monospace layout of `text` at `width`.
pub fn mono(text: &str, width: f32) -> Layout {
    Layout::build(&index(text), width)
}

/// Proportional layout of `text` at `width`.
pub fn proportional(text: &str, width: f32) -> Layout {
    Layout::build_with_metrics(&index(text), width, MockMetrics::proportional())
}

/// Assert the structural invariants of a layout: line boxes tile every block
/// in source and display space, content ranges nest, and `y` is the prefix sum
/// of the heights.
pub fn assert_tiling<M: kern_layout::TextMetrics>(layout: &Layout<M>) {
    for block_index in 0..layout.block_count() {
        let block = &layout.blocks()[block_index];
        let lines = &layout.lines()[block.lines.clone()];
        let mut source = block.source.start;
        let mut display = block.display.start;
        for (n, line) in lines.iter().enumerate() {
            assert_eq!(line.block, block.block);
            assert_eq!(line.line, n, "line numbering restarts per block");
            assert_eq!(line.source.start, source, "source gap/overlap at line {n}");
            assert_eq!(
                line.display.start, display,
                "display gap/overlap at line {n}"
            );
            assert!(
                line.source.start < line.source.end || block.source.is_empty(),
                "empty line {n}"
            );
            assert_eq!(line.content_source.start, line.source.start);
            assert!(line.content_source.end <= line.source.end);
            assert_eq!(line.content_display.start, line.display.start);
            assert!(line.content_display.end <= line.display.end);
            assert!(line.width >= 0.0);
            assert!(line.height > 0.0);
            source = line.source.end;
            display = line.display.end;
        }
        assert_eq!(source, block.source.end, "lines stop at the block end");
        assert_eq!(display, block.display.end, "lines tile the block display");
        let height: f32 = lines.iter().map(|line| line.height).sum();
        assert_eq!(height, block.height);
    }
    let mut y = 0.0;
    for line in layout.lines() {
        assert_eq!(line.y, y, "y is the prefix sum of heights");
        y += line.height;
    }
    assert_eq!(y, layout.total_height());
}

/// Every source byte offset that is a char boundary, per block.
pub fn block_char_boundaries(index: &BlockIndex) -> Vec<Vec<usize>> {
    index
        .blocks()
        .iter()
        .map(|block| {
            let start = index.text_buffer().char_to_byte(block.range.start);
            let end = index.text_buffer().char_to_byte(block.range.end);
            let text = index.text_buffer().slice(block.range.clone());
            let mut offsets: Vec<usize> = text
                .char_indices()
                .map(|(offset, _)| start + offset)
                .collect();
            offsets.push(end);
            offsets
        })
        .collect()
}

/// Whether `source` is a legal caret position: a char boundary that is not the
/// middle unit of a CRLF break. (Widget interiors are legal inputs that clamp
/// to the widget's edge, so they are not excluded.)
pub fn is_caret_position(layout: &kern_layout::Layout, source: usize) -> bool {
    let Some(block) = layout
        .blocks()
        .iter()
        .position(|block| block.source.start <= source && source <= block.source.end)
    else {
        return false;
    };
    let map = layout.display_map(block).unwrap();
    let display = map.source_to_display(source, kern_core::Affinity::Before);
    map.is_caret_position(display)
}

/// Whether `source` is a visible-break end: some line ends there and owns a
/// non-empty break. These positions share x with the line's content end, so
/// x-only hit testing resolves them to that earlier stop.
pub fn is_break_end(layout: &kern_layout::Layout, source: usize) -> bool {
    layout
        .lines()
        .iter()
        .any(|line| line.source.end == source && line.content_display.end < line.display.end)
}
