//! Report schema, JSON serialization and the human-readable table.
//!
//! # JSON compatibility policy
//!
//! The schema is versioned ([`SCHEMA_VERSION`]) and the version is bumped on
//! any breaking change (a removed or renamed field, or a changed meaning).
//! Additive fields keep the version; readers are expected to ignore unknown
//! fields (serde's default). A baseline is a saved report, so
//! `--save-baseline` and `--baseline` share this one format, and a baseline
//! with a different `schema_version`, `tool`, fixture SHA-256, edit count or
//! edit seed is rejected instead of compared.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::env::EnvironmentRecord;
use crate::metrics::MetricStats;

pub const SCHEMA_VERSION: u32 = 3;
pub const TOOL: &str = "kern-bench";
/// This harness measures in-process library work after warmup. There is no
/// process-level cold/warm harness yet, so every report says so explicitly.
pub const MEASUREMENT_MODE: &str = "library-warm";

/// Which fixture was measured, identified by content, not by path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FixtureRecord {
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
}

/// Shape of the fixture document (context for the timings).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentRecord {
    pub bytes: usize,
    pub chars: usize,
    pub lines: usize,
    /// Markdown events produced by one parse of the fixture.
    pub parse_events: usize,
}

/// What was asked of the harness for this run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchConfig {
    pub runs: usize,
    pub warmup: usize,
    pub edits: usize,
    pub edit_seed: u64,
    /// Minimum measured time per sample (batch mean); see `bench::MIN_BATCH`.
    pub batch_budget_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VarianceFailure {
    pub metric: String,
    /// CV when finite; `null` for a non-finite CV, which always fails.
    pub cv_pct: Option<f64>,
    /// Median 95% CI half-width in percent when finite; `null` for a
    /// non-finite one, which always fails.
    pub median_ci_pct: Option<f64>,
    pub reason: String,
}

/// Which variance policy decided the gate.
///
/// `StrictCv` is the claim-safe default: every metric must have
/// `cv_pct <= max_cv_pct`. `MedianPrecision` is the documented opt-in: every
/// metric's bootstrap median CI half-width must be <= `max_median_ci_pct`,
/// i.e. the median is measured precisely even when the raw sample spread is
/// large.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GatePolicy {
    #[serde(rename = "strict")]
    StrictCv,
    #[serde(rename = "median")]
    MedianPrecision,
}

impl std::fmt::Display for GatePolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::StrictCv => "strict",
            Self::MedianPrecision => "median",
        })
    }
}

/// Verdict of the variance gate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VarianceGateReport {
    pub policy: GatePolicy,
    pub max_cv_pct: f64,
    /// Median-CI threshold; only applied under [`GatePolicy::MedianPrecision`].
    pub max_median_ci_pct: f64,
    /// Fewer measured runs than this can never pass.
    pub min_runs: usize,
    pub runs: usize,
    pub passed: bool,
    pub failures: Vec<VarianceFailure>,
    /// Run-level reasons the gate failed (e.g. too few measured runs).
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegressionRecord {
    pub metric: String,
    pub baseline_p50: f64,
    pub current_p50: f64,
    pub delta_pct: f64,
    /// Baseline CV + current CV: the noise term the delta had to clear.
    pub pooled_noise_pct: f64,
}

/// Verdict of the baseline comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineReport {
    pub path: String,
    pub threshold_pct: f64,
    pub passed: bool,
    pub regressions: Vec<RegressionRecord>,
}

/// One complete benchmark report (also the baseline file format).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    pub schema_version: u32,
    pub tool: String,
    pub generated_unix_s: u64,
    /// See [`MEASUREMENT_MODE`].
    pub measurement_mode: String,
    pub fixture: FixtureRecord,
    pub document: DocumentRecord,
    /// Machine identity is recorded here for provenance, but the baseline
    /// comparison does not enforce it in v1: comparing across machines is
    /// the user's responsibility.
    pub environment: EnvironmentRecord,
    pub config: BenchConfig,
    pub edit_equivalence: bool,
    pub metrics: BTreeMap<String, MetricStats>,
    /// Operation repetitions behind each measured sample, per metric, in
    /// sample order (batch sizes; one entry per run).
    pub batch_repetitions: BTreeMap<String, Vec<u32>>,
    pub variance_gate: VarianceGateReport,
    pub baseline: Option<BaselineReport>,
}

impl BenchReport {
    pub fn to_json_pretty(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map_err(|err| format!("failed to serialize report: {err}"))
    }

    /// Parse a report/baseline and reject schema versions this harness does
    /// not understand instead of silently comparing incomparable numbers.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let report: Self = serde_json::from_str(text)
            .map_err(|err| format!("failed to parse report JSON: {err}"))?;
        if report.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported schema_version {} (this harness reads {SCHEMA_VERSION})",
                report.schema_version
            ));
        }
        Ok(report)
    }

    /// Human-readable table for the terminal.
    pub fn table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "== kern-bench ==");
        let _ = writeln!(
            out,
            "fixture = {} ({} bytes, sha256 {})",
            self.fixture.path, self.fixture.bytes, self.fixture.sha256
        );
        let _ = writeln!(
            out,
            "document = {} bytes, {} chars, {} lines, {} parse events",
            self.document.bytes,
            self.document.chars,
            self.document.lines,
            self.document.parse_events
        );

        let env = &self.environment;
        let cpu_count = env
            .cpu_count
            .map(|count| count.to_string())
            .unwrap_or_else(|| "?".to_string());
        let rustc = env.rustc.as_deref().unwrap_or("?");
        let cargo = env.cargo.as_deref().unwrap_or("?");
        let git = match (&env.git_commit, env.git_dirty) {
            (Some(commit), Some(true)) => format!("{commit} (dirty)"),
            (Some(commit), _) => commit.clone(),
            (None, _) => "?".to_string(),
        };
        let _ = writeln!(
            out,
            "environment = {} {}, cpus {cpu_count}, {rustc}, {cargo}, git {git}",
            env.os, env.arch
        );
        let _ = writeln!(
            out,
            "config = runs={} warmup={} edits={} seed=0x{:X} batch={}ms mode={}",
            self.config.runs,
            self.config.warmup,
            self.config.edits,
            self.config.edit_seed,
            self.config.batch_budget_ms,
            self.measurement_mode
        );

        let _ = writeln!(
            out,
            "{:<40} {:>3} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7} {:>7}",
            "metric", "n", "p50", "p95", "p99", "mean", "sd", "cv%", "ci95%"
        );
        for (name, stats) in &self.metrics {
            let _ = writeln!(
                out,
                "{:<40} {:>3} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>7.1} {:>7.1}",
                name,
                stats.n,
                stats.p50,
                stats.p95,
                stats.p99,
                stats.mean,
                stats.sd,
                stats.cv_pct,
                stats.median_ci_pct
            );
        }

        let gate = &self.variance_gate;
        let criterion = match gate.policy {
            GatePolicy::StrictCv => format!("CV <= {:.1}%", gate.max_cv_pct),
            GatePolicy::MedianPrecision => {
                format!("median 95% CI <= {:.1}%", gate.max_median_ci_pct)
            }
        };
        let verdict = if gate.passed { "PASS" } else { "FAIL" };
        let _ = writeln!(
            out,
            "variance_gate = {verdict} (policy {}, {criterion}, n >= {})",
            gate.policy, gate.min_runs
        );
        if !gate.passed {
            for reason in &gate.reasons {
                let _ = writeln!(out, "  {reason}");
            }
            for failure in &gate.failures {
                let _ = writeln!(out, "  {}: {}", failure.metric, failure.reason);
            }
        }

        match &self.baseline {
            None => {
                let _ = writeln!(out, "baseline = none");
            }
            Some(baseline) if baseline.passed => {
                let _ = writeln!(
                    out,
                    "baseline = {}: PASS (p50 threshold {:.1}%)",
                    baseline.path, baseline.threshold_pct
                );
            }
            Some(baseline) => {
                let _ = writeln!(
                    out,
                    "baseline = {}: FAIL (p50 threshold {:.1}%)",
                    baseline.path, baseline.threshold_pct
                );
                for regression in &baseline.regressions {
                    let _ = writeln!(
                        out,
                        "  {}: p50 {:.3} -> {:.3} ms (+{:.1}%, pooled noise {:.1}%)",
                        regression.metric,
                        regression.baseline_p50,
                        regression.current_p50,
                        regression.delta_pct,
                        regression.pooled_noise_pct
                    );
                }
            }
        }

        let _ = writeln!(
            out,
            "edit_equivalence = {}",
            if self.edit_equivalence {
                "ok"
            } else {
                "MISMATCH"
            }
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report() -> BenchReport {
        let mut metrics = BTreeMap::new();
        metrics.insert(
            "rope_build_ms".to_string(),
            MetricStats {
                n: 3,
                min: 3.0,
                max: 3.3,
                p50: 3.1,
                p95: 3.28,
                p99: 3.296,
                mean: 3.133_333_333_333_333,
                sd: 0.152_752_525_666_208_16,
                cv_pct: 4.875_079_160_444_082,
                median_ci_pct: 2.5,
            },
        );
        metrics.insert(
            "parse_ms".to_string(),
            MetricStats {
                n: 3,
                min: 29.5,
                max: 31.0,
                p50: 30.25,
                p95: 30.925,
                p99: 30.985,
                mean: 30.25,
                sd: 0.75,
                cv_pct: 2.479_338_842_975_207,
                median_ci_pct: 1.1,
            },
        );
        let mut batch_repetitions = BTreeMap::new();
        batch_repetitions.insert("rope_build_ms".to_string(), vec![200, 198, 201]);
        batch_repetitions.insert("parse_ms".to_string(), vec![7, 7, 6]);
        BenchReport {
            schema_version: SCHEMA_VERSION,
            tool: TOOL.to_string(),
            generated_unix_s: 1_797_000_000,
            measurement_mode: MEASUREMENT_MODE.to_string(),
            fixture: FixtureRecord {
                path: "test-fixtures/native-editor-benchmark.md".to_string(),
                sha256: "a1b2c3d4".repeat(8),
                bytes: 3_789_017,
            },
            document: DocumentRecord {
                bytes: 3_789_017,
                chars: 3_781_193,
                lines: 64_263,
                parse_events: 423_212,
            },
            environment: EnvironmentRecord {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_count: Some(16),
                rustc: Some("rustc 1.94.0 (4a4ef493e 2026-03-02)".to_string()),
                cargo: Some("cargo 1.94.0 (85eff7c80 2026-01-15)".to_string()),
                git_commit: Some("f2a08ee".to_string()),
                git_dirty: Some(true),
            },
            config: BenchConfig {
                runs: 3,
                warmup: 1,
                edits: 2_000,
                edit_seed: 0xB0FF_5EED,
                batch_budget_ms: 200,
            },
            edit_equivalence: true,
            metrics,
            batch_repetitions,
            variance_gate: VarianceGateReport {
                policy: GatePolicy::StrictCv,
                max_cv_pct: 10.0,
                max_median_ci_pct: 5.0,
                min_runs: 3,
                runs: 3,
                passed: true,
                failures: Vec::new(),
                reasons: Vec::new(),
            },
            baseline: Some(BaselineReport {
                path: "/tmp/opencode/base.json".to_string(),
                threshold_pct: 10.0,
                passed: false,
                regressions: vec![RegressionRecord {
                    metric: "rope_build_ms".to_string(),
                    baseline_p50: 3.0,
                    current_p50: 3.1,
                    delta_pct: 3.333_333_333_333_333,
                    pooled_noise_pct: 1.5,
                }],
            }),
        }
    }

    #[test]
    fn report_json_round_trips_exactly() {
        let report = sample_report();
        let json = report.to_json_pretty().expect("serializes");
        let parsed = BenchReport::from_json(&json).expect("parses");
        assert_eq!(parsed, report);
    }

    #[test]
    fn report_round_trips_without_baseline() {
        let mut report = sample_report();
        report.baseline = None;
        let json = report.to_json_pretty().expect("serializes");
        let parsed = BenchReport::from_json(&json).expect("parses");
        assert_eq!(parsed, report);
    }

    #[test]
    fn json_contains_the_required_fields() {
        let json = sample_report().to_json_pretty().expect("serializes");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema_version"], SCHEMA_VERSION);
        assert_eq!(value["measurement_mode"], MEASUREMENT_MODE);
        assert_eq!(value["fixture"]["sha256"].as_str().map(str::len), Some(64));
        assert_eq!(value["document"]["parse_events"], 423_212);
        assert_eq!(value["environment"]["os"], "linux");
        assert_eq!(value["environment"]["arch"], "x86_64");
        assert_eq!(value["environment"]["cpu_count"], 16);
        assert_eq!(value["config"]["runs"], 3);
        assert_eq!(value["config"]["warmup"], 1);
        assert_eq!(value["batch_repetitions"]["parse_ms"][0], 7);
        let stats = &value["metrics"]["rope_build_ms"];
        for field in ["p50", "p95", "p99", "mean", "sd", "cv_pct", "median_ci_pct"] {
            assert!(stats[field].is_number(), "missing {field}");
        }
        assert_eq!(value["variance_gate"]["passed"], true);
        assert_eq!(value["variance_gate"]["policy"], "strict");
        assert_eq!(value["variance_gate"]["max_median_ci_pct"], 5.0);
        assert_eq!(value["variance_gate"]["min_runs"], 3);
    }

    #[test]
    fn strict_policy_metric_statistics_are_otherwise_unchanged() {
        // The schema-3 addition is `median_ci_pct`; every pre-existing field
        // keeps its value for a fixed sample.
        let stats = MetricStats::from_samples(&[1.0, 2.0, 3.0, 4.0]).expect("non-empty");
        assert_eq!(stats.n, 4);
        assert_eq!(stats.min, 1.0);
        assert_eq!(stats.max, 4.0);
        assert_eq!(stats.p50, 2.5);
        assert!((stats.p95 - 3.85).abs() < 1e-12, "p95 {}", stats.p95);
        assert!((stats.p99 - 3.97).abs() < 1e-12, "p99 {}", stats.p99);
        assert_eq!(stats.mean, 2.5);
        assert!((stats.sd - 1.290_994_448_735_805_6).abs() < 1e-12);
        assert!((stats.cv_pct - 51.639_777_949_432_22).abs() < 1e-12);
        assert!(stats.median_ci_pct.is_finite() && stats.median_ci_pct > 0.0);
    }

    #[test]
    fn rejects_unknown_schema_version() {
        let mut report = sample_report();
        report.schema_version = 99;
        let json = report.to_json_pretty().expect("serializes");
        let err = BenchReport::from_json(&json).expect_err("must reject v99");
        assert!(err.contains("schema_version"), "unexpected error: {err}");
    }

    #[test]
    fn table_mentions_fixture_hash_gate_and_metrics() {
        let table = sample_report().table();
        assert!(table.contains("sha256"));
        assert!(table.contains("parse events"));
        assert!(table.contains("rope_build_ms"));
        assert!(table.contains("p50"));
        assert!(table.contains("ci95%"));
        assert!(table.contains("variance_gate = PASS (policy strict, CV <= 10.0%"));
        assert!(table.contains("baseline = /tmp/opencode/base.json: FAIL"));
        assert!(table.contains("edit_equivalence = ok"));
    }
}
