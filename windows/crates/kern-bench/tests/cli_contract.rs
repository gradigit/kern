//! Integration tests for the binary's contract: exit codes, JSON output
//! combined with `--baseline` / `--save-baseline`, and broken-pipe handling.
//!
//! Runs use the small stress fixture so each invocation stays fast. The
//! variance gate is a timing measurement, so the heavy tests take a shared
//! lock and never run two benchmarks concurrently.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn bench() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kern-bench"));
    command.env("KERN_BENCH_FIXTURE", "test-fixtures/stress-test.md");
    command
}

fn unique_path(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "kern-bench-{label}-{}-{nanos}.json",
        std::process::id()
    ))
}

#[test]
fn exit_2_on_usage_errors() {
    let cases: &[&[&str]] = &[
        &["--bogus"],
        &["--runs", "0"],
        &["--runs", "10001"],
        &["--threshold", "5"], // --threshold requires --baseline
        &["--gate-policy", "bogus"],
        &["--gate-policy"],
    ];
    for args in cases {
        let status = bench().args(*args).status().expect("spawns");
        assert_eq!(
            status.code(),
            Some(2),
            "args {args:?} must be a usage error"
        );
    }
}

#[test]
fn exit_2_on_an_unusable_baseline() {
    let _guard = serial();

    // A file that is not a report at all.
    let garbage = unique_path("garbage");
    std::fs::write(&garbage, b"not json").expect("write");
    let status = bench()
        .args(["--runs", "3", "--warmup", "0", "--baseline"])
        .arg(&garbage)
        .status()
        .expect("spawns");
    assert_eq!(status.code(), Some(2));
}

#[test]
fn exit_1_when_the_variance_gate_cannot_pass() {
    let _guard = serial();
    for runs in ["1", "2"] {
        let status = bench()
            .args(["--runs", runs, "--warmup", "0"])
            .status()
            .expect("spawns");
        assert_eq!(
            status.code(),
            Some(1),
            "--runs {runs} must fail the gate (n < 3)"
        );
    }
}

#[test]
fn exit_1_and_no_baseline_file_when_the_gate_fails() {
    let _guard = serial();
    let path = unique_path("refused");
    let status = bench()
        .args(["--runs", "1", "--warmup", "0", "--save-baseline"])
        .arg(&path)
        .status()
        .expect("spawns");
    assert_eq!(status.code(), Some(1));
    assert!(
        !path.exists(),
        "a failed-gate run must not persist a baseline"
    );
}

#[test]
fn exit_0_on_a_stable_run() {
    let _guard = serial();
    // `--max-cv 100` is a diagnostic override: this test exercises the
    // exit-code plumbing, not the claim-safe gate (which the shared machine's
    // external load can trip). The default-threshold failure behavior is
    // covered by the tests above.
    let status = bench()
        .args(["--runs", "3", "--warmup", "0", "--max-cv", "100"])
        .status()
        .expect("spawns");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn json_combines_with_save_and_compare_baseline() {
    let _guard = serial();
    let baseline = unique_path("baseline");

    let save = bench()
        .args([
            "--runs",
            "3",
            "--warmup",
            "0",
            "--max-cv",
            "100",
            "--json",
            "--save-baseline",
        ])
        .arg(&baseline)
        .output()
        .expect("spawns");
    assert_eq!(save.status.code(), Some(0));
    let saved: serde_json::Value = serde_json::from_slice(&save.stdout).expect("valid JSON");
    assert!(saved["schema_version"].is_number());
    assert_eq!(saved["variance_gate"]["policy"], "strict");
    assert_eq!(saved["variance_gate"]["passed"], true);
    assert!(baseline.exists(), "baseline file must be written");

    let compare = bench()
        .args([
            "--runs",
            "3",
            "--warmup",
            "0",
            "--max-cv",
            "100",
            "--json",
            "--baseline",
        ])
        .arg(&baseline)
        .output()
        .expect("spawns");
    assert_eq!(compare.status.code(), Some(0));
    let compared: serde_json::Value = serde_json::from_slice(&compare.stdout).expect("valid JSON");
    assert!(compared["baseline"].is_object());
    assert_eq!(compared["baseline"]["passed"], true);
}

#[test]
fn broken_pipe_is_not_a_panic() {
    let _guard = serial();
    let mut child = bench()
        .args(["--runs", "1", "--warmup", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawns");
    // Close the read end: the child's write gets EPIPE.
    drop(child.stdout.take());
    let status = child.wait().expect("waits");
    assert_ne!(status.code(), Some(101), "must not panic on EPIPE");
    assert!(
        status.code().is_some(),
        "must exit normally, not via signal"
    );
}
