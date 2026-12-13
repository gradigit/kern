//! Claim gates: the variance gate (CV or median precision) and baseline
//! regression detection.
//!
//! Both gates are deliberately strict and simple. A run that fails either one
//! is diagnostic data, not a claim.

use std::collections::BTreeMap;

use crate::metrics::MetricStats;
use crate::report::{
    BaselineReport, BenchReport, GatePolicy, RegressionRecord, VarianceFailure, VarianceGateReport,
    SCHEMA_VERSION, TOOL,
};

/// Default maximum coefficient of variation for a claim-safe run.
pub const DEFAULT_MAX_CV_PCT: f64 = 10.0;
/// Maximum median-CI half-width (percent of the median) under
/// [`GatePolicy::MedianPrecision`].
pub const MAX_MEDIAN_CI_PCT: f64 = 5.0;
/// Minimum measured runs before the variance gate can pass at all.
pub const MIN_RUNS_FOR_GATE: usize = 3;

/// Variance gate.
///
/// Passes only when there are at least [`MIN_RUNS_FOR_GATE`] measured runs and
/// every metric satisfies the selected policy:
///
/// - [`GatePolicy::StrictCv`] (default): `cv_pct <= max_cv_pct`.
/// - [`GatePolicy::MedianPrecision`]: the 95% bootstrap CI half-width of the
///   median is `<= MAX_MEDIAN_CI_PCT`.
///
/// A non-finite statistic the policy judges always fails: a NaN or infinite
/// CV / median CI is a broken measurement, never a stable one.
pub fn variance_gate(
    metrics: &BTreeMap<String, MetricStats>,
    runs: usize,
    max_cv_pct: f64,
    policy: GatePolicy,
) -> VarianceGateReport {
    let mut failures = Vec::new();
    let mut reasons = Vec::new();

    if runs < MIN_RUNS_FOR_GATE {
        reasons.push(format!(
            "n={runs} < min_runs={MIN_RUNS_FOR_GATE}: the variance gate needs at least \
             {MIN_RUNS_FOR_GATE} measured runs"
        ));
    }

    for (metric, stats) in metrics {
        match policy {
            GatePolicy::StrictCv => {
                if !stats.cv_pct.is_finite() {
                    failures.push(VarianceFailure {
                        metric: metric.clone(),
                        cv_pct: None,
                        median_ci_pct: None,
                        reason: "non-finite coefficient of variation".to_string(),
                    });
                } else if stats.cv_pct > max_cv_pct {
                    failures.push(VarianceFailure {
                        metric: metric.clone(),
                        cv_pct: Some(stats.cv_pct),
                        median_ci_pct: None,
                        reason: format!("cv {:.1}% > {:.1}%", stats.cv_pct, max_cv_pct),
                    });
                }
            }
            GatePolicy::MedianPrecision => {
                if !stats.p50.is_finite() {
                    failures.push(VarianceFailure {
                        metric: metric.clone(),
                        cv_pct: None,
                        median_ci_pct: None,
                        reason: "non-finite median".to_string(),
                    });
                } else if !stats.median_ci_pct.is_finite() {
                    failures.push(VarianceFailure {
                        metric: metric.clone(),
                        cv_pct: None,
                        median_ci_pct: None,
                        reason: "non-finite median CI".to_string(),
                    });
                } else if stats.median_ci_pct > MAX_MEDIAN_CI_PCT {
                    failures.push(VarianceFailure {
                        metric: metric.clone(),
                        cv_pct: None,
                        median_ci_pct: Some(stats.median_ci_pct),
                        reason: format!(
                            "median 95% CI +/-{:.1}% > {:.1}%",
                            stats.median_ci_pct, MAX_MEDIAN_CI_PCT
                        ),
                    });
                }
            }
        }
    }

    VarianceGateReport {
        policy,
        max_cv_pct,
        max_median_ci_pct: MAX_MEDIAN_CI_PCT,
        min_runs: MIN_RUNS_FOR_GATE,
        runs,
        passed: failures.is_empty() && reasons.is_empty(),
        failures,
        reasons,
    }
}

/// Reject a baseline that cannot be compared against this run.
///
/// Called before the benchmark runs, so an unusable baseline fails fast
/// (exit 2) instead of after a full run.
pub fn validate_baseline(
    baseline: &BenchReport,
    fixture_sha256: &str,
    edits: usize,
    edit_seed: u64,
    expected_metrics: &[&str],
) -> Result<(), String> {
    if baseline.tool != TOOL {
        return Err(format!(
            "baseline tool is `{}`, expected `{TOOL}`",
            baseline.tool
        ));
    }
    if baseline.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "baseline schema_version is {}, expected {SCHEMA_VERSION}",
            baseline.schema_version
        ));
    }
    if baseline.fixture.sha256 != fixture_sha256 {
        return Err(format!(
            "baseline was recorded on a different fixture (sha256 {} vs {fixture_sha256})",
            baseline.fixture.sha256
        ));
    }
    if baseline.config.edits != edits {
        return Err(format!(
            "baseline used {} edit operations, this harness uses {edits}",
            baseline.config.edits
        ));
    }
    if baseline.config.edit_seed != edit_seed {
        return Err(format!(
            "baseline used edit seed 0x{:X}, this harness uses 0x{edit_seed:X}",
            baseline.config.edit_seed
        ));
    }
    if !baseline.variance_gate.passed {
        return Err(
            "baseline did not pass its own variance gate; re-save it from a stable run".to_string(),
        );
    }
    if !baseline.edit_equivalence {
        return Err("baseline edit-equivalence check was not ok".to_string());
    }
    for metric in expected_metrics {
        if !baseline.metrics.contains_key(*metric) {
            return Err(format!("baseline has no metric `{metric}`"));
        }
    }
    for metric in baseline.metrics.keys() {
        if !expected_metrics.contains(&metric.as_str()) {
            return Err(format!(
                "baseline has metric `{metric}` which this harness does not measure"
            ));
        }
    }
    Ok(())
}

/// Regression decision over two metric maps.
///
/// A metric regresses when its p50 grows by more than `threshold_pct` **and**
/// by more than the pooled noise term (baseline CV + current CV). This is a
/// heuristic for flagging suspicious changes, not a significance test; the
/// bootstrap CI / Mann-Whitney version is deferred to a later unit.
///
/// Both maps must contain the same metric names; a mismatch is an error, not a
/// silent skip, because a baseline from a different harness version is not
/// comparable.
pub fn compare_metrics(
    baseline: &BTreeMap<String, MetricStats>,
    current: &BTreeMap<String, MetricStats>,
    threshold_pct: f64,
) -> Result<Vec<RegressionRecord>, String> {
    for metric in current.keys() {
        if !baseline.contains_key(metric) {
            return Err(format!(
                "baseline has no metric `{metric}`; re-save the baseline with this harness"
            ));
        }
    }
    for metric in baseline.keys() {
        if !current.contains_key(metric) {
            return Err(format!(
                "current run has no metric `{metric}` but the baseline does"
            ));
        }
    }

    let max_ratio = 1.0 + threshold_pct / 100.0;
    let mut regressions = Vec::new();
    for (metric, current_stats) in current {
        let baseline_stats = &baseline[metric];
        if !baseline_stats.p50.is_finite() || baseline_stats.p50 <= 0.0 {
            return Err(format!(
                "baseline metric `{metric}` has non-positive p50 ({}); cannot compute a ratio",
                baseline_stats.p50
            ));
        }
        if !current_stats.p50.is_finite() {
            return Err(format!(
                "current metric `{metric}` has non-finite p50 ({}); refusing to decide `{metric}`",
                current_stats.p50
            ));
        }

        let ratio = current_stats.p50 / baseline_stats.p50;
        let delta_pct = (ratio - 1.0) * 100.0;
        if !delta_pct.is_finite() {
            return Err(format!("metric `{metric}`: non-finite p50 delta"));
        }

        let pooled_noise_pct =
            if baseline_stats.cv_pct.is_finite() && current_stats.cv_pct.is_finite() {
                baseline_stats.cv_pct + current_stats.cv_pct
            } else {
                f64::INFINITY
            };

        let exceeds_threshold = ratio > max_ratio;
        let exceeds_noise = delta_pct > pooled_noise_pct;
        if exceeds_threshold && exceeds_noise {
            regressions.push(RegressionRecord {
                metric: metric.clone(),
                baseline_p50: baseline_stats.p50,
                current_p50: current_stats.p50,
                delta_pct,
                pooled_noise_pct,
            });
        }
    }
    Ok(regressions)
}

/// Compare a current report against a parsed baseline report.
///
/// The baseline must have been recorded on the same fixture content
/// (SHA-256); comparing across fixtures is meaningless and is an error.
/// `validate_baseline` performs the full comparability check before the run;
/// this repeats the fixture check so the function is safe on its own.
pub fn compare_baseline(
    baseline: &BenchReport,
    current: &BenchReport,
    baseline_path: &str,
    threshold_pct: f64,
) -> Result<BaselineReport, String> {
    if baseline.fixture.sha256 != current.fixture.sha256 {
        return Err(format!(
            "baseline {baseline_path} was recorded on a different fixture \
             (sha256 {} vs {}); re-save the baseline",
            baseline.fixture.sha256, current.fixture.sha256
        ));
    }
    let regressions = compare_metrics(&baseline.metrics, &current.metrics, threshold_pct)
        .map_err(|err| format!("baseline {baseline_path}: {err}"))?;
    Ok(BaselineReport {
        path: baseline_path.to_string(),
        threshold_pct,
        passed: regressions.is_empty(),
        regressions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(p50: f64) -> MetricStats {
        MetricStats {
            n: 3,
            min: p50,
            max: p50,
            p50,
            p95: p50,
            p99: p50,
            mean: p50,
            sd: 0.0,
            cv_pct: 0.0,
            median_ci_pct: 0.0,
        }
    }

    fn metrics(entries: &[(&str, f64)]) -> BTreeMap<String, MetricStats> {
        entries
            .iter()
            .map(|(name, p50)| (name.to_string(), stats(*p50)))
            .collect()
    }

    #[test]
    fn variance_gate_passes_when_all_metrics_are_stable() {
        let gate = variance_gate(
            &metrics(&[("a", 10.0), ("b", 20.0)]),
            3,
            10.0,
            GatePolicy::StrictCv,
        );
        assert!(gate.passed);
        assert!(gate.failures.is_empty());
        assert!(gate.reasons.is_empty());
        assert_eq!(gate.policy, GatePolicy::StrictCv);
    }

    #[test]
    fn variance_gate_fails_above_threshold() {
        let mut samples = metrics(&[("ok", 10.0)]);
        let mut noisy = stats(20.0);
        noisy.cv_pct = 15.0;
        samples.insert("noisy".to_string(), noisy);

        let gate = variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv);
        assert!(!gate.passed);
        assert_eq!(gate.failures.len(), 1);
        assert_eq!(gate.failures[0].metric, "noisy");
        assert_eq!(gate.failures[0].cv_pct, Some(15.0));
    }

    #[test]
    fn variance_gate_boundary_is_strict() {
        // "CV > 10% fails": exactly 10% passes.
        let mut samples = metrics(&[("m", 10.0)]);
        samples.get_mut("m").expect("present").cv_pct = 10.0;
        assert!(variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv).passed);
        samples.get_mut("m").expect("present").cv_pct = 10.001;
        assert!(!variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv).passed);
    }

    #[test]
    fn variance_gate_requires_at_least_three_runs() {
        let samples = metrics(&[("m", 10.0)]);
        for runs in [0, 1, 2] {
            let gate = variance_gate(&samples, runs, 10.0, GatePolicy::StrictCv);
            assert!(!gate.passed, "n={runs} must not pass");
            assert!(
                gate.reasons
                    .iter()
                    .any(|reason| reason.contains("min_runs")),
                "n={runs} needs an explicit reason, got {:?}",
                gate.reasons
            );
        }
        assert!(variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv).passed);
    }

    #[test]
    fn variance_gate_fails_on_non_finite_cv() {
        for cv in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut samples = metrics(&[("m", 10.0)]);
            samples.get_mut("m").expect("present").cv_pct = cv;
            let gate = variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv);
            assert!(!gate.passed, "cv {cv} must fail");
            assert_eq!(gate.failures.len(), 1);
            assert_eq!(gate.failures[0].cv_pct, None);
        }
    }

    #[test]
    fn median_policy_passes_a_tight_median_despite_a_noisy_sample() {
        // CV 25% fails the strict gate, but a 2% median CI is precise.
        let mut samples = metrics(&[("m", 10.0)]);
        let stats = samples.get_mut("m").expect("present");
        stats.cv_pct = 25.0;
        stats.median_ci_pct = 2.0;
        assert!(!variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv).passed);
        let median = variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision);
        assert!(median.passed);
        assert_eq!(median.policy, GatePolicy::MedianPrecision);
        assert_eq!(median.max_median_ci_pct, MAX_MEDIAN_CI_PCT);
    }

    #[test]
    fn strict_policy_passes_a_low_cv_despite_a_wide_median() {
        // CV 5% passes strict, but an 8% median CI is not precise.
        let mut samples = metrics(&[("m", 10.0)]);
        let stats = samples.get_mut("m").expect("present");
        stats.cv_pct = 5.0;
        stats.median_ci_pct = 8.0;
        assert!(variance_gate(&samples, 3, 10.0, GatePolicy::StrictCv).passed);
        let median = variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision);
        assert!(!median.passed);
        assert_eq!(median.failures.len(), 1);
        assert_eq!(median.failures[0].median_ci_pct, Some(8.0));
        assert!(median.failures[0].cv_pct.is_none());
    }

    #[test]
    fn median_policy_boundary_is_strict() {
        // "half-width > 5% fails": exactly 5% passes.
        let mut samples = metrics(&[("m", 10.0)]);
        samples.get_mut("m").expect("present").median_ci_pct = 5.0;
        assert!(variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision).passed);
        samples.get_mut("m").expect("present").median_ci_pct = 5.001;
        assert!(!variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision).passed);
    }

    #[test]
    fn median_policy_fails_on_non_finite_values() {
        for ci in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut samples = metrics(&[("m", 10.0)]);
            samples.get_mut("m").expect("present").median_ci_pct = ci;
            let gate = variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision);
            assert!(!gate.passed, "median CI {ci} must fail");
            assert_eq!(gate.failures[0].median_ci_pct, None);
        }
        let mut samples = metrics(&[("m", 10.0)]);
        samples.get_mut("m").expect("present").p50 = f64::NAN;
        let gate = variance_gate(&samples, 3, 10.0, GatePolicy::MedianPrecision);
        assert!(!gate.passed);
        assert!(gate.failures[0].reason.contains("non-finite median"));
    }

    #[test]
    fn regression_within_threshold_passes() {
        let baseline = metrics(&[("m", 100.0)]);
        let current = metrics(&[("m", 109.9)]);
        assert!(compare_metrics(&baseline, &current, 10.0)
            .expect("comparable")
            .is_empty());
    }

    #[test]
    fn regression_exactly_at_threshold_passes() {
        // "beyond the threshold" is strict: +10.0% is not a regression.
        let baseline = metrics(&[("m", 100.0)]);
        let current = metrics(&[("m", 110.0)]);
        assert!(compare_metrics(&baseline, &current, 10.0)
            .expect("comparable")
            .is_empty());
    }

    #[test]
    fn regression_beyond_threshold_is_flagged() {
        let baseline = metrics(&[("m", 100.0)]);
        let current = metrics(&[("m", 110.1)]);
        let regressions = compare_metrics(&baseline, &current, 10.0).expect("comparable");
        assert_eq!(regressions.len(), 1);
        assert_eq!(regressions[0].metric, "m");
        assert_eq!(regressions[0].baseline_p50, 100.0);
        assert_eq!(regressions[0].current_p50, 110.1);
        assert!((regressions[0].delta_pct - 10.1).abs() < 1e-9);
        assert_eq!(regressions[0].pooled_noise_pct, 0.0);
    }

    #[test]
    fn regression_must_clear_pooled_noise() {
        let mut baseline = metrics(&[("m", 100.0)]);
        let mut current = metrics(&[("m", 112.0)]); // +12% > 10% threshold
        baseline.get_mut("m").expect("present").cv_pct = 8.0;
        current.get_mut("m").expect("present").cv_pct = 6.0; // pooled 14% > 12%
        assert!(compare_metrics(&baseline, &current, 10.0)
            .expect("comparable")
            .is_empty());

        current.get_mut("m").expect("present").p50 = 120.0; // +20% > 14%
        let regressions = compare_metrics(&baseline, &current, 10.0).expect("comparable");
        assert_eq!(regressions.len(), 1);
        assert_eq!(regressions[0].pooled_noise_pct, 14.0);
    }

    #[test]
    fn regression_uses_the_requested_threshold() {
        let baseline = metrics(&[("m", 100.0)]);
        let current = metrics(&[("m", 105.0)]);
        assert!(compare_metrics(&baseline, &current, 10.0)
            .expect("comparable")
            .is_empty());
        assert_eq!(
            compare_metrics(&baseline, &current, 4.0)
                .expect("comparable")
                .len(),
            1
        );
    }

    #[test]
    fn only_regressed_metrics_are_reported() {
        let baseline = metrics(&[("fast", 10.0), ("slow", 100.0)]);
        let current = metrics(&[("fast", 10.5), ("slow", 130.0)]);
        let regressions = compare_metrics(&baseline, &current, 10.0).expect("comparable");
        assert_eq!(regressions.len(), 1);
        assert_eq!(regressions[0].metric, "slow");
    }

    #[test]
    fn metric_set_mismatch_is_an_error() {
        let baseline = metrics(&[("m", 100.0)]);
        let extra_current = metrics(&[("m", 100.0), ("new", 5.0)]);
        assert!(compare_metrics(&baseline, &extra_current, 10.0).is_err());

        let extra_baseline = metrics(&[("m", 100.0), ("gone", 5.0)]);
        let current = metrics(&[("m", 100.0)]);
        assert!(compare_metrics(&extra_baseline, &current, 10.0).is_err());
    }

    #[test]
    fn non_positive_baseline_p50_is_an_error() {
        let baseline = metrics(&[("m", 0.0)]);
        let current = metrics(&[("m", 1.0)]);
        assert!(compare_metrics(&baseline, &current, 10.0).is_err());
    }

    #[test]
    fn non_finite_p50_is_an_error() {
        let baseline = metrics(&[("m", 100.0)]);
        let mut current = metrics(&[("m", 100.0)]);
        current.get_mut("m").expect("present").p50 = f64::NAN;
        assert!(compare_metrics(&baseline, &current, 10.0).is_err());

        let mut baseline_nan = metrics(&[("m", 100.0)]);
        baseline_nan.get_mut("m").expect("present").p50 = f64::INFINITY;
        assert!(compare_metrics(&baseline_nan, &metrics(&[("m", 1.0)]), 10.0).is_err());
    }

    fn report(fixture_sha: &str, p50: f64) -> BenchReport {
        use crate::env::EnvironmentRecord;
        use crate::report::{BenchConfig, DocumentRecord, FixtureRecord, VarianceGateReport};

        let mut samples = BTreeMap::new();
        samples.insert("m".to_string(), stats(p50));
        BenchReport {
            schema_version: SCHEMA_VERSION,
            tool: TOOL.to_string(),
            generated_unix_s: 0,
            measurement_mode: crate::report::MEASUREMENT_MODE.to_string(),
            fixture: FixtureRecord {
                path: "fixture.md".to_string(),
                sha256: fixture_sha.to_string(),
                bytes: 1,
            },
            document: DocumentRecord {
                bytes: 1,
                chars: 1,
                lines: 1,
                parse_events: 0,
            },
            environment: EnvironmentRecord {
                os: "test".to_string(),
                arch: "test".to_string(),
                cpu_count: None,
                rustc: None,
                cargo: None,
                git_commit: None,
                git_dirty: None,
            },
            config: BenchConfig {
                runs: 3,
                warmup: 1,
                edits: 10,
                edit_seed: 1,
                batch_budget_ms: 200,
            },
            edit_equivalence: true,
            metrics: samples,
            batch_repetitions: BTreeMap::new(),
            variance_gate: VarianceGateReport {
                policy: GatePolicy::StrictCv,
                max_cv_pct: 10.0,
                max_median_ci_pct: MAX_MEDIAN_CI_PCT,
                min_runs: MIN_RUNS_FOR_GATE,
                runs: 3,
                passed: true,
                failures: Vec::new(),
                reasons: Vec::new(),
            },
            baseline: None,
        }
    }

    #[test]
    fn baseline_comparison_requires_the_same_fixture() {
        let baseline = report("aaaa", 100.0);
        let current = report("aaaa", 105.0);
        let comparison =
            compare_baseline(&baseline, &current, "base.json", 10.0).expect("same fixture");
        assert!(comparison.passed);

        let other_fixture = report("bbbb", 100.0);
        assert!(compare_baseline(&baseline, &other_fixture, "base.json", 10.0).is_err());
    }

    #[test]
    fn baseline_comparison_reports_regressions() {
        let baseline = report("aaaa", 100.0);
        let current = report("aaaa", 120.0);
        let comparison =
            compare_baseline(&baseline, &current, "base.json", 10.0).expect("same fixture");
        assert!(!comparison.passed);
        assert_eq!(comparison.regressions.len(), 1);
        assert_eq!(comparison.path, "base.json");
    }

    #[test]
    fn validate_baseline_accepts_a_comparable_baseline() {
        let baseline = report("aaaa", 100.0);
        assert!(validate_baseline(&baseline, "aaaa", 10, 1, &["m"]).is_ok());
    }

    #[test]
    fn validate_baseline_rejects_incomparable_baselines() {
        let baseline = report("aaaa", 100.0);
        assert!(validate_baseline(&baseline, "bbbb", 10, 1, &["m"]).is_err());
        assert!(validate_baseline(&baseline, "aaaa", 11, 1, &["m"]).is_err());
        assert!(validate_baseline(&baseline, "aaaa", 10, 2, &["m"]).is_err());
        assert!(validate_baseline(&baseline, "aaaa", 10, 1, &["other"]).is_err());

        let mut wrong_tool = report("aaaa", 100.0);
        wrong_tool.tool = "other-bench".to_string();
        assert!(validate_baseline(&wrong_tool, "aaaa", 10, 1, &["m"]).is_err());

        let mut failed_gate = report("aaaa", 100.0);
        failed_gate.variance_gate.passed = false;
        assert!(validate_baseline(&failed_gate, "aaaa", 10, 1, &["m"]).is_err());

        let mut bad_equivalence = report("aaaa", 100.0);
        bad_equivalence.edit_equivalence = false;
        assert!(validate_baseline(&bad_equivalence, "aaaa", 10, 1, &["m"]).is_err());
    }
}
