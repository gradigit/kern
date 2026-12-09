//! Layout benchmark: build time on the 3.8 MB fixture, hit-test
//! microbenchmarks, and incremental sync against a full build.
//!
//! Run with `cargo run --release -p kern-layout --bin layout-bench
//! [fixture-path]`. The fixture defaults to
//! `test-fixtures/native-editor-benchmark.md` of this repository. Every number
//! is the p50 of its runs; the raw samples are printed too so the report can
//! quote them without re-running. The one-block sync is gated at
//! [`REQUIRED_SPEEDUP`] against a full build: the process exits non-zero when
//! it is not met.

use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use kern_core::{BlockIndex, BlockKind, Reveal};
use kern_layout::{Layout, LayoutEngine, MockMetrics, Point, SyncStats};

/// Fixed wrap width for the layout benchmarks.
const WIDTH: f32 = 960.0;
/// Runs per layout measurement (p50 over these).
const RUNS: usize = 5;
/// Runs per sync measurement (p50 over these).
const SYNC_RUNS: usize = 5;
/// Blocks edited before a multi-block sync.
const MULTI_BLOCKS: usize = 16;
/// The one-block sync must beat a full build by this factor.
const REQUIRED_SPEEDUP: f64 = 20.0;
/// Hit tests per run.
const HIT_TESTS: usize = 20_000;
/// Index builds per run (the index is not what this unit measures, but the
/// number is useful context for the build time).
const INDEX_RUNS: usize = 3;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test-fixtures/native-editor-benchmark.md")
}

/// Median of the samples (they are never empty).
fn p50(samples: &mut [f64]) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).expect("finite samples"));
    samples[samples.len() / 2]
}

/// Whether a block has no block-level decoration claims (no container
/// prefix, no leaf marker, no intersecting definition span). Mirrors the
/// engine's own test; such a block is laid out from the retained definitions
/// map without going through the block-claim overlay.
fn claim_free(index: &BlockIndex, block: usize) -> bool {
    let range = index.block_byte_range(block).unwrap();
    let block = &index.blocks()[block];
    block.container_path().is_empty()
        && !matches!(
            block.leaf,
            BlockKind::AtxHeading(_)
                | BlockKind::SetextHeading(_)
                | BlockKind::FencedCode
                | BlockKind::Table
                | BlockKind::ThematicBreak
        )
        && !index
            .definitions()
            .spans()
            .iter()
            .any(|span| span.start < range.end && span.end > range.start)
}

/// First block at or after `wanted` (wrapping) that is claim-free
/// (`plain`) or has claims (`!plain`) and is long enough to be non-trivial.
fn find_block_near(index: &BlockIndex, wanted: usize, plain: bool) -> usize {
    let blocks = index.blocks();
    (wanted..blocks.len())
        .chain(0..wanted)
        .find(|&block| claim_free(index, block) == plain && blocks[block].range.len() > 8)
        .unwrap_or(wanted.min(blocks.len().saturating_sub(1)))
}

/// [`find_block_near`] from the middle of the document.
fn find_block(index: &BlockIndex, plain: bool) -> usize {
    find_block_near(index, index.blocks().len() / 2, plain)
}

/// Time [`SYNC_RUNS`] syncs of the same edit applied to a clone of `index`,
/// restoring the engine between runs (the restore is untimed). Returns the
/// p50 and the last run's stats.
fn sync_runs(
    engine: &mut LayoutEngine<MockMetrics>,
    index: &BlockIndex,
    mut edit: impl FnMut(&mut BlockIndex),
) -> (f64, SyncStats) {
    let mut samples = Vec::with_capacity(SYNC_RUNS);
    let mut last = SyncStats::default();
    for _ in 0..SYNC_RUNS {
        let mut edited = index.clone();
        edit(&mut edited);
        let start = Instant::now();
        last = engine.sync(&edited, WIDTH, Reveal::NONE);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
        engine.sync(index, WIDTH, Reveal::NONE);
    }
    (p50(&mut samples), last)
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(fixture_path);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read fixture {}: {err}", path.display()));
    println!(
        "fixture: {} ({} bytes, {} chars)",
        path.display(),
        text.len(),
        text.chars().count()
    );

    let mut index_samples = Vec::new();
    for _ in 0..INDEX_RUNS {
        let start = Instant::now();
        let index = BlockIndex::new(&text);
        index_samples.push(start.elapsed().as_secs_f64() * 1000.0);
        black_box(index);
    }
    println!(
        "index-build  p50 {:9.3} ms  runs {:?}",
        p50(&mut index_samples),
        index_samples
    );

    let index = BlockIndex::new(&text);

    // Warm up (the inline cache inside one build is cold every time; this
    // warms allocators and the branch predictors).
    let warm = Layout::build(&index, WIDTH);
    println!(
        "document: {} blocks, {} lines, total height {} px",
        warm.block_count(),
        warm.line_count(),
        warm.total_height()
    );
    drop(warm);

    let mut build_samples = Vec::new();
    for _ in 0..RUNS {
        let start = Instant::now();
        let layout = Layout::build(&index, WIDTH);
        build_samples.push(start.elapsed().as_secs_f64() * 1000.0);
        black_box(&layout);
    }
    let build_p50 = p50(&mut build_samples);
    println!("layout-build p50 {build_p50:9.3} ms  runs {build_samples:?}");

    let layout = Layout::build_with_metrics(&index, WIDTH, MockMetrics::monospace());
    let block_count = index.blocks().len();
    let line_count = layout.line_count().max(1);

    let mut caret_samples = Vec::new();
    for _ in 0..RUNS {
        let start = Instant::now();
        for i in 0..HIT_TESTS {
            let block = &index.blocks()[i % block_count];
            let start_byte = index.text_buffer().char_to_byte(block.range.start);
            let len = index.text_buffer().char_to_byte(block.range.end) - start_byte;
            let offset = start_byte + (i * 37) % len.max(1);
            black_box(layout.caret_rect(offset));
        }
        caret_samples.push(start.elapsed().as_secs_f64() * 1e9 / HIT_TESTS as f64);
    }
    println!(
        "caret-rect   p50 {:9.1} ns/op  runs {:?}",
        p50(&mut caret_samples),
        caret_samples
    );

    let mut point_samples = Vec::new();
    for _ in 0..RUNS {
        let start = Instant::now();
        for i in 0..HIT_TESTS {
            let x = (i % 160) as f32 * (WIDTH / 160.0);
            let y = layout.summary().y_for_line(i % line_count) + 3.0;
            black_box(layout.offset_at_point(Point::new(x, y)));
        }
        point_samples.push(start.elapsed().as_secs_f64() * 1e9 / HIT_TESTS as f64);
    }
    println!(
        "point-offset p50 {:9.1} ns/op  runs {:?}",
        p50(&mut point_samples),
        point_samples
    );

    // --- Incremental sync -------------------------------------------------
    // The engine starts from the exact full layout of `index`; every run
    // applies the same edit set to a clone, times one sync, then restores the
    // engine (untimed) so the next run starts from the same state. Index
    // edits and clones are outside the timed region: this measures layout.
    let metrics = MockMetrics::monospace();
    let mut engine = LayoutEngine::new(&index, WIDTH, metrics);
    let fast_path_blocks = (0..index.blocks().len())
        .filter(|&block| claim_free(&index, block))
        .count();
    println!(
        "engine-init: {} blocks, {} lines, total height {} px, definitions stamp {:#x}, {fast_path_blocks} blocks take the retained-definitions path",
        engine.block_count(),
        engine.line_count(),
        engine.total_height(),
        engine.definitions_stamp(),
    );

    let plain = find_block(&index, true);
    println!(
        "one-block target: block {plain} ({} chars)",
        index.blocks()[plain].range.len()
    );
    let (plain_p50, plain_stats) = sync_runs(&mut engine, &index, |edited| {
        let block = &edited.blocks()[plain];
        let at = block.range.start + (block.range.end - block.range.start) / 2;
        edited.apply_edit(at..at, "x");
    });

    let marker = find_block(&index, false);
    let (marker_p50, marker_stats) = sync_runs(&mut engine, &index, |edited| {
        let block = &edited.blocks()[marker];
        let at = block.range.start + (block.range.end - block.range.start) / 2;
        edited.apply_edit(at..at, "x");
    });

    let stride = (index.blocks().len() / (MULTI_BLOCKS + 1)).max(1);
    let mut multi_targets: Vec<usize> = (0..MULTI_BLOCKS)
        .map(|k| find_block_near(&index, (k * stride + 1).min(index.blocks().len() - 1), true))
        .collect();
    multi_targets.sort_unstable();
    multi_targets.dedup();
    let (multi_p50, multi_stats) = sync_runs(&mut engine, &index, |edited| {
        for &target in &multi_targets {
            let block = &edited.blocks()[target];
            let at = block.range.start + (block.range.end - block.range.start) / 2;
            edited.apply_edit(at..at, "y");
        }
    });

    let mut idle_samples = Vec::new();
    for _ in 0..SYNC_RUNS {
        let start = Instant::now();
        let stats = engine.sync(&index, WIDTH, Reveal::NONE);
        idle_samples.push(start.elapsed().as_secs_f64() * 1000.0);
        black_box(&stats);
    }

    println!(
        "sync-1-block-plain  p50 {plain_p50:9.3} ms  rebuilt {} reused {} lines -{} +{}",
        plain_stats.blocks_rebuilt,
        plain_stats.blocks_reused,
        plain_stats.lines_removed,
        plain_stats.lines_inserted
    );
    println!(
        "sync-1-block-marker p50 {marker_p50:9.3} ms  rebuilt {} reused {} lines -{} +{}",
        marker_stats.blocks_rebuilt,
        marker_stats.blocks_reused,
        marker_stats.lines_removed,
        marker_stats.lines_inserted
    );
    println!(
        "sync-{MULTI_BLOCKS}-block       p50 {multi_p50:9.3} ms  rebuilt {} reused {} lines -{} +{}",
        multi_stats.blocks_rebuilt,
        multi_stats.blocks_reused,
        multi_stats.lines_removed,
        multi_stats.lines_inserted
    );
    println!(
        "sync-idle           p50 {:9.3} ms  runs {:?}",
        p50(&mut idle_samples),
        idle_samples
    );

    let speedup = build_p50 / plain_p50;
    println!(
        "speedup-1-block: {speedup:.1}x  (required {REQUIRED_SPEEDUP:.0}x)  full build {build_p50:.3} ms / sync {plain_p50:.3} ms"
    );
    if speedup < REQUIRED_SPEEDUP {
        eprintln!(
            "FAIL: one-block sync is only {speedup:.1}x faster than a full build, required {REQUIRED_SPEEDUP:.0}x"
        );
        std::process::exit(1);
    }
}
