//! Benchmark binary for the portable Kern core.
//!
//! Resolves the repository root from `CARGO_MANIFEST_DIR` (searching ancestors
//! for the fixture, never hardcoding a path), then reports document size, rope
//! build time, Markdown parse time, and 2,000 random edits for the rope vs a
//! flat `String` vs a flat `Vec<char>`. Every timing is the best of 3 runs.
//!
//! `KERN_BENCH_FIXTURE` overrides the fixture path (absolute, or relative to
//! the repository root).

#![forbid(unsafe_code)]

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kern_core::count_events;
use kern_core::rng::SplitMix64;
use ropey::Rope;

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";
const FIXTURE_ENV: &str = "KERN_BENCH_FIXTURE";
const EDITS: usize = 2000;
const RUNS: usize = 3;
const EDIT_SEED: u64 = 0xB0FF_5EED;

/// One pre-generated edit, addressed by char offset so every buffer replays
/// exactly the same sequence.
#[derive(Debug, Clone)]
enum Edit {
    Insert { at: usize, text: String },
    Delete { at: usize, len: usize },
}

fn repo_root() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join("test-fixtures").is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            panic!(
                "could not find repo root with a test-fixtures/ directory above {}",
                start.display()
            )
        })
}

/// Fixture path: `KERN_BENCH_FIXTURE` when set (absolute or repo-relative),
/// otherwise the default benchmark fixture.
fn fixture_path(root: &Path) -> (PathBuf, String) {
    match std::env::var_os(FIXTURE_ENV) {
        Some(value) if !value.is_empty() => {
            let label = value.to_string_lossy().into_owned();
            let path = PathBuf::from(value);
            let path = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            (path, label)
        }
        _ => (root.join(FIXTURE), FIXTURE.to_string()),
    }
}

/// Best (minimum) of `RUNS` timings of `f`.
fn best_of(runs: usize, mut f: impl FnMut() -> Duration) -> Duration {
    (0..runs).map(|_| f()).min().expect("runs must be non-zero")
}

fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Generate `count` mixed insert/delete edits against a shadow document length
/// so every edit is in range for the real document too.
fn generate_edits(initial_len: usize, count: usize, seed: u64) -> Vec<Edit> {
    let mut rng = SplitMix64::new(seed);
    let mut shadow_len = initial_len;
    let mut edits = Vec::with_capacity(count);

    for _ in 0..count {
        let do_insert = shadow_len == 0 || rng.below(100) < 50;
        if do_insert {
            let at = rng.below(shadow_len + 1);
            let text_len = 1 + rng.below(8);
            let text: String = (0..text_len)
                .map(|_| {
                    if rng.below(10) == 0 {
                        ['é', '中', '🙂'][rng.below(3)]
                    } else {
                        ['a', 'b', 'c', 'x', ' ', '\n'][rng.below(6)]
                    }
                })
                .collect();
            shadow_len += text.chars().count();
            edits.push(Edit::Insert { at, text });
        } else {
            let at = rng.below(shadow_len);
            let len = 1 + rng.below((shadow_len - at).min(8));
            shadow_len -= len;
            edits.push(Edit::Delete { at, len });
        }
    }
    edits
}

fn apply_rope(rope: &mut Rope, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text } => rope.insert(*at, text),
            Edit::Delete { at, len } => {
                rope.remove(*at..*at + *len);
            }
        }
    }
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Flat `String` edits. Each op pays a linear UTF-8 char->byte boundary scan on
/// top of the O(n) memmove - that cost is part of this buffer's design.
fn apply_string(text: &mut String, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text: inserted } => {
                let byte = char_to_byte(text, *at);
                text.insert_str(byte, inserted);
            }
            Edit::Delete { at, len } => {
                let start = char_to_byte(text, *at);
                let end = char_to_byte(text, *at + *len);
                text.replace_range(start..end, "");
            }
        }
    }
}

/// Flat `Vec<char>` edits: O(1) indexing, O(n) memmove. This isolates the
/// structural cost of a contiguous buffer without the UTF-8 boundary scan.
fn apply_vec_char(chars: &mut Vec<char>, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text } => {
                let at = (*at).min(chars.len());
                chars.splice(at..at, text.chars());
            }
            Edit::Delete { at, len } => {
                let start = (*at).min(chars.len());
                let end = (*at + *len).min(chars.len()).max(start);
                chars.drain(start..end);
            }
        }
    }
}

fn main() {
    let root = repo_root();
    let (fixture, fixture_label) = fixture_path(&root);
    let text = std::fs::read_to_string(&fixture)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", fixture.display()));

    let doc_bytes = text.len();
    let doc_chars = text.chars().count();
    let doc_lines = text.matches('\n').count() + 1;

    // --- rope build -------------------------------------------------------
    let rope_build = best_of(RUNS, || {
        let started = Instant::now();
        let rope = Rope::from_str(black_box(&text));
        black_box(&rope);
        started.elapsed()
    });

    // --- Markdown parse ---------------------------------------------------
    let parse = best_of(RUNS, || {
        let started = Instant::now();
        let events = count_events(black_box(&text));
        black_box(events);
        started.elapsed()
    });
    let parse_events = count_events(&text);

    // --- 2,000 random edits ----------------------------------------------
    let edits = generate_edits(doc_chars, EDITS, EDIT_SEED);

    let rope_edits = best_of(RUNS, || {
        let mut rope = Rope::from_str(&text);
        let started = Instant::now();
        apply_rope(&mut rope, &edits);
        black_box(&rope);
        started.elapsed()
    });

    let string_edits = best_of(RUNS, || {
        let mut flat = text.clone();
        let started = Instant::now();
        apply_string(&mut flat, &edits);
        black_box(&flat);
        started.elapsed()
    });

    let vec_char_edits = best_of(RUNS, || {
        let mut flat: Vec<char> = text.chars().collect();
        let started = Instant::now();
        apply_vec_char(&mut flat, &edits);
        black_box(&flat);
        started.elapsed()
    });

    // Prove every buffer replayed the identical edit sequence to the same text.
    let mut rope = Rope::from_str(&text);
    apply_rope(&mut rope, &edits);
    let mut flat_string = text.clone();
    apply_string(&mut flat_string, &edits);
    let mut flat_chars: Vec<char> = text.chars().collect();
    apply_vec_char(&mut flat_chars, &edits);
    let rope_text = rope.to_string();
    let equivalent = rope_text == flat_string
        && rope_text.chars().eq(flat_chars.iter().copied())
        && rope.len_chars() == flat_chars.len();

    // --- stable, greppable output -----------------------------------------
    println!("== kern-bench ==");
    println!("fixture = {fixture_label}");
    println!("doc_bytes = {doc_bytes}");
    println!("doc_chars = {doc_chars}");
    println!("doc_lines = {doc_lines}");
    println!("rope_build_ms = {:.3}", millis(rope_build));
    println!("parse_events = {parse_events}");
    println!("parse_ms = {:.3}", millis(parse));
    println!("edit_ops = {EDITS}");
    println!("edit_rope_ms = {:.3}", millis(rope_edits));
    // Includes the UTF-8 char->byte boundary scan a flat String must do.
    println!(
        "edit_flat_string_incl_utf8_index_ms = {:.3}",
        millis(string_edits)
    );
    // Structural comparison: O(1) indexing + O(n) memmove, no UTF-8 scan.
    println!("edit_flat_vec_char_ms = {:.3}", millis(vec_char_edits));
    println!(
        "edit_speedup_rope_vs_flat_string = {:.1}x",
        millis(string_edits) / millis(rope_edits)
    );
    println!(
        "edit_speedup_rope_vs_vec_char = {:.1}x",
        millis(vec_char_edits) / millis(rope_edits)
    );
    println!(
        "edit_equivalence = {}",
        if equivalent { "ok" } else { "MISMATCH" }
    );

    if !equivalent {
        std::process::exit(1);
    }
}
