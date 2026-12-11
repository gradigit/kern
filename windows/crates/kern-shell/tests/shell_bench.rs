//! End-to-end check of the `shell-bench` binary: the machine-readable report
//! carries the fixture identity, the environment and one stats block per row.
//!
//! The binary is run on a small synthetic fixture so the test stays fast; the
//! measured numbers themselves are not asserted (they are machine noise), only
//! their shape and ordering.

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use common::scratch;
use serde_json::Value;

/// Path of the built `shell-bench` binary (set by Cargo for integration tests).
const SHELL_BENCH: &str = env!("CARGO_BIN_EXE_shell-bench");

/// Distinguishes fixture files written by tests running in parallel in one
/// process: a pid alone is shared by every test in the binary, so one test's
/// write truncated the fixture a sibling's subprocess was reading.
static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

/// The four rows the brief requires.
const ROWS: [&str; 4] = [
    "open_to_first_layout_ms",
    "command_mix_ms",
    "find_query_ms",
    "decoration_sweep_ms",
];

/// A small Markdown fixture with headings, emphasis, a link and a table, so
/// every row touches more than plain text.
fn fixture() -> std::path::PathBuf {
    let path = scratch(&format!(
        "shell-bench-fixture-{}-{}.md",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    let text = "\
# Title

Some **strong** and *emphasis* and `code`.

- item one
- item two

[link](https://example.com) and more words to search.

the quick brown fox jumps over it.

| a | b |
|---|---|
| 1 | 2 |

> a quote

```rust
fn main() {}
```
"
    .repeat(4);
    std::fs::write(&path, text).expect("write fixture");
    path
}

/// Run the binary with `args` and return (success, stdout, stderr).
fn run(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(SHELL_BENCH)
        .args(args)
        .output()
        .expect("run shell-bench");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Assert one stats block is finite and ordered, and measured something.
fn assert_stats(name: &str, stats: &Value) {
    let number = |field: &str| -> f64 {
        stats[field]
            .as_f64()
            .unwrap_or_else(|| panic!("{name}.{field} is a number: {stats}"))
    };
    assert_eq!(stats["n"], 3, "{name}: three measured runs");
    let (p50, p95, p99, max) = (number("p50"), number("p95"), number("p99"), number("max"));
    for field in ["min", "max", "p50", "p95", "p99", "mean", "sd"] {
        assert!(number(field).is_finite(), "{name}.{field} is finite");
    }
    assert!(
        p50 <= p95 && p95 <= p99 && p99 <= max,
        "{name}: ordered: {stats}"
    );
    // A row function stuck at zero would satisfy every shape assertion above.
    assert!(
        p50 > 0.0,
        "{name}: the row measured a non-zero time: {stats}"
    );
    assert!(
        number("cv_pct").is_finite(),
        "{name}: three runs estimate a CV: {stats}"
    );
}

#[test]
fn json_report_carries_fixture_environment_and_rows() {
    let fixture = fixture();
    let fixture_arg = fixture.display().to_string();
    let (ok, stdout, stderr) = run(&[
        "--fixture",
        &fixture_arg,
        "--runs",
        "3",
        "--warmup",
        "1",
        "--json",
    ]);
    let report: Value = serde_json::from_str(&stdout).expect("stdout is one JSON document");
    // The exit code mirrors the variance gate; a noisy tiny fixture may fail
    // it, a usage error would leave no report at all.
    assert!(
        stderr.is_empty(),
        "not a usage error, the report explains a gate failure: {stderr}"
    );
    assert_eq!(
        ok,
        report["variance_gate"]["passed"].as_bool().unwrap(),
        "the exit code mirrors the variance gate"
    );
    assert_eq!(report["tool"], "shell-bench");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["measurement_mode"], "headless-mock-metrics");
    let bytes = std::fs::metadata(&fixture).expect("fixture").len() as usize;
    assert_eq!(report["fixture"]["bytes"], bytes);
    assert_eq!(report["fixture"]["path"], fixture_arg);
    let sha = report["fixture"]["sha256"].as_str().expect("sha string");
    assert_eq!(sha.len(), 64);
    assert!(sha.chars().all(|ch| ch.is_ascii_hexdigit()));
    assert!(!report["environment"]["os"]
        .as_str()
        .unwrap_or("")
        .is_empty());
    assert!(!report["environment"]["arch"]
        .as_str()
        .unwrap_or("")
        .is_empty());
    assert_eq!(report["config"]["runs"], 3);
    // Three runs are below the packet's claim floor whatever the gate says.
    assert_eq!(report["claim_safe"], false);
    let before = report["preconditions"]["mix_bytes_before"]
        .as_u64()
        .expect("mix bytes before");
    let after = report["preconditions"]["mix_bytes_after"]
        .as_u64()
        .expect("mix bytes after");
    assert_eq!(before, after, "the command mix keeps the document size");
    assert_eq!(before as usize, bytes, "the mix ran on the fixture");
    assert!(
        report["preconditions"]["find_matches"].as_u64().unwrap() > 0,
        "the find row had matches"
    );
    for row in ROWS {
        let stats = &report["metrics"][row];
        assert!(!stats.is_null(), "missing row {row}: {stdout}");
        assert_stats(row, stats);
    }
}

#[test]
fn a_single_run_is_reported_as_unusable() {
    let fixture = fixture();
    let (ok, stdout, stderr) = run(&[
        "--fixture",
        &fixture.display().to_string(),
        "--runs",
        "1",
        "--warmup",
        "0",
        "--json",
    ]);
    assert!(!ok, "the variance gate fails a single run");
    assert!(stderr.is_empty(), "a gate failure is not a usage error");
    let report: Value = serde_json::from_str(&stdout).expect("stdout is one JSON document");
    assert_eq!(report["variance_gate"]["passed"], false);
    assert!(!report["variance_gate"]["reasons"]
        .as_array()
        .expect("reasons")
        .is_empty());
    assert_eq!(report["claim_safe"], false);
    for row in ROWS {
        assert_eq!(
            report["metrics"][row]["cv_pct"],
            Value::Null,
            "{row}: one sample has no CV, not a fake 0"
        );
    }
}

#[test]
fn table_output_names_every_row() {
    let fixture = fixture();
    let (_ok, stdout, stderr) = run(&[
        "--fixture",
        &fixture.display().to_string(),
        "--runs",
        "3",
        "--warmup",
        "1",
    ]);
    assert!(stderr.is_empty(), "no usage error: {stderr}");
    assert!(stdout.contains("== shell-bench =="));
    assert!(stdout.contains("sha256"));
    assert!(stdout.contains("variance_gate ="));
    assert!(
        stdout.contains("claim_safe = no"),
        "3 runs is below the floor"
    );
    for row in ROWS {
        assert!(stdout.contains(row), "table misses {row}:\n{stdout}");
    }
}

#[test]
fn bad_arguments_exit_with_an_error() {
    let (ok, stdout, stderr) = run(&["--nope"]);
    assert!(!ok);
    assert!(stdout.is_empty());
    assert!(stderr.contains("unknown argument"), "stderr: {stderr}");
    let fixture = fixture();
    let fixture_arg = fixture.display().to_string();
    for args in [
        vec!["--runs", "0", "--fixture", &fixture_arg],
        vec!["--runs", "10001", "--fixture", &fixture_arg],
        vec!["--warmup", "10001", "--fixture", &fixture_arg],
    ] {
        let (ok, _, stderr) = run(&args);
        assert!(!ok, "refused: {args:?}");
        assert!(stderr.contains("must be"), "stderr: {stderr}");
    }
}

#[test]
fn the_fixture_path_really_exists() {
    // A guard for the helper itself: a missing fixture would make every row
    // fail with an open error instead of a measurement.
    let fixture = fixture();
    assert!(Path::new(&fixture).is_file());
}
