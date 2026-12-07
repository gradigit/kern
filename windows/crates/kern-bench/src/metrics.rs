//! Sample statistics for the benchmark harness.
//!
//! Percentiles use the R type-7 estimator: the 0-based rank `(n - 1) * p` is
//! linearly interpolated between the two neighbouring order statistics. This
//! is the same definition the macOS Kern benchmark tooling uses, so numbers
//! from the two harnesses are directly comparable.

use serde::{Deserialize, Serialize};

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
    }

    #[test]
    fn stats_single_sample_has_zero_sd() {
        let stats = MetricStats::from_samples(&[5.0]).expect("non-empty");
        assert_eq!(stats.n, 1);
        assert_eq!(stats.sd, 0.0);
        assert_eq!(stats.cv_pct, 0.0);
        assert_eq!(stats.p50, 5.0);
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
    }

    #[test]
    fn non_finite_samples_produce_invalid_stats() {
        let stats = MetricStats::from_samples(&[1.0, f64::NAN, 3.0]).expect("non-empty");
        assert!(stats.validate().is_err());
    }
}
