//! Layout benchmark: build time on the 3.8 MB fixture plus hit-test
//! microbenchmarks.
//!
//! Run with `cargo run --release -p kern-layout --bin layout-bench
//! [fixture-path]`. The fixture defaults to
//! `test-fixtures/native-editor-benchmark.md` of this repository. Every number
//! is the p50 of [`RUNS`] runs; the raw samples are printed too so the report
//! can quote them without re-running.

use std::fs;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use kern_core::BlockIndex;
use kern_layout::{Layout, MockMetrics, Point};

/// Fixed wrap width for the build benchmark.
const WIDTH: f32 = 960.0;
/// Runs per measurement (p50 over these).
const RUNS: usize = 5;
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
    println!(
        "layout-build p50 {:9.3} ms  runs {:?}",
        p50(&mut build_samples),
        build_samples
    );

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
}
