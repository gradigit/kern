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

// This integration test checks the CLI, including regression reporting when
// the second live run is slower. For three nonnegative samples even the
// sample CV is bounded by sqrt(3). Keep the default gate in the failure tests
// and exercise precise CV thresholds with fixed samples in gate.rs.
const DIAGNOSTIC_RUN: &[&str] = &["--runs", "3", "--warmup", "0", "--max-cv", "200"];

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
        .status();
    std::fs::remove_file(&garbage).expect("remove the test's invalid report");
    assert_eq!(status.expect("spawns").code(), Some(2));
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
fn exit_0_on_a_passing_diagnostic_run() {
    let _guard = serial();
    let status = bench().args(DIAGNOSTIC_RUN).status().expect("spawns");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn json_combines_with_save_and_compare_baseline() {
    let _guard = serial();
    let baseline = unique_path("baseline");

    let save = bench()
        .args(DIAGNOSTIC_RUN)
        .args(["--json", "--save-baseline"])
        .arg(&baseline)
        .output()
        .expect("spawns");
    assert_eq!(
        save.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&save.stderr)
    );
    let saved: serde_json::Value = serde_json::from_slice(&save.stdout).expect("valid JSON");
    assert!(saved["schema_version"].is_number());
    assert_eq!(saved["variance_gate"]["policy"], "strict");
    assert_eq!(saved["variance_gate"]["passed"], true);
    let file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&baseline).unwrap()).unwrap();
    assert_eq!(file, saved);

    let compare = bench()
        .args(DIAGNOSTIC_RUN)
        .args(["--json", "--baseline"])
        .arg(&baseline)
        .output()
        .expect("spawns");
    std::fs::remove_file(&baseline).expect("remove the test's own baseline");
    let compared: serde_json::Value = serde_json::from_slice(&compare.stdout).expect("valid JSON");
    assert_eq!(compared["variance_gate"]["passed"], true);
    assert_eq!(compared["edit_equivalence"], true);
    // Compare against the documented threshold and pooled noise independently.
    // Expecting successive measurements always to agree made CI depend on
    // what else happened to run on the host.
    let report = &compared["baseline"];
    assert_eq!(report["threshold_pct"], 10.0);
    assert_eq!(report["path"], baseline.to_string_lossy().as_ref());
    let prior = saved["metrics"].as_object().unwrap();
    let now = compared["metrics"].as_object().unwrap();
    assert!(!prior.is_empty());
    assert_eq!(prior.len(), now.len());
    let mut expected = Vec::new();
    for (name, old) in prior {
        let current = &now[name];
        let delta = 100.0 * (current["p50"].as_f64().unwrap() / old["p50"].as_f64().unwrap() - 1.0);
        let noise = current["cv_pct"].as_f64().unwrap() + old["cv_pct"].as_f64().unwrap();
        if delta > 10.0 && delta > noise {
            expected.push(name.as_str());
        }
    }
    let actual: Vec<_> = report["regressions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["metric"].as_str().unwrap())
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(report["passed"], expected.is_empty());
    assert_eq!(compare.status.code(), Some(i32::from(!expected.is_empty())));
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
