//! Incremental engine contracts: differential equality with a fresh
//! [`Layout`], slot reuse, summary round-trip, reveal and definition
//! invalidation, anchoring and the measurement work proof.

mod common;

use common::index;
use kern_core::{rng::SplitMix64, Affinity, BlockIndex, DefinitionMap, Reveal};
use kern_layout::{
    definitions_stamp, CountingMetrics, Layout, LayoutEngine, LayoutView, MockMetrics,
};

/// A pseudo-random Markdown document mixing every construct the display map
/// distinguishes.
fn generate(rng: &mut SplitMix64, fragments: usize) -> String {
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
    for _ in 0..fragments {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
        if rng.below(4) == 0 {
            document.push('\n');
        }
    }
    document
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
    match rng.below(9) {
        0 => index.apply_edit(at..at, "x"),
        1 => index.apply_edit(at..at, " "),
        2 => index.apply_edit(at..at, "\n"),
        3 => index.apply_edit(at..(at + 1).min(end), ""),
        4 => index.apply_edit(at..at, "**bold** "),
        5 => index.apply_edit(at..at, "[foo]: /url\n"),
        6 => index.apply_edit(at..at, "> "),
        // Same-length replacement: char and byte deltas are zero, so the
        // in-place fast path's window is as narrow as it gets. The alphabet
        // includes definition syntax so a replacement can change the
        // document's definitions without changing its length.
        7 => {
            let replacement = ['Z', '[', ']', ':', '*', '|', ' '][rng.below(7)];
            index.apply_edit(at..(at + 1).min(end), &replacement.to_string());
        }
        _ => index.apply_edit(at..(at + 5).min(end), ""),
    }
}

/// A random caret byte offset on a char boundary of some block.
fn random_caret(rng: &mut SplitMix64, index: &BlockIndex) -> usize {
    if index.blocks().is_empty() {
        return 0;
    }
    let block = rng.below(index.blocks().len());
    let range = index.block_byte_range(block).unwrap();
    let text = index
        .text_buffer()
        .slice(index.blocks()[block].range.clone());
    let mut offsets: Vec<usize> = text.char_indices().map(|(o, _)| range.start + o).collect();
    offsets.push(range.end);
    offsets[rng.below(offsets.len())]
}

/// Assert the engine's materialized view equals a fresh layout on every
/// observable: blocks, lines (ranges, widths, y, heights), total height,
/// summary mappings at random offsets and viewports.
fn assert_view_matches<M: kern_layout::TextMetrics>(
    view: &LayoutView<'_, M>,
    oracle: &Layout,
    rng: &mut SplitMix64,
    context: &str,
) {
    assert_eq!(view.block_count(), oracle.block_count(), "{context}");
    assert_eq!(view.line_count(), oracle.line_count(), "{context}");
    assert_eq!(view.display(), oracle.display(), "{context}");
    assert_eq!(view.total_height(), oracle.total_height(), "{context}");
    assert_eq!(
        view.y_for_line(oracle.line_count()),
        oracle.summary().y_for_line(oracle.line_count()),
        "{context}: total via y_for_line"
    );
    for block in 0..oracle.block_count() {
        assert_eq!(
            view.block(block).unwrap(),
            oracle.blocks()[block],
            "{context}: block {block}"
        );
        assert_eq!(
            view.block_source_range(block).unwrap(),
            oracle.blocks()[block].source,
            "{context}: block {block} source"
        );
    }
    for line in 0..oracle.line_count() {
        assert_eq!(
            view.line(line).unwrap(),
            oracle.lines()[line],
            "{context}: line {line}"
        );
        assert_eq!(
            view.y_for_line(line),
            oracle.summary().y_for_line(line),
            "{context}: y_for_line {line}"
        );
    }
    // Mapping surface: source <-> line <-> display, both affinities.
    let document_end = oracle.blocks().last().map_or(0, |block| block.source.end);
    for _ in 0..20 {
        let source = rng.below(document_end + 1);
        assert_eq!(
            view.line_at_source(source),
            oracle.line_at_source(source),
            "{context}: line_at_source({source})"
        );
        assert_eq!(
            view.block_at_source(source),
            oracle.block_at_source(source),
            "{context}: block_at_source({source})"
        );
        assert_eq!(
            view.display_at_source(source),
            oracle.display_at_source(source),
            "{context}: display_at_source({source})"
        );
    }
    for _ in 0..20 {
        let display = rng.below(oracle.display().end + 1);
        for affinity in [Affinity::Before, Affinity::After] {
            assert_eq!(
                view.line_at_display_with(display, affinity),
                oracle.line_at_display_with(display, affinity),
                "{context}: line_at_display_with({display}, {affinity:?})"
            );
        }
    }
    for block in oracle.blocks() {
        for source in [block.source.start, block.source.end] {
            for affinity in [Affinity::Before, Affinity::After] {
                assert_eq!(
                    view.caret_rect_with(source, affinity),
                    oracle.caret_rect_with(source, affinity),
                    "{context}: caret_rect_with({source}, {affinity:?})"
                );
            }
        }
    }
    for _ in 0..20 {
        let point = kern_layout::Point::new(
            rng.below(2000) as f32 - 500.0,
            rng.below(8000) as f32 - 1000.0,
        );
        for affinity in [Affinity::Before, Affinity::After] {
            assert_eq!(
                view.offset_at_point_with(point, affinity),
                oracle.offset_at_point_with(point, affinity),
                "{context}: offset_at_point_with({point:?}, {affinity:?})"
            );
        }
    }
    for _ in 0..25 {
        let y = match rng.below(7) {
            0 => -1.0,
            1 => 0.0,
            2 => oracle.total_height(),
            3 => f32::NAN,
            4 => oracle.total_height() / 2.0,
            _ => (rng.below(10_000) as f32) / 2.0 - 500.0,
        };
        assert_eq!(
            view.line_at_y(y),
            oracle.summary().line_at_y(y),
            "{context}: line_at_y({y})"
        );
        assert_eq!(
            view.block_at_y(y),
            oracle.block_at_y(y),
            "{context}: block_at_y({y})"
        );
    }
    for _ in 0..8 {
        let scroll = (rng.below(8000) as f32) / 2.0 - 1000.0;
        let height = (rng.below(800) as f32) / 2.0;
        assert_eq!(
            view.viewport(scroll, height),
            oracle.viewport(scroll, height),
            "{context}: viewport({scroll}, {height})"
        );
    }
}

#[test]
fn differential_against_fresh_layout_after_every_edit() {
    for seed in 0..40u64 {
        let mut rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(13));
        let fragments = 10 + rng.below(30);
        let document = generate(&mut rng, fragments);
        let mut index = index(&document);
        let line_height = [20.0f32, 18.4, 13.7, 0.5, 0.0][seed as usize % 5];
        let metrics = if seed % 3 == 0 {
            MockMetrics::proportional()
        } else {
            MockMetrics::monospace()
        }
        .with_line_height(line_height);
        let mut width = [24.0f32, 40.0, 97.0, 400.0][rng.below(4)];
        let mut engine = LayoutEngine::new(&index, width, metrics);
        let mut check_rng = SplitMix64::new(seed ^ 0xABCD);
        for step in 0..40 {
            random_edit(&mut rng, &mut index);
            if rng.below(8) == 0 {
                width = [8.0f32, 13.5, 24.0, 60.0, 300.0][rng.below(5)];
            }
            let reveal = if rng.below(2) == 0 {
                Reveal::NONE
            } else {
                Reveal::caret(random_caret(&mut rng, &index))
            };
            let stats = engine.sync(&index, width, reveal);
            // The incremental stamp (cached per-slot flags) equals the
            // from-scratch stamp over the document.
            assert_eq!(
                engine.definitions_stamp(),
                definitions_stamp(&index),
                "seed {seed} step {step}: definitions stamp"
            );
            assert_eq!(
                stats.lines_before,
                stats.lines_reused + stats.lines_removed,
                "seed {seed} step {step}: line accounting before"
            );
            assert_eq!(
                stats.lines_after,
                stats.lines_reused + stats.lines_inserted,
                "seed {seed} step {step}: line accounting after"
            );
            let oracle = Layout::build_with_metrics_and_reveal(&index, width, metrics, reveal);
            let context = format!("seed {seed} step {step} width {width}");
            assert_view_matches(&engine.layout(), &oracle, &mut check_rng, &context);
        }
    }
}

#[test]
fn one_block_edit_reuses_every_other_block() {
    let document = "# one\n\npara two\n\n> quote three\n\n- item four\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\ncode five\n```\n\nlast para six\n";
    let mut index = index(document);
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    let count = engine.block_count();
    assert!(count >= 7, "expected many blocks, got {count}");
    let before: Vec<u64> = (0..count)
        .map(|block| engine.block_generation(block).unwrap())
        .collect();

    // Insert enough text in the middle of block 1 to add wrapped lines: same
    // block count, same id, new content hash and a new block height.
    let block = index.blocks()[1].clone();
    let middle = block.range.start + (block.range.end - block.range.start) / 2;
    index.apply_edit(middle..middle, &"X".repeat(40));
    let stats = engine.sync(&index, 80.0, Reveal::NONE);

    assert_eq!(stats.blocks_total, count);
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert_eq!(stats.blocks_reused, count - 1, "{stats:?}");
    assert_eq!(stats.blocks_inserted, 0);
    assert_eq!(stats.blocks_removed, 0);
    assert_eq!(stats.blocks_moved, 0);
    assert_eq!(stats.summary_updates, 1);
    assert!(!stats.summary_rebuilt);
    assert_eq!(
        stats.lines_changed(),
        stats.lines_removed + stats.lines_inserted
    );

    let after: Vec<u64> = (0..count)
        .map(|block| engine.block_generation(block).unwrap())
        .collect();
    for (block, (old, new)) in before.iter().zip(&after).enumerate() {
        if block == 1 {
            assert_ne!(old, new, "edited block must be rebuilt");
        } else {
            assert_eq!(old, new, "block {block} must be reused byte-identically");
        }
    }

    // Reuse is exact: the view equals a fresh build.
    let mut rng = SplitMix64::new(1);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "after one edit");

    // A second sync with the same index and request does no work.
    let idle = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
    assert_eq!(idle.blocks_reused, count);
    assert_eq!(idle.lines_inserted, 0);
    assert_eq!(idle.lines_removed, 0);
    assert_eq!(idle.summary_updates, 0);
}

/// A length-changing edit (same block count) is bounded by the block
/// index's reparse range: only the window is audited and rebuilt, the suffix
/// is shifted by the byte delta, and the view still equals a fresh layout.
#[test]
fn length_changing_edit_is_bounded_by_the_reparse_range() {
    let mut rng = SplitMix64::new(7);
    let mut document = String::new();
    for _ in 0..200 {
        document.push_str(&generate(&mut rng, 8));
        document.push('\n');
    }
    let mut index = index(&document);
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    let count = engine.block_count();
    assert!(count > 100);
    let block = index.blocks()[count / 2].clone();
    let middle = block.range.start + (block.range.end - block.range.start) / 2;
    index.apply_edit(middle..middle, "x");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    assert_eq!(stats.blocks_total, count);
    assert_eq!(stats.blocks_inserted, 0, "{stats:?}");
    assert_eq!(stats.blocks_removed, 0, "{stats:?}");
    assert_eq!(stats.blocks_moved, 0, "{stats:?}");
    // The bounded path ran (a general-path sync reports no window) and the
    // audit covers the reparse window, not the document.
    let window = stats
        .bounded_window
        .clone()
        .expect("a length-changing single edit takes the bounded path");
    assert!(window.len() <= 128, "{stats:?}");
    assert!(stats.blocks_rebuilt <= 128, "{stats:?}");
    assert!(stats.blocks_reused >= count - 128, "{stats:?}");
    let mut check_rng = SplitMix64::new(1);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut check_rng, "after an insert");
    // The next idle sync is empty: every shifted suffix slot was re-keyed.
    let idle = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

/// A line-break edit changes the block count: the untouched suffix is shifted
/// by the net block delta (and reused), the window is rebuilt, and the view
/// equals a fresh layout.
#[test]
fn block_count_changing_edit_shifts_the_suffix() {
    let mut rng = SplitMix64::new(11);
    let mut document = String::new();
    for _ in 0..200 {
        document.push_str(&generate(&mut rng, 8));
        document.push('\n');
    }
    let mut index = index(&document);
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    let count = engine.block_count();
    let block = index.blocks()[count / 2].clone();
    let middle = block.range.start + (block.range.end - block.range.start) / 2;
    index.apply_edit(middle..middle, "\n\n");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    assert_ne!(
        index.blocks().len(),
        count,
        "the edit changed the block count"
    );
    assert!(
        stats.blocks_inserted > 0 || stats.blocks_removed > 0,
        "{stats:?}"
    );
    assert!(stats.blocks_moved > 0, "{stats:?}");
    assert!(stats.summary_rebuilt, "{stats:?}");
    // Bounded-path-only observables: the window leaves the suffix out, and
    // heights are rebuilt from the slots instead of updated block by block
    // (the general path would report summary updates here).
    let window = stats
        .bounded_window
        .clone()
        .expect("a block-count-changing single edit takes the bounded path");
    assert!(window.end < index.blocks().len(), "{stats:?}");
    assert_eq!(stats.summary_updates, 0, "{stats:?}");
    let mut check_rng = SplitMix64::new(2);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut check_rng, "after a split");
    let idle = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

/// F-TR-001: the app path passes its own definition map to
/// `sync_with_definitions`. Neither of `kern-view`'s two policies for keeping
/// it current (rebase the retained one, or rebuild it from the index after a
/// structural edit) may widen the window to the whole document: the untouched
/// suffix is shifted and reused, exactly as for a plain sync.
#[test]
fn view_path_with_a_caller_map_stays_reparse_bounded() {
    let mut rng = SplitMix64::new(21);
    let mut document = String::from("[head]: /head\n\n");
    for _ in 0..120 {
        document.push_str(&generate(&mut rng, 8));
        document.push('\n');
    }
    document.push_str("\n[tail]: /tail\n");
    let base = index(&document);
    let block = base.blocks()[base.blocks().len() / 2].clone();
    let middle = block.range.start + (block.range.end - block.range.start) / 2;
    for policy in ["rebased", "rebuilt from the index"] {
        let mut index = base.clone();
        let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
        let mut definitions = index.definitions().clone();
        engine.sync_with_definitions(&index, 80.0, Reveal::NONE, &definitions);
        let count = engine.block_count();
        assert!(count > 100);
        // Split a paragraph in the middle: the block count changes.
        index.apply_edit(middle..middle, "\n\n");
        let edit = index.last_edit().cloned().expect("edit");
        match policy {
            "rebased" => assert!(definitions.rebase(edit.byte_range.clone(), edit.delta())),
            _ => definitions = index.definitions().clone(),
        }
        let stats = engine.sync_with_definitions(&index, 80.0, Reveal::NONE, &definitions);
        let window = stats
            .bounded_window
            .clone()
            .unwrap_or_else(|| panic!("{policy}: a caller map stays on the bounded path"));
        assert!(window.end < index.blocks().len(), "{policy}: {stats:?}");
        assert!(stats.blocks_rebuilt <= 128, "{policy}: {stats:?}");
        assert!(
            stats.blocks_reused >= index.blocks().len() - 128,
            "{policy}: {stats:?}"
        );
        assert!(stats.blocks_moved > 0, "{policy}: {stats:?}");
        let mut check_rng = SplitMix64::new(3);
        let oracle = Layout::build(&index, 80.0);
        assert_view_matches(&engine.layout(), &oracle, &mut check_rng, policy);
        let idle = engine.sync_with_definitions(&index, 80.0, Reveal::NONE, &definitions);
        assert!(idle.is_empty(), "{policy}: {idle:?}");
    }
}

#[test]
fn height_summary_round_trips_after_edits() {
    for (seed, line_height) in [(1u64, 20.0f32), (2, 18.4), (3, 13.7), (4, 0.0)] {
        let mut rng = SplitMix64::new(seed);
        let fragments = 12 + rng.below(20);
        let document = generate(&mut rng, fragments);
        let mut index = index(&document);
        let metrics = MockMetrics::monospace().with_line_height(line_height);
        let mut engine = LayoutEngine::new(&index, 40.0, metrics);
        for round in 0..15 {
            random_edit(&mut rng, &mut index);
            engine.sync(&index, 40.0, Reveal::NONE);
            let view = engine.layout();
            let count = view.line_count();
            assert_eq!(view.total_height(), view.y_for_line(count));
            let mut previous = 0.0f32;
            for line in 0..count {
                let boxed = view.line(line).unwrap();
                assert_eq!(boxed.y, previous, "seed {seed} round {round} line {line}");
                assert_eq!(view.y_for_line(line), boxed.y);
                if boxed.height > 0.0 {
                    assert_eq!(view.line_at_y(boxed.y), Some(line));
                }
                previous = boxed.y + boxed.height;
            }
            assert_eq!(previous, view.total_height());
        }
    }
}

/// Offset strictly outside every block's byte range.
fn gap_offset(index: &BlockIndex) -> Option<usize> {
    (0..index.text_buffer().len_bytes()).find(|&offset| {
        index.blocks().iter().enumerate().all(|(block, _)| {
            let range = index.block_byte_range(block).unwrap();
            !(range.start <= offset && offset <= range.end)
        })
    })
}

#[test]
fn reveal_changes_relayout_only_affected_blocks() {
    let document =
        "# heading\n\n\npara one\n\n> quote *em*\n\n- item one\n- item two\n\nlast para\n";
    let index = index(document);
    let metrics = MockMetrics::monospace();
    let mut engine = LayoutEngine::new(&index, 100.0, metrics);
    let count = engine.block_count();
    let mut rng = SplitMix64::new(9);

    // Caret in the middle of block 2 reveals (and rebuilds) just that block.
    let range = index.block_byte_range(2).unwrap();
    let caret = range.start + (range.end - range.start) / 2;
    let stats = engine.sync(&index, 100.0, Reveal::caret(caret));
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert_eq!(stats.blocks_reused, count - 1);
    let oracle =
        Layout::build_with_metrics_and_reveal(&index, 100.0, metrics, Reveal::caret(caret));
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "caret mid block");

    // Same reveal again: idempotent.
    let idle = engine.sync(&index, 100.0, Reveal::caret(caret));
    assert!(idle.is_empty(), "{idle:?}");

    // Moving inside the same block keeps every other block untouched.
    let stats = engine.sync(&index, 100.0, Reveal::caret(caret - 1));
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert_eq!(stats.blocks_reused, count - 1);

    // A shared block boundary affects both neighbours (closed interval):
    // adjacent list items have `end(i) == start(i + 1)`.
    let (left, right) = index
        .blocks()
        .iter()
        .enumerate()
        .find_map(|(block, _)| {
            let end = index.block_byte_range(block).unwrap().end;
            (index.block_byte_range(block + 1).unwrap().start == end).then_some((block, block + 1))
        })
        .expect("the list items are adjacent blocks");
    assert!(left + 1 == right);
    let boundary = index.block_byte_range(left).unwrap().end;
    engine.sync(&index, 100.0, Reveal::NONE);
    let stats = engine.sync(&index, 100.0, Reveal::caret(boundary));
    assert_eq!(stats.blocks_rebuilt, 2, "{stats:?}");
    let oracle =
        Layout::build_with_metrics_and_reveal(&index, 100.0, metrics, Reveal::caret(boundary));
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "boundary caret");

    // A caret in a gap between blocks reveals nothing.
    let gap = gap_offset(&index).expect("the document has blank-line gaps");
    engine.sync(&index, 100.0, Reveal::NONE);
    let stats = engine.sync(&index, 100.0, Reveal::caret(gap));
    assert_eq!(stats.blocks_rebuilt, 0, "{stats:?}");
    assert_eq!(stats.blocks_reused, count);
}

#[test]
fn a_caret_move_in_a_large_document_touches_only_the_caret_window() {
    let document = "# heading\n\npara one\n\n> quote *em*\n\n- item one\n- item two\n\nlast para\n"
        .repeat(2000);
    let index = index(&document);
    let metrics = MockMetrics::monospace();
    let mut engine = LayoutEngine::new(&index, 100.0, metrics);
    let count = engine.block_count();
    assert!(count > 10_000, "{count} blocks");

    let range = index.block_byte_range(count / 2).unwrap();
    engine.sync(&index, 100.0, Reveal::caret(range.start));
    // No edit, same width and metrics: the sync must be bounded by the caret
    // window, never by the document.
    let stats = engine.sync(&index, 100.0, Reveal::caret(range.start + 1));
    let window = stats.bounded_window.clone().expect("a bounded window");
    assert!(
        window.len() <= 5,
        "{window:?} in a {count}-block document: {stats:?}"
    );
    assert!(stats.blocks_rebuilt <= 3, "{stats:?}");

    let mut rng = SplitMix64::new(11);
    let oracle = Layout::build_with_metrics_and_reveal(
        &index,
        100.0,
        metrics,
        Reveal::caret(range.start + 1),
    );
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "large reveal move");
}

#[test]
fn definition_changes_invalidate_every_slot() {
    let document = "[foo]: /url\n\nplain text\n\nsee [foo] here\n\nmore\n";
    let mut index = index(document);
    let mut engine = LayoutEngine::new(&index, 200.0, MockMetrics::monospace());
    let count = engine.block_count();
    let stamp = engine.definitions_stamp();
    assert_eq!(stamp, definitions_stamp(&index));

    // Edit the definition destination.
    let definition = index.blocks()[0].clone();
    let text = index.text_buffer().slice(definition.range.clone());
    let byte = text.find("/url").unwrap();
    let start = definition.range.start + text[..byte].chars().count();
    index.apply_edit(start..start + 4, "/other");
    let stats = engine.sync(&index, 200.0, Reveal::NONE);
    assert!(stats.definitions_changed, "{stats:?}");
    assert_eq!(stats.blocks_rebuilt, count, "{stats:?}");
    assert_eq!(stats.blocks_reused, 0);
    assert_ne!(engine.definitions_stamp(), stamp);
    let mut rng = SplitMix64::new(3);
    let oracle = Layout::build(&index, 200.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "after definition edit");

    // An unrelated edit leaves the definitions stamp alone.
    let block = index.blocks()[2].clone();
    index.apply_edit(block.range.start..block.range.start, "x");
    let stats = engine.sync(&index, 200.0, Reveal::NONE);
    assert!(!stats.definitions_changed, "{stats:?}");
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert_eq!(stats.blocks_reused, count - 1);
}

/// A claimed-block edit (heading, quote, definition-marker block) must not force
/// a full `DefinitionMap` rebuild: the engine decorates with the retained,
/// rebased map. Proven by the index's definitions cache staying empty after the
/// sync, plus measurement counters for the layout work.
#[test]
fn claimed_block_edit_does_not_rebuild_the_definition_map() {
    let document = "[foo]: /url \"title\"\n\n# heading with [foo]\n\n\
                    > quote [foo] text\n\nplain [foo] paragraph\n";
    let mut index = index(document);
    let metrics = CountingMetrics::new(MockMetrics::monospace());
    let mut engine = LayoutEngine::new(&index, 120.0, metrics);
    let count = engine.block_count();
    // The engine's construction may have forced the map; snapshot it, then edit.
    let mut definitions = index.definitions().clone();
    let reused_stamp = engine.definitions_stamp();

    // Edit the heading (a block with leaf-marker claims and a reference use).
    let heading = index.blocks()[1].clone();
    let heading_chars = heading.range.end - heading.range.start;
    let at = heading.range.start + 2;
    index.apply_edit(at..at, "X");
    assert!(
        index.cached_definitions().is_none(),
        "an edit drops the index's definition cache"
    );
    let edit = index.last_edit().expect("an edit").clone();
    let delta = edit.delta();
    assert!(
        definitions.rebase(edit.byte_range, delta),
        "a heading edit touches no definition span"
    );

    engine.metrics().reset();
    let stats = engine.sync_with_definitions(&index, 120.0, Reveal::NONE, &definitions);
    let measured = engine.metrics().counts();
    assert!(!stats.definitions_changed, "{stats:?}");
    assert_eq!(engine.definitions_stamp(), reused_stamp);
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert_eq!(stats.blocks_reused, count - 1, "{stats:?}");
    assert!(
        index.cached_definitions().is_none(),
        "the claimed-block sync rebuilt the whole definition map"
    );
    assert!(measured.chars > 0, "the edited block was measured");
    assert!(
        measured.chars <= 2 * (heading_chars as u64 + 1),
        "measured {} chars for a {heading_chars}-char heading",
        measured.chars
    );

    // And the retained map is still exact: the engine equals a fresh build.
    let mut rng = SplitMix64::new(0x05EE_D016);
    let oracle = Layout::build(&index, 120.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "claimed edit");

    // A control: an edit that changes a definition does rebuild the map.
    let definition = index.blocks()[0].clone();
    let text = index.text_buffer().slice(definition.range.clone());
    let destination = text.find("/url").unwrap();
    let start = definition.range.start + text[..destination].chars().count();
    index.apply_edit(start..start + 4, "/other");
    assert!(index.cached_definitions().is_none());
    let stats = engine.sync_with_definitions(&index, 120.0, Reveal::NONE, &definitions);
    assert!(stats.definitions_changed, "{stats:?}");
    assert!(
        index.cached_definitions().is_some(),
        "a definition change must rebuild the map"
    );
}

/// F-AR-001: a multi-line label can start in one block and end in another. An
/// edit in the start block changes the definition without changing any
/// `]:`-bearing block, so the map-derived stamp - not a `]:` text fold - must
/// force every slot that could be stale to rebuild.
#[test]
fn multiline_label_edit_invalidates_the_retained_map() {
    let document = "[a\nup\n]: /two\n\nrest text here\n";
    let mut index = index(document);
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    let stamp_before = engine.definitions_stamp();
    assert_eq!(index.definitions().spans().len(), 1);

    // Insert one byte at offset 0: the definition's span starts there, so
    // `[a` no longer opens a definition.
    index.apply_edit(0..0, "x");
    assert!(index.definitions().spans().is_empty());
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(stats.definitions_changed, "{stats:?}");
    assert_ne!(engine.definitions_stamp(), stamp_before);

    let mut rng = SplitMix64::new(0x16);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "multiline label edit");
}

/// F-AR-002: a block intersected by a definition span that starts before it
/// must not be treated as claim-free just because its own text has no `]:`.
#[test]
fn crossing_definition_span_is_not_mistaken_for_plain_text() {
    for document in [
        "[a\nup\n]: /two\n\nrest text here\n",
        "[d#\nup\n]: /two\n",
        "> [q\n> up\n]: /two\n",
    ] {
        let index = index(document);
        assert!(
            !index.definitions().spans().is_empty(),
            "the fixture has a definition"
        );
        let engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
        let mut rng = SplitMix64::new(0xD1F);
        let oracle = Layout::build(&index, 80.0);
        assert_view_matches(&engine.layout(), &oracle, &mut rng, document);
    }
}

/// F-AR-005 / F-RR-002: an engine constructed from an index that already has an
/// edit must not re-apply that edit's delta to its freshly built map.
#[test]
fn engine_constructed_from_an_edited_index_matches_a_fresh_layout() {
    let mut index = index("intro\n\n[a]: /url\n\nuse [a]\n");
    index.apply_edit(0..0, "X\n\n");
    assert_eq!(index.revision(), 1);
    let engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
    let mut rng = SplitMix64::new(0x17);
    let oracle = Layout::build(&index, 100.0);
    assert_view_matches(
        &engine.layout(),
        &oracle,
        &mut rng,
        "constructor after edit",
    );
}

/// F-TR-004: several edits between two syncs take the conservative fallback
/// (refresh the map) and stay differential-equal.
#[test]
fn multiple_edits_between_syncs_stay_correct() {
    let mut index = index("intro line\n\n[a]: /url\n\n# heading [a]\n\nlast paragraph\n");
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    index.apply_edit(0..0, "intro Σ\n\n");
    index.apply_edit(0..0, "more\n\n");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    // Two edits since the last sync: the engine cannot rebase by the last
    // envelope only, so it refreshes the retained map from the index (the
    // cache is filled again - a rebase would have left it empty). The map is
    // semantically identical, so the stamp (identity + fingerprint) does not
    // change and unchanged blocks are still reused.
    assert!(
        index.cached_definitions().is_some(),
        "the multi-edit fallback refreshes the retained map"
    );
    assert!(!stats.definitions_changed, "{stats:?}");
    let mut rng = SplitMix64::new(0x18);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "multi-edit sync");

    // The same through the external-map path, with the caller's map rebased
    // per edit (the view's protocol).
    let mut index = BlockIndex::new("intro line\n\n[a]: /url\n\n# heading [a]\n\nlast paragraph\n");
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    let mut definitions = index.definitions().clone();
    for text in ["intro Σ\n\n", "more\n\n"] {
        index.apply_edit(0..0, text);
        let edit = index.last_edit().unwrap().clone();
        let delta = edit.delta();
        assert!(definitions.rebase(edit.byte_range, delta));
    }
    engine.sync_with_definitions(&index, 80.0, Reveal::NONE, &definitions);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "multi-edit external");
}

/// F-AR-004: a caller-supplied map is reconciled even when the O(1) idle
/// early-out would otherwise fire (no edit, same width and reveal).
#[test]
fn sync_with_definitions_reconciles_an_external_map_when_idle() {
    let index = index("[a]: /url\n\n# heading [a]\n");
    let mut engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
    let before = engine.definitions_stamp();

    // A different map with no intervening edit must not be silently dropped.
    let stats = engine.sync_with_definitions(&index, 100.0, Reveal::NONE, &DefinitionMap::new());
    assert!(stats.definitions_changed, "{stats:?}");
    assert_ne!(engine.definitions_stamp(), before);

    // Handing the correct map back recovers the exact layout.
    let stats = engine.sync_with_definitions(&index, 100.0, Reveal::NONE, index.definitions());
    assert!(stats.definitions_changed, "{stats:?}");
    let mut rng = SplitMix64::new(0x19);
    let oracle = Layout::build(&index, 100.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "external recovery");

    // And an identical map is a true no-op.
    let stats = engine.sync_with_definitions(&index, 100.0, Reveal::NONE, index.definitions());
    assert!(stats.is_empty(), "{stats:?}");
}

#[test]
fn anchor_stays_on_its_content_across_edits_above() {
    let mut rng = SplitMix64::new(0xA11);
    let document = generate(&mut rng, 30);
    let mut index = index(&document);
    let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
    let target_block = index.blocks().len() * 3 / 4;
    let first_line = engine.layout().block(target_block).unwrap().lines.start;
    let anchor = engine.anchor(first_line + 1, 12.0).unwrap();
    let before = engine.resolve_anchor(anchor).unwrap();
    assert_eq!(before.offset, 12.0);

    // Insert two lines at the very top: content above the anchor grows.
    let first = index.blocks()[0].clone();
    index.apply_edit(
        first.range.start..first.range.start,
        "inserted line one\ninserted line two\n",
    );
    let stats = engine.sync(&index, 60.0, Reveal::NONE);
    assert!(stats.lines_inserted >= 2);

    let after = engine.resolve_anchor(anchor).unwrap();
    assert_eq!(after.offset, 12.0);
    assert!(after.block > before.block || after.line > before.line);
    assert_eq!(
        after.line as isize - before.line as isize,
        stats.lines_inserted as isize - stats.lines_removed as isize
    );
    let delta_y = after.y - before.y;
    assert!(delta_y > 0.0, "anchor must move down: {delta_y}");
    // Keeping the anchor at the same screen position is a scroll shift.
    let scroll = 100.0f32;
    let anchored_before = before.y - scroll;
    let anchored_after = after.y - (scroll + delta_y);
    assert!((anchored_after - anchored_before).abs() < 0.01);

    let mut check_rng = SplitMix64::new(1);
    let oracle = Layout::build(&index, 60.0);
    assert_view_matches(&engine.layout(), &oracle, &mut check_rng, "after top edit");
}

#[test]
fn one_block_edit_measures_only_that_block() {
    let mut rng = SplitMix64::new(0xB0B);
    let mut document = String::new();
    for _ in 0..120 {
        document.push_str(&generate(&mut rng, 8));
        document.push('\n');
    }
    let mut index = index(&document);
    let metrics = CountingMetrics::new(MockMetrics::monospace());
    let mut engine = LayoutEngine::new(&index, 80.0, metrics);
    let full = engine.metrics().counts();
    assert!(full.chars > 0, "a full build measures text");

    engine.metrics().reset();
    let block = index.blocks()[index.blocks().len() / 2].clone();
    let block_chars = block.range.end - block.range.start;
    let middle = block.range.start + block_chars / 2;
    index.apply_edit(middle..middle, "zz");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    let measured = engine.metrics().counts();

    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    assert!(measured.chars > 0, "the edited block must be measured");
    // The block is measured once (twice at most, for atoms re-measured after
    // a wrap), never the document.
    assert!(
        measured.chars <= 2 * (block_chars as u64 + 2),
        "measured {} chars for a {block_chars}-char block",
        measured.chars
    );
    assert!(
        measured.chars * 10 < full.chars,
        "measured {} of {} full-build chars",
        measured.chars,
        full.chars
    );
    // An idle sync measures nothing at all.
    engine.metrics().reset();
    let idle = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(idle.is_empty());
    assert_eq!(engine.metrics().counts(), Default::default());
}

// ---------------------------------------------------------------------------
// Review repros (KU-win-015 fix round 1)
// ---------------------------------------------------------------------------

/// F-AR-001: the delta-derived byte ranges must never wrap, panic or go stale.
#[test]
fn derived_byte_ranges_are_never_wrong() {
    let mut rng = SplitMix64::new(7);
    let mut check = |engine: &LayoutEngine<MockMetrics>, index: &BlockIndex, context: &str| {
        for block in 0..engine.block_count() {
            assert_eq!(
                engine.layout().block_source_range(block),
                Some(index.block_byte_range(block).unwrap()),
                "{context}: block {block} source range"
            );
        }
        let oracle = Layout::build_with_metrics_and_reveal(
            index,
            200.0,
            MockMetrics::monospace(),
            Reveal::NONE,
        );
        assert_view_matches(&engine.layout(), &oracle, &mut rng, context);
    };

    // Minimal panic: an edit that changes bytes without the block count.
    let mut doc = index("🙂");
    let mut engine = LayoutEngine::new(&doc, 60.0, MockMetrics::monospace());
    doc.apply_edit(0..1, "\nΣ");
    engine.sync(&doc, 60.0, Reveal::NONE);
    check(&engine, &doc, "minimal");

    // Two edits with different char and byte deltas between syncs.
    let mut doc = index("first\n\nmiddle\n\nlast\n");
    let mut engine = LayoutEngine::new(&doc, 200.0, MockMetrics::monospace());
    doc.apply_edit(0..0, "Σ");
    let last = doc.blocks().last().unwrap().clone();
    doc.apply_edit(last.range.start..last.range.start + 1, "Σ");
    engine.sync(&doc, 200.0, Reveal::NONE);
    check(&engine, &doc, "two edits");

    // Silent stale reuse: a wrong derived range flips the reveal key.
    let mut doc = index("aaa\n\n# one\n\n## two\n\n### three\n");
    let mut engine = LayoutEngine::new(&doc, 200.0, MockMetrics::monospace());
    doc.apply_edit(0..0, "Σ");
    let last = doc.blocks().last().unwrap().clone();
    doc.apply_edit(last.range.start..last.range.start + 1, "Σ");
    let caret = doc.block_byte_range(2).unwrap().start;
    engine.sync(&doc, 200.0, Reveal::caret(caret));
    for block in 0..engine.block_count() {
        assert_eq!(
            engine.layout().block_source_range(block),
            Some(doc.block_byte_range(block).unwrap()),
            "stale reuse: block {block}"
        );
    }
    let oracle = Layout::build_with_metrics_and_reveal(
        &doc,
        200.0,
        MockMetrics::monospace(),
        Reveal::caret(caret),
    );
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "stale reuse");
}

/// F-AR-002: the reveal key is the caret's position inside the block, so a
/// block moving under a stationary caret re-lays out.
#[test]
fn reveal_key_is_block_local_after_a_move() {
    let mut index = index("| a |\na1. > 1. a\nb> | a |\n> \n");
    let mut engine = LayoutEngine::new(&index, 30.0, MockMetrics::monospace());
    engine.sync(&index, 30.0, Reveal::caret(27));
    index.apply_edit(5..11, "1.  ");
    let stats = engine.sync(&index, 30.0, Reveal::caret(27));
    assert!(stats.blocks_rebuilt >= 1, "{stats:?}");
    let oracle = Layout::build_with_metrics_and_reveal(
        &index,
        30.0,
        MockMetrics::monospace(),
        Reveal::caret(27),
    );
    let mut rng = SplitMix64::new(4);
    assert_view_matches(
        &engine.layout(),
        &oracle,
        &mut rng,
        "moved block under caret",
    );
}

/// F-AR-004: a document growing from zero blocks refreshes the retained
/// definitions map (and the empty-to-nonempty differential).
#[test]
fn definitions_refresh_after_an_empty_document() {
    let mut index = index("");
    let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
    index.apply_edit(0..0, "[a]: /url\n\nsee [a] here\n");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(stats.definitions_changed, "{stats:?}");
    let mut rng = SplitMix64::new(5);
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "empty to nonempty");

    // Empty again, then regrow with a different definition.
    let len = index.text_buffer().len_chars();
    index.apply_edit(0..len, "");
    engine.sync(&index, 80.0, Reveal::NONE);
    assert_eq!(engine.line_count(), 0);
    index.apply_edit(0..0, "[b]: /u2\n\nsee [b]\n");
    let stats = engine.sync(&index, 80.0, Reveal::NONE);
    assert!(stats.definitions_changed, "{stats:?}");
    let oracle = Layout::build(&index, 80.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "emptied and regrown");
}

/// F-AR-005: an out-of-range caret is clamped for the key exactly like
/// `Layout` clamps it for block-marker reveal.
#[test]
fn caret_past_the_document_end_is_clamped_like_layout() {
    let index = index("# heading");
    let mut engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
    let stats = engine.sync(&index, 100.0, Reveal::caret(usize::MAX));
    assert_eq!(stats.blocks_rebuilt, 1, "{stats:?}");
    let oracle = Layout::build_with_metrics_and_reveal(
        &index,
        100.0,
        MockMetrics::monospace(),
        Reveal::caret(usize::MAX),
    );
    let mut rng = SplitMix64::new(6);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "caret past end");
}

/// F-AR-003 / F-TR-002: the display-map view describes the block's current
/// position, not the position it was built at.
#[test]
fn block_display_map_rebases_to_the_current_position() {
    let mut index = index("first paragraph\n\nsecond paragraph\n\nthird paragraph\n");
    let mut engine = LayoutEngine::new(&index, 200.0, MockMetrics::monospace());
    index.apply_edit(0..0, "inserted line\n\n");
    engine.sync(&index, 200.0, Reveal::NONE);
    let oracle = Layout::build(&index, 200.0);
    let view = engine.layout();
    for block in 0..view.block_count() {
        let map = view.block_display_map(block).unwrap();
        assert_eq!(map.block(), oracle.blocks()[block].source, "block {block}");
        assert_eq!(
            map.display(),
            oracle.blocks()[block].display,
            "block {block}"
        );
        let oracle_map = oracle.display_map(block).unwrap();
        for source in [map.block().start, map.block().start + 1, map.block().end] {
            assert_eq!(
                map.source_to_display(source, Affinity::Before),
                oracle_map.source_to_display(source, Affinity::Before),
                "block {block} source {source}"
            );
        }
        for display in [
            map.display().start,
            map.display().start + 1,
            map.display().end,
        ] {
            assert_eq!(
                map.display_to_source(display),
                oracle_map.display_to_source(display),
                "block {block} display {display}"
            );
        }
    }
}

/// F-TR-003: syncing a different document violates the documented
/// precondition, but must be best-effort, not a panic.
#[test]
fn syncing_an_unrelated_index_is_best_effort() {
    let mut engine = LayoutEngine::new(&index("aaaa\n\nbbbb\n"), 100.0, MockMetrics::monospace());
    let unrelated = index("éééé\n\nbb\n");
    engine.sync(&unrelated, 100.0, Reveal::NONE);
    let mut rng = SplitMix64::new(10);
    let oracle = Layout::build(&unrelated, 100.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "unrelated document");
}

/// F-TR-007: the anchor pins a source offset, not a line number.
#[test]
fn anchor_pins_a_source_offset_inside_its_block() {
    let mut index = index("first para\n\nsecond *para* with quite a lot of text\n\nthird\n");
    let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
    let block = 1;
    let line = engine.layout().block(block).unwrap().lines.start + 1;
    let anchor = engine.anchor(line, 3.0).unwrap();
    let before = engine.resolve_anchor(anchor).unwrap();
    // Insert wrapped lines before the anchored line, inside the same block.
    let start = index.blocks()[block].range.start;
    index.apply_edit(start..start, "inserted words that wrap ");
    engine.sync(&index, 60.0, Reveal::NONE);
    let after = engine.resolve_anchor(anchor).unwrap();
    assert_eq!(after.offset, 3.0);
    assert_eq!(after.block, before.block, "same block id resolves to it");
    let source_start = engine.layout().block_source_range(block).unwrap().start;
    let line = engine.layout().line(after.line).unwrap();
    assert!(
        line.source.start <= source_start + anchor.source
            && source_start + anchor.source <= line.source.end,
        "resolved line contains the pinned offset: {:?} vs {}",
        line.source,
        source_start + anchor.source
    );
    // An edit after the anchor (inside its line) leaves its absolute line and
    // top untouched.
    let at = index.blocks()[block].range.start + anchor.source + 1;
    index.apply_edit(at..at, " tail");
    engine.sync(&index, 60.0, Reveal::NONE);
    let after_tail = engine.resolve_anchor(anchor).unwrap();
    assert_eq!(after_tail.line, after.line);
    assert_eq!(after_tail.y, after.y);
}

/// F-AR-006: non-finite metrics are out of contract; the engine stays exact
/// (`inf`) while `Layout` differences tops into `NaN`. Pinned, not a promise.
#[test]
fn non_finite_line_heights_are_out_of_contract() {
    let metrics = MockMetrics::monospace().with_line_height(f32::INFINITY);
    let index = index("one\n\ntwo *em*\n\nthree\n");
    let engine = LayoutEngine::new(&index, 100.0, metrics);
    let oracle = Layout::build_with_metrics(&index, 100.0, metrics);
    assert!(engine.total_height().is_infinite());
    assert!(oracle.total_height().is_nan());
    // The engine still answers queries without panicking.
    assert_eq!(engine.layout().line_at_y(0.0), Some(0));
    assert!(engine.layout().viewport(0.0, 100.0).lines.start == 0);
}

/// The retained-memory accounting describes the slots it is computed from:
/// nonzero, growing with the document, and covering the prefix arrays.
#[test]
fn memory_stats_account_for_the_retained_slots() {
    let small = index("one\n\ntwo\n");
    let large_text = "# heading\n\nparagraph with *emphasis* and `code`\n\n".repeat(50);
    let large = index(&large_text);
    let small_engine = LayoutEngine::new(&small, 80.0, MockMetrics::monospace());
    let large_engine = LayoutEngine::new(&large, 80.0, MockMetrics::monospace());
    let small_memory = small_engine.memory_stats();
    let large_memory = large_engine.memory_stats();

    assert!(small_memory.total() > 0);
    assert!(
        large_memory.total() > 4 * small_memory.total(),
        "large {} vs small {}",
        large_memory.total(),
        small_memory.total()
    );
    // One prefix entry per block plus the sentinel, in both arrays.
    assert!(large_memory.line_starts >= (large_engine.block_count() + 1) * 8);
    assert!(large_memory.display_starts >= (large_engine.block_count() + 1) * 8);
    // Every slot retains its source text and display map.
    assert!(large_memory.slot_text > 0);
    assert!(large_memory.slot_map_source > 0);
    assert!(large_memory.slot_map_entries > 0);
    assert!(large_memory.slot_lines > 0);
    assert_eq!(large_memory.slot_atoms, 0, "no hit test warmed the atoms");

    // A widget entry's boxed payload is part of the aggregate, not dropped.
    let with_widget = index("before ![alt](pic.png) after\n");
    let widget_engine = LayoutEngine::new(&with_widget, 80.0, MockMetrics::monospace());
    let widget_memory = widget_engine.memory_stats();
    assert!(
        widget_memory.slot_map_widgets >= std::mem::size_of::<kern_core::WidgetKind>(),
        "widget payload must be accounted: {widget_memory:?}"
    );
    assert!(
        widget_memory.total() >= widget_memory.slot_map_widgets,
        "total includes the widget payload"
    );
}

// ---------------------------------------------------------------------------
// Review repros (KU-win-039 repair round)
// ---------------------------------------------------------------------------

/// F-AR-001: an edit can leave a block's content hash unchanged while its
/// source/char range moves. Every slot must still report its current range.
#[test]
fn an_edit_that_keeps_a_block_hash_still_updates_its_range() {
    let mut index = index("\n\n```\n```\n```t\n```\ne");
    let mut engine = LayoutEngine::new(&index, 1000.0, MockMetrics::monospace());
    index.apply_edit(2..2, "\n```\n");
    engine.sync(&index, 1000.0, Reveal::NONE);
    for block in 0..engine.block_count() {
        assert_eq!(
            engine.layout().block_source_range(block),
            index.block_byte_range(block),
            "block {block} source range after the edit"
        );
    }
    let mut rng = SplitMix64::new(0x39_0001);
    let oracle = Layout::build(&index, 1000.0);
    assert_view_matches(
        &engine.layout(),
        &oracle,
        &mut rng,
        "hash-stable moved block",
    );
}

/// F-AR-002 / F-TR-001: a definitions-stamp change must invalidate every slot,
/// even on a same-length edit whose changed window is narrow.
#[test]
fn a_definition_stamp_change_rebuilds_every_slot() {
    let mut index = index("[foo]: /url\n\nplain text\n\nsee [foo] here\n\nmore\n");
    let mut engine = LayoutEngine::new(&index, 200.0, MockMetrics::monospace());
    let count = engine.block_count();
    // Same length: no char and no byte delta, so nothing shifts.
    index.apply_edit(0..6, "[boo]:");
    let stats = engine.sync(&index, 200.0, Reveal::NONE);
    assert!(stats.definitions_changed, "{stats:?}");
    assert_eq!(stats.blocks_rebuilt, count, "{stats:?}");
    assert_eq!(stats.blocks_reused, 0, "{stats:?}");
    let mut rng = SplitMix64::new(0x39_0002);
    let oracle = Layout::build(&index, 200.0);
    assert_view_matches(
        &engine.layout(),
        &oracle,
        &mut rng,
        "definition label rename",
    );
    // The repair is complete: an idle sync is a no-op, it does not hide it.
    let idle = engine.sync(&index, 200.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

/// F-VF-001: one edit can reparse a distant block while the block count and
/// positional ids stay aligned (the block index documents id retention). Every
/// slot outside the edit envelope must still be audited: a changed content
/// hash forces a rebuild, and the repair is complete after one sync.
#[test]
fn a_distant_block_reparsed_by_one_edit_is_rebuilt() {
    let mut index = index("``\n```\n```\n```\n");
    let mut engine = LayoutEngine::new(&index, 24.0, MockMetrics::monospace());
    index.apply_edit(1..1, "\n```\n");
    let stats = engine.sync(&index, 24.0, Reveal::NONE);
    assert!(stats.blocks_rebuilt >= 1, "{stats:?}");
    let mut rng = SplitMix64::new(0x39_0003);
    let oracle = Layout::build(&index, 24.0);
    assert_view_matches(&engine.layout(), &oracle, &mut rng, "distant reparse");
    // An idle sync is empty: the one sync repaired everything.
    let idle = engine.sync(&index, 24.0, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

/// F-VF-004 (verifier fuzz seed 2452): an edit batch can reparse a block while
/// a middle-map candidate's char range aligns but its byte shift does not. A
/// delta-derived source range must never be retained when the rope disagrees
/// (the general path is release-verified), and the view must equal a fresh
/// layout after every sync.
#[test]
fn f_vf_004_seed_2452_matches_a_fresh_layout() {
    let document = "[a]: /u \"title\"\na\r\nb\r\na\r\nb\r\n[multi\nline]: /m\na\r\nb\r\n\n```\ncode\n```\n```\ncode\n```\ntrailing   \nword trailing   ![image](pic.png) # heading \n[a]: /u \"title\"\nuse [a] and [missing] \nplain text `code` combining é - item é中🙂 \n";
    let mut index = index(document);
    let metrics = MockMetrics::monospace();
    let mut width = 300.0f32;
    let mut engine = LayoutEngine::new(&index, width, metrics);
    let mut rng = SplitMix64::new(0x39_0004);
    let mut check = |index: &BlockIndex,
                     engine: &LayoutEngine<MockMetrics>,
                     width: f32,
                     reveal: Reveal,
                     context: &str| {
        let oracle = Layout::build_with_metrics_and_reveal(index, width, metrics, reveal);
        assert_view_matches(&engine.layout(), &oracle, &mut rng, context);
    };

    index.apply_edit(62..65, "");
    engine.sync(&index, width, Reveal::NONE);
    check(&index, &engine, width, Reveal::NONE, "step 0");

    index.apply_edit(112..112, "[b]: /v\n");
    engine.sync(&index, width, Reveal::NONE);
    check(&index, &engine, width, Reveal::NONE, "step 1");

    index.apply_edit(36..36, "\n");
    engine.sync(&index, width, Reveal::caret(67));
    check(&index, &engine, width, Reveal::caret(67), "step 2");

    index.apply_edit(44..45, "#");
    engine.sync(&index, width, Reveal::caret(133));
    check(&index, &engine, width, Reveal::caret(133), "step 3");

    index.apply_edit(24..24, " ");
    width = 97.0;
    engine.sync(&index, width, Reveal::caret(65));
    check(&index, &engine, width, Reveal::caret(65), "step 4");

    index.apply_edit(41..43, "]: ");
    engine.sync(&index, width, Reveal::caret(194));
    check(&index, &engine, width, Reveal::caret(194), "step 5");

    index.apply_edit(116..116, " ");
    engine.sync(&index, width, Reveal::caret(8));
    check(&index, &engine, width, Reveal::caret(8), "step 6");

    index.apply_edit(69..69, "\n");
    width = 300.0;
    engine.sync(&index, width, Reveal::NONE);
    check(
        &index,
        &engine,
        width,
        Reveal::NONE,
        "step 7 (the failing sync)",
    );

    // The sync repaired everything: an idle re-sync is empty.
    let idle = engine.sync(&index, width, Reveal::NONE);
    assert!(idle.is_empty(), "{idle:?}");
}

// ---------------------------------------------------------------------------
// KU-win-050: lazy suffix range shifts + Fenwick line/display prefix indexes
// ---------------------------------------------------------------------------

/// A single-character edit at the start or middle of a large document updates
/// only its reparse window: the suffix keeps its rebuild generations, its
/// source queries include the lazy shift, and the view matches a fresh layout.
#[test]
fn typing_edits_do_not_touch_the_suffix_in_a_large_document() {
    let document = "# heading\n\npara one\n\n> quote *em*\n\n- item one\n- item two\n\nlast para\n"
        .repeat(1200);
    let mut index = index(&document);
    let metrics = MockMetrics::monospace();
    let mut engine = LayoutEngine::new(&index, 100.0, metrics);
    let count = engine.block_count();
    assert!(count > 5_000, "{count} blocks");
    let mut rng = SplitMix64::new(50);
    let mut generations: Vec<u64> = (0..count)
        .map(|block| engine.block_generation(block).unwrap())
        .collect();

    // Insert at the document start, in the middle, and at the end; after each
    // edit call sync at the new caret, then move the caret once (reveal-only)
    // and confirm both stay bounded and leave the suffix untouched.
    for (edit_at, context) in [
        (0usize, "start insert"),
        (index.blocks()[count / 2].range.start + 2, "middle insert"),
        (index.text_buffer().len_chars() - 1, "near-end insert"),
    ] {
        let before = index.blocks().len();
        index.apply_edit(edit_at..edit_at, "x");
        let caret_byte = index.text_buffer().char_to_byte(edit_at + 1);
        let stats = engine.sync(&index, 100.0, Reveal::caret(caret_byte));
        let window = stats
            .bounded_window
            .clone()
            .expect("single-char edit takes the bounded path");
        assert!(
            window.len() <= 64,
            "{context}: window {window:?} in {before} blocks: {stats:?}"
        );
        assert!(
            stats.blocks_rebuilt <= 64 && stats.blocks_inserted == 0 && stats.blocks_removed == 0,
            "{context}: {stats:?}"
        );
        assert_eq!(engine.block_count(), before, "{context}");
        // Every suffix slot kept its rebuild generation: the lazy shift tree
        // updated no trailing slot. Allow the window plus its caret/reveal
        // expansion only.
        let mut point_fixed = 0usize;
        for (block, generation) in generations.iter_mut().enumerate() {
            let now = engine.block_generation(block).unwrap();
            if now == *generation {
                continue;
            }
            if !window.contains(&block) {
                // The only edits outside the window are point fixes for the
                // previously revealed caret block in the untouched prefix.
                assert!(
                    block < window.start,
                    "{context}: suffix block {block} was rebuilt outside {window:?}"
                );
                point_fixed += 1;
            }
            *generation = now;
        }
        assert!(point_fixed <= 2, "{context}: {point_fixed} point fixes");
        assert!(
            stats.blocks_rebuilt <= window.len() + point_fixed,
            "{context}: rebuilt count {} exceeds window {} plus {point_fixed} point fixes",
            stats.blocks_rebuilt,
            window.len()
        );
        generations = (0..engine.block_count())
            .map(|block| engine.block_generation(block).unwrap())
            .collect();

        // Even with a lazy shift present, the source query and full view
        // match a fresh layout (built with the same reveal).
        let oracle = Layout::build_with_metrics_and_reveal(
            &index,
            100.0,
            metrics,
            Reveal::caret(caret_byte),
        );
        assert_view_matches(
            &engine.layout(),
            &oracle,
            &mut rng,
            &format!("large {context}"),
        );

        let move_to = (edit_at + 5).min(index.text_buffer().len_chars());
        let move_byte = index.text_buffer().char_to_byte(move_to);
        let reveal_stats = engine.sync(&index, 100.0, Reveal::caret(move_byte));
        let reveal_window = reveal_stats
            .bounded_window
            .clone()
            .expect("caret move takes the reveal-only path");
        assert!(
            reveal_window.len() <= 5,
            "{context}: reveal window {reveal_window:?}: {reveal_stats:?}"
        );
        let oracle =
            Layout::build_with_metrics_and_reveal(&index, 100.0, metrics, Reveal::caret(move_byte));
        assert_view_matches(
            &engine.layout(),
            &oracle,
            &mut rng,
            &format!("large {context} after caret move"),
        );
        // Backspace the inserted character: the lazy shifts must reverse
        // exactly and the layout round-trips.
        let inserted_end = (edit_at + 1).min(index.text_buffer().len_chars());
        index.apply_edit(edit_at..inserted_end, "");
        let back_byte = index.text_buffer().char_to_byte(edit_at);
        let stats = engine.sync(&index, 100.0, Reveal::caret(back_byte));
        assert!(
            stats.blocks_rebuilt <= 64 && stats.blocks_inserted == 0,
            "{context} backspace: {stats:?}"
        );
        let oracle =
            Layout::build_with_metrics_and_reveal(&index, 100.0, metrics, Reveal::caret(back_byte));
        assert_view_matches(
            &engine.layout(),
            &oracle,
            &mut rng,
            &format!("large {context} after backspace"),
        );
    }
}

/// Structural edits after lazy shifts (and alternating same-count edits)
/// materialize the shifts; line/display lookups stay identical to a fresh
/// layout and to a direct prefix-array rebuild at every line boundary.
#[test]
fn line_and_display_lookups_match_a_rebuilt_prefix_after_edits() {
    let mut rng = SplitMix64::new(0x5050);
    let mut document = String::new();
    for _ in 0..60 {
        document.push_str(&generate(&mut rng, 6));
        document.push('\n');
    }
    let mut index = index(&document);
    let metrics = MockMetrics::monospace();
    let mut engine = LayoutEngine::new(&index, 46.0, metrics);

    for step in 0..45 {
        let len = index.text_buffer().len_chars();
        let block_count = index.blocks().len().max(1);
        let block = &index.blocks()[step % block_count];
        let middle = block.range.start + (block.range.end - block.range.start) / 2;
        match step % 6 {
            0 => {
                // Same-count single-character insertion.
                index.apply_edit(middle..middle, "x");
            }
            1 => {
                // Same-count insertion of a multibyte character: char delta 1,
                // byte delta 2.
                index.apply_edit(middle..middle, "é");
            }
            2 => {
                // Length-preserving replacement.
                let end = (middle + 1).min(block.range.end).max(middle);
                if end > middle {
                    index.apply_edit(middle..end, "Z");
                } else {
                    index.apply_edit(middle..middle, "W");
                }
            }
            3 => {
                // Structural split: forces materialization of lazy shifts.
                index.apply_edit(middle..middle, "\n\n");
            }
            4 => {
                // Delete a byte range (may collapse blocks).
                let end = (middle + 3).min(block.range.end).max(middle + 1).min(len);
                if end > middle {
                    index.apply_edit(middle..end, "");
                }
            }
            _ => {
                index.apply_edit(0..0, "");
            }
        }
        let reveal = if step % 2 == 0 {
            let at = middle.min(index.text_buffer().len_chars());
            Reveal::caret(index.text_buffer().char_to_byte(at))
        } else {
            Reveal::NONE
        };
        engine.sync(&index, 46.0, reveal);
        let oracle = Layout::build_with_metrics_and_reveal(&index, 46.0, metrics, reveal);
        assert_view_matches(
            &engine.layout(),
            &oracle,
            &mut rng,
            &format!("mixed edit step {step}"),
        );
        let view = engine.layout();
        // Every line boundary resolves to the same line through both the
        // display and source lookups, for both affinities.
        for (line, box_) in oracle.lines().iter().enumerate() {
            assert_eq!(
                view.line_at_display_with(box_.display.start, Affinity::Before),
                oracle.line_at_display_with(box_.display.start, Affinity::Before),
                "step {step} line {line} display start before"
            );
            assert_eq!(
                view.line_at_display_with(box_.display.end, Affinity::After),
                oracle.line_at_display_with(box_.display.end, Affinity::After),
                "step {step} line {line} display end after"
            );
            assert_eq!(
                view.line_at_source(box_.source.start),
                oracle.line_at_source(box_.source.start),
                "step {step} line {line} source start"
            );
            assert_eq!(
                view.display_at_source(box_.source.start),
                oracle.display_at_source(box_.source.start),
                "step {step} line {line} source display offset"
            );
            let _ = line;
        }
        for block in 0..oracle.block_count() {
            assert_eq!(
                view.block(block).unwrap().lines,
                oracle.blocks()[block].lines,
                "step {step} block {block} line index range"
            );
            assert_eq!(
                view.block(block).unwrap().display,
                oracle.blocks()[block].display,
                "step {step} block {block} display range"
            );
        }
    }
}
