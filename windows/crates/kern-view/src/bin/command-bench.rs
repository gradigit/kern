//! Command-throughput benchmark on the 3.8 MB fixture.
//!
//! Run with `cargo run --release -p kern-view --bin command-bench
//! [fixture-path]`. The fixture defaults to
//! `test-fixtures/native-editor-benchmark.md` of this repository.
//!
//! The view runs on the incremental `LayoutEngine`: a caret move or edit syncs
//! only the affected blocks instead of laying out the whole document. The
//! classes below measure that honestly, `definition-rebuilds` counts the runs
//! whose edit forced a full `DefinitionMap` rebuild, and the mixed stream is
//! the headline commands/second number.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use kern_core::BlockIndex;
use kern_view::{Command, EditorState, MockMetrics, Motion};

/// Fixed wrap width.
const WIDTH: f32 = 960.0;
/// Fixed viewport height.
const VIEWPORT: f32 = 800.0;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test-fixtures/native-editor-benchmark.md")
}

/// Median of the samples (never empty).
fn p50(samples: &mut [f64]) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).expect("finite samples"));
    samples[samples.len() / 2]
}

/// Run `command` `runs` times, returning per-run milliseconds, how many runs
/// rebuilt the layout, and how many runs had to rebuild the document's
/// definition map.
///
/// An edit always clears the index's definition cache, so for a run that
/// changed the document `cached_definitions().is_some()` afterwards means the
/// map was rebuilt during that run. Counting the state (not the empty->full
/// transition) keeps a rebuild visible when the cache was already warm.
fn measure(
    state: &mut EditorState,
    runs: usize,
    command: impl Fn(usize) -> Command,
) -> (Vec<f64>, usize, usize) {
    let mut samples = Vec::with_capacity(runs);
    let mut rebuilds = 0;
    let mut definition_rebuilds = 0;
    for run in 0..runs {
        let start = Instant::now();
        let outcome = state.apply(command(run));
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
        rebuilds += usize::from(outcome.layout_rebuilt);
        definition_rebuilds +=
            usize::from(outcome.document_changed && state.index().cached_definitions().is_some());
    }
    (samples, rebuilds, definition_rebuilds)
}

fn print_class(name: &str, mut samples: Vec<f64>, rebuilds: usize, definition_rebuilds: usize) {
    let median = p50(&mut samples);
    let min = samples.first().copied().unwrap_or(0.0);
    let max = samples.last().copied().unwrap_or(0.0);
    println!(
        "{name:<16} p50 {median:9.3} ms  min {min:9.3}  max {max:9.3}  rebuilds {rebuilds}/{}  definition-rebuilds {definition_rebuilds}",
        samples.len()
    );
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

    let start = Instant::now();
    let index = BlockIndex::new(&text);
    println!(
        "index-build      {:9.3} ms ({} blocks)",
        start.elapsed().as_secs_f64() * 1000.0,
        index.blocks().len()
    );

    // Warm up the allocator, then take the p50 of three state builds.
    let mut build_samples = Vec::new();
    for run in 0..4 {
        let index = BlockIndex::new(&text);
        let start = Instant::now();
        let state = EditorState::new(index, WIDTH, VIEWPORT, MockMetrics::monospace());
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        if run > 0 {
            build_samples.push(elapsed);
        }
        println!(
            "state-build[{run}]   {:9.3} ms ({} lines, total height {} px)",
            elapsed,
            state.layout().line_count(),
            state.layout().total_height()
        );
        drop(state);
    }
    build_samples.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    println!(
        "state-build p50  {:9.3} ms",
        build_samples[build_samples.len() / 2]
    );

    let mut state = EditorState::new(
        BlockIndex::new(&text),
        WIDTH,
        VIEWPORT,
        MockMetrics::monospace(),
    );

    // Put the caret in the middle of the document, then warm up.
    let middle = state.index().blocks().len() / 2;
    let middle_offset = state.index().block_byte_range(middle).unwrap().start;
    state.set_caret(kern_view::Caret::before(middle_offset));
    state.apply(Command::Scroll(0.0));

    let (samples, rebuilds, definition_rebuilds) = measure(&mut state, 1000, |run| {
        Command::Scroll(if run % 2 == 0 { 1.0 } else { -1.0 })
    });
    print_class("scroll", samples, rebuilds, definition_rebuilds);

    let (samples, rebuilds, definition_rebuilds) =
        measure(&mut state, 10, |_| Command::Move(Motion::Right));
    print_class("move-right", samples, rebuilds, definition_rebuilds);

    let (samples, rebuilds, definition_rebuilds) =
        measure(&mut state, 10, |_| Command::Move(Motion::Down));
    print_class("move-down", samples, rebuilds, definition_rebuilds);

    let (samples, rebuilds, definition_rebuilds) =
        measure(&mut state, 10, |_| Command::Insert("x".to_string()));
    print_class("insert", samples, rebuilds, definition_rebuilds);

    let (samples, rebuilds, definition_rebuilds) = measure(&mut state, 10, |_| Command::Backspace);
    print_class("backspace", samples, rebuilds, definition_rebuilds);

    // Charge the history with distinct steps (each scroll seals the run), then
    // measure undo.
    for _ in 0..10 {
        state.apply(Command::Insert("u".to_string()));
        state.apply(Command::Scroll(0.0));
    }
    let (samples, rebuilds, definition_rebuilds) = measure(&mut state, 10, |_| Command::Undo);
    print_class("undo", samples, rebuilds, definition_rebuilds);

    // Mixed stream: motions, edits, undo/redo and scrolls in a fixed pattern.
    let mixed: Vec<Command> = (0..30)
        .map(|run| match run % 6 {
            0 => Command::Move(Motion::Right),
            1 => Command::Move(Motion::Down),
            2 => Command::Insert("m".to_string()),
            3 => Command::Move(Motion::Up),
            4 => Command::Backspace,
            _ => Command::Scroll(40.0),
        })
        .collect();
    let start = Instant::now();
    let mut rebuilds = 0;
    for command in mixed {
        rebuilds += usize::from(state.apply(command).layout_rebuilt);
    }
    let elapsed = start.elapsed().as_secs_f64();
    let count = 30.0;
    println!(
        "mixed            {count:.0} commands in {elapsed:.3} s -> {:.3} commands/s (rebuilds {rebuilds})",
        count / elapsed
    );
}
