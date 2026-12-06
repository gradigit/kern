//! Regression test: line queries on the 3.8 MB fixture stay O(log n).
//!
//! 100 edit+line-query cycles must stay far below the 8 ms keystroke budget.
//! The measured time is printed (`cargo test -- --nocapture`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kern_core::rng::SplitMix64;
use kern_core::TextBuffer;

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

#[test]
fn line_queries_on_fixture_stay_within_budget() {
    let text = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let mut buffer = TextBuffer::from(text.as_str());
    let mut rng = SplitMix64::new(0xF17E_5EED);

    let started = Instant::now();
    for _ in 0..100 {
        let len = buffer.len_chars();
        let at = rng.below(len + 1);
        buffer.insert(at, "x\n");
        let line = buffer.char_to_line(at);
        let _ = buffer.line_to_char(line);
        let _ = buffer.line(line);
        let _ = buffer.line_range(line);
        let _ = buffer.remove(at..at + 2);
    }
    let elapsed = started.elapsed();

    eprintln!(
        "100 edit+line-query cycles on {} chars: {:?} ({:?} per cycle)",
        buffer.len_chars(),
        elapsed,
        elapsed / 100
    );
    assert!(
        elapsed < Duration::from_millis(8),
        "100 edit+line-query cycles took {elapsed:?}, over the 8 ms budget"
    );
}
