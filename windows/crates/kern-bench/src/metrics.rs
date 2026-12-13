//! Sample statistics for the benchmark harness.
//!
//! Percentiles use the R type-7 estimator: the 0-based rank `(n - 1) * p` is
//! linearly interpolated between the two neighbouring order statistics. This
//! is the same definition the macOS Kern benchmark tooling uses, so numbers
//! from the two harnesses are directly comparable.
//!
//! The median confidence interval is a percentile bootstrap: resample the
//! samples with replacement, take the median of each resample, and report the
//! 2.5th/97.5th percentiles of those medians. The resampling RNG is the
//! deterministic SplitMix64 already in `kern-core`, seeded from a constant, so
//! the interval is reproducible and needs no new dependency.

use kern_core::rng::SplitMix64;
use serde::{Deserialize, Serialize};

/// Bootstrap resamples behind every reported median CI.
pub const BOOTSTRAP_RESAMPLES: usize = 10_000;
/// Fixed bootstrap seed: the median CI is a pure function of the samples, so
/// a report can be reproduced from its numbers alone.
pub const BOOTSTRAP_SEED: u64 = 0x4B45_524E_5EED_0001;
/// Two-sided coverage of the reported interval (95%: 2.5th..97.5th).
pub const CI_LEVEL: f64 = 0.95;

/// Half-width of the 95% percentile-bootstrap CI of the median, in percent of
/// the sample median.
///
/// `samples` are resampled with replacement `resamples` times using a
/// SplitMix64 stream seeded with `seed`; the 2.5th and 97.5th percentiles of
/// the resample medians bound the interval, and the returned value is
/// `(upper - lower) / 2 / median * 100`.
///
/// Returns `None` for an empty sample (or zero resamples). A constant sample
/// (including n = 1, where every resample is the same value) has zero width,
/// so it returns `Some(0.0)`; the variance gate still rejects n < 3 runs on its
/// own min-runs rule. A non-constant sample whose median is not positive has
/// no meaningful relative width and returns NaN, which the gate treats as a
/// failure - never a pass.
pub fn bootstrap_median_ci_pct(samples: &[f64], resamples: usize, seed: u64) -> Option<f64> {
    if samples.is_empty() || resamples == 0 {
        return None;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median = percentile(&sorted, 0.50);

    let mut rng = SplitMix64::new(seed);
    let mut resample = vec![0.0; samples.len()];
    let mut medians = Vec::with_capacity(resamples);
    for _ in 0..resamples {
        for slot in &mut resample {
            *slot = samples[rng.below(samples.len())];
        }
        resample.sort_unstable_by(f64::total_cmp);
        medians.push(percentile(&resample, 0.50));
    }
    medians.sort_unstable_by(f64::total_cmp);

    let tail = (1.0 - CI_LEVEL) / 2.0;
    let lower = percentile(&medians, tail);
    let upper = percentile(&medians, 1.0 - tail);
    let half_width = (upper - lower) / 2.0;
    if half_width == 0.0 {
        return Some(0.0);
    }
    if !median.is_finite() || median <= 0.0 {
        return Some(f64::NAN);
    }
    Some(half_width / median * 100.0)
}

/// Percentile `p` in `0..=1` of an ascending sample using R type 7.
///
/// # Panics
///
/// Panics if `sorted` is empty or `p` is outside `0..=1`.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    assert!(!sorted.is_empty(), "percentile of an empty sample");
    assert!(
        (0.0..=1.0).contains(&p),
        "percentile p must be in [0, 1], got {p}"
    );
    let rank = (sorted.len() - 1) as f64 * p;
    let lower = rank.floor() as usize;
    let upper = rank.ceil() as usize;
    let frac = rank - lower as f64;
    sorted[lower] + (sorted[upper] - sorted[lower]) * frac
}

/// Summary statistics for one metric's measured samples (milliseconds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetricStats {
    pub n: usize,
    pub min: f64,
    pub max: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub mean: f64,
    pub sd: f64,
    pub cv_pct: f64,
    /// Half-width of the 95% bootstrap CI of the median, in percent of p50
    /// (see [`bootstrap_median_ci_pct`]).
    pub median_ci_pct: f64,
}

impl MetricStats {
    /// `None` when there are no samples.
    ///
    /// `sd` is the sample standard deviation (n - 1 denominator) and
    /// `cv_pct` is `sd / mean * 100` (0 when `mean` is not positive).
    /// Non-finite samples propagate into the statistics; callers must run
    /// [`Self::validate`] before treating them as a measurement.
    pub fn from_samples(samples: &[f64]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        let mut sorted = samples.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let mean = sorted.iter().sum::<f64>() / n as f64;
        let sd = if n > 1 {
            (sorted.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / (n - 1) as f64).sqrt()
        } else {
            0.0
        };
        let cv_pct = if mean > 0.0 { sd / mean * 100.0 } else { 0.0 };
        let median_ci_pct = bootstrap_median_ci_pct(&sorted, BOOTSTRAP_RESAMPLES, BOOTSTRAP_SEED)
            .expect("a non-empty sample has a median CI");
        Some(Self {
            n,
            min: sorted[0],
            max: sorted[n - 1],
            p50: percentile(&sorted, 0.50),
            p95: percentile(&sorted, 0.95),
            p99: percentile(&sorted, 0.99),
            mean,
            sd,
            cv_pct,
            median_ci_pct,
        })
    }

    /// Every reported statistic must be finite.
    ///
    /// A NaN or infinite p50/mean/CV is a broken measurement, never a pass.
    pub fn validate(&self) -> Result<(), String> {
        let fields = [
            ("min", self.min),
            ("max", self.max),
            ("p50", self.p50),
            ("p95", self.p95),
            ("p99", self.p99),
            ("mean", self.mean),
            ("sd", self.sd),
            ("cv_pct", self.cv_pct),
            ("median_ci_pct", self.median_ci_pct),
        ];
        for (name, value) in fields {
            if !value.is_finite() {
                return Err(format!("non-finite statistic `{name}` ({value})"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-12,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn r_type7_even_sample_matches_hand_computed_values() {
        // [1, 2, 3, 4]: rank = (n - 1) * p = 3p.
        let sample = [1.0, 2.0, 3.0, 4.0];
        assert_close(percentile(&sample, 0.0), 1.0);
        assert_close(percentile(&sample, 0.50), 2.5); // rank 1.5
        assert_close(percentile(&sample, 0.95), 3.85); // rank 2.85
        assert_close(percentile(&sample, 0.99), 3.97); // rank 2.97
        assert_close(percentile(&sample, 1.0), 4.0);
    }

    #[test]
    fn r_type7_odd_sample_matches_hand_computed_values() {
        // [1, 2, 3, 4, 5]: rank = 4p.
        let sample = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_close(percentile(&sample, 0.50), 3.0); // rank 2.0
        assert_close(percentile(&sample, 0.95), 4.8); // rank 3.8
        assert_close(percentile(&sample, 0.99), 4.96); // rank 3.96
    }

    #[test]
    fn r_type7_two_and_one_sample() {
        assert_close(percentile(&[10.0, 20.0], 0.50), 15.0);
        assert_close(percentile(&[10.0, 20.0], 0.95), 19.5);
        assert_close(percentile(&[7.0], 0.99), 7.0);
    }

    #[test]
    fn stats_sort_samples_before_computing() {
        let stats = MetricStats::from_samples(&[3.0, 1.0, 2.0]).expect("non-empty");
        assert_eq!(stats.n, 3);
        assert_eq!(stats.min, 1.0);
        assert_eq!(stats.max, 3.0);
        assert_close(stats.p50, 2.0);
        assert_close(stats.mean, 2.0);
        assert_close(stats.sd, 1.0); // sample sd of [1, 2, 3]
        assert_close(stats.cv_pct, 50.0);
    }

    #[test]
    fn stats_constant_sample_has_zero_variance() {
        let stats = MetricStats::from_samples(&[10.0, 10.0, 10.0]).expect("non-empty");
        assert_eq!(stats.sd, 0.0);
        assert_eq!(stats.cv_pct, 0.0);
        assert_eq!(stats.median_ci_pct, 0.0);
    }

    #[test]
    fn stats_single_sample_has_zero_sd() {
        let stats = MetricStats::from_samples(&[5.0]).expect("non-empty");
        assert_eq!(stats.n, 1);
        assert_eq!(stats.sd, 0.0);
        assert_eq!(stats.cv_pct, 0.0);
        assert_eq!(stats.p50, 5.0);
        assert_eq!(stats.median_ci_pct, 0.0);
    }

    #[test]
    fn stats_carry_the_bootstrap_median_ci() {
        let samples = [1.0, 2.0, 3.0, 4.0, 10.0];
        let stats = MetricStats::from_samples(&samples).expect("non-empty");
        let expected =
            bootstrap_median_ci_pct(&samples, BOOTSTRAP_RESAMPLES, BOOTSTRAP_SEED).expect("ci");
        assert_eq!(stats.median_ci_pct, expected);
    }

    #[test]
    fn stats_empty_sample_is_none() {
        assert!(MetricStats::from_samples(&[]).is_none());
    }

    #[test]
    fn validate_accepts_finite_stats() {
        let stats = MetricStats::from_samples(&[1.0, 2.0, 3.0]).expect("non-empty");
        assert!(stats.validate().is_ok());
    }

    #[test]
    fn validate_rejects_non_finite_stats() {
        let mut stats = MetricStats::from_samples(&[1.0, 2.0, 3.0]).expect("non-empty");
        stats.p50 = f64::NAN;
        assert!(stats.validate().is_err());
        stats.p50 = 2.0;
        stats.cv_pct = f64::INFINITY;
        assert!(stats.validate().is_err());
        stats.cv_pct = 0.0;
        stats.median_ci_pct = f64::NAN;
        assert!(stats.validate().is_err());
    }

    #[test]
    fn non_finite_samples_produce_invalid_stats() {
        let stats = MetricStats::from_samples(&[1.0, f64::NAN, 3.0]).expect("non-empty");
        assert!(stats.validate().is_err());
    }

    #[test]
    fn bootstrap_median_ci_is_deterministic_for_a_seed() {
        let samples = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
        let first = bootstrap_median_ci_pct(&samples, 2_000, 7).expect("ci");
        let second = bootstrap_median_ci_pct(&samples, 2_000, 7).expect("ci");
        assert_eq!(first, second);
        // A different seed is still a valid CI, not a different statistic.
        let other = bootstrap_median_ci_pct(&samples, 2_000, 8).expect("ci");
        assert!(other.is_finite() && other > 0.0);
    }

    #[test]
    fn bootstrap_median_ci_of_a_constant_sample_is_zero() {
        assert_eq!(bootstrap_median_ci_pct(&[5.0; 10], 1_000, 1), Some(0.0));
        assert_eq!(
            bootstrap_median_ci_pct(&[0.0; 4], 1_000, 1),
            Some(0.0),
            "a constant zero sample has zero width, not a division by zero"
        );
    }

    #[test]
    fn bootstrap_median_ci_of_an_empty_sample_is_none() {
        assert_eq!(bootstrap_median_ci_pct(&[], 1_000, 1), None);
        assert_eq!(bootstrap_median_ci_pct(&[1.0], 0, 1), None);
    }

    #[test]
    fn bootstrap_median_ci_single_sample_is_zero() {
        // With one sample every resample is that sample: no spread is
        // observable. The gate's min-runs rule still rejects n < 3 runs.
        assert_eq!(bootstrap_median_ci_pct(&[42.0], 1_000, 1), Some(0.0));
    }

    #[test]
    fn bootstrap_median_ci_of_a_skewed_sample_is_positive() {
        let skewed = [
            1.0, 1.0, 1.0, 2.0, 3.0, 5.0, 8.0, 13.0, 21.0, 34.0, 55.0, 89.0,
        ];
        let ci = bootstrap_median_ci_pct(&skewed, BOOTSTRAP_RESAMPLES, BOOTSTRAP_SEED).expect("ci");
        assert!(
            ci.is_finite() && ci > 0.0,
            "skewed sample CI must be positive, got {ci}"
        );
    }

    #[test]
    fn bootstrap_median_ci_shrinks_with_n() {
        // The same deterministic spread at three sample sizes: more samples
        // must mean a tighter median.
        let value = |i: usize| ((i * 37) % 100) as f64 + 1.0;
        let sample = |n: usize| -> Vec<f64> { (0..n).map(value).collect() };
        let ci = |n: usize| {
            bootstrap_median_ci_pct(&sample(n), BOOTSTRAP_RESAMPLES, BOOTSTRAP_SEED).expect("ci")
        };
        let (small, medium, large) = (ci(8), ci(32), ci(128));
        assert!(
            large < medium && medium < small,
            "median CI must shrink with n: n=8 {small:.2}%, n=32 {medium:.2}%, n=128 {large:.2}%"
        );
    }
}
