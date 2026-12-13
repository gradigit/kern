//! Command-line parsing.
//!
//! The flag set is small and stable, so it is parsed by hand instead of
//! pulling in an argument-parsing dependency.

use std::path::PathBuf;

use crate::gate::DEFAULT_MAX_CV_PCT;
use crate::report::GatePolicy;

pub const DEFAULT_RUNS: usize = 5;
pub const DEFAULT_WARMUP: usize = 1;
pub const DEFAULT_THRESHOLD_PCT: f64 = 10.0;
/// Upper bound on `--runs`: a typo must be a usage error, not an hours-long
/// run (or an allocation failure).
pub const MAX_RUNS: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub runs: usize,
    pub warmup: usize,
    pub json: bool,
    pub save_baseline: Option<PathBuf>,
    pub baseline: Option<PathBuf>,
    /// `None` when `--threshold` was not given.
    pub threshold_pct: Option<f64>,
    /// Variance-gate CV threshold; diagnostic override of the claim-safe
    /// default.
    pub max_cv_pct: f64,
    /// Which variance policy decides the gate.
    pub gate_policy: GatePolicy,
}

pub fn usage() -> &'static str {
    "\
kern-bench - claim-safe benchmark harness for the portable Kern core

USAGE:
    kern-bench [OPTIONS]

OPTIONS:
    --runs N                 measured runs per metric, 1..=10000 (default: 5)
    --warmup N               warmup runs discarded before measuring (default: 1)
    --json                   print the machine-readable report instead of the table
    --save-baseline PATH     write the report JSON to PATH as a baseline
    --baseline PATH          compare against a saved baseline
    --threshold PCT          p50 regression threshold in percent (default: 10;
                             requires --baseline)
    --max-cv PCT            variance-gate CV threshold in percent (default: 10;
                             diagnostic only -- claim-safe runs use the default)
    --gate-policy POLICY     variance policy: `strict` (CV gate, default) or
                             `median` (95% bootstrap CI of the median, 5% max)
    -h, --help               print this help

ENVIRONMENT:
    KERN_BENCH_FIXTURE       fixture path (absolute or repository-relative)

EXIT CODES:
    0  pass
    1  variance gate failed, regression detected, or edit equivalence mismatch
    2  usage, I/O, baseline or JSON error"
}

/// `Ok(None)` means help was requested.
pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let args: Vec<String> = args.into_iter().collect();
    let mut options = Options {
        runs: DEFAULT_RUNS,
        warmup: DEFAULT_WARMUP,
        json: false,
        save_baseline: None,
        baseline: None,
        threshold_pct: None,
        max_cv_pct: DEFAULT_MAX_CV_PCT,
        gate_policy: GatePolicy::StrictCv,
    };

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-h" | "--help" => return Ok(None),
            "--json" => {
                options.json = true;
                index += 1;
            }
            "--runs" => {
                let value = take_value(&args, &mut index, "--runs")?;
                options.runs = parse_usize("--runs", &value)?;
                if options.runs == 0 {
                    return Err("--runs must be at least 1".to_string());
                }
                if options.runs > MAX_RUNS {
                    return Err(format!("--runs must be at most {MAX_RUNS}"));
                }
            }
            "--warmup" => {
                let value = take_value(&args, &mut index, "--warmup")?;
                options.warmup = parse_usize("--warmup", &value)?;
            }
            "--save-baseline" => {
                let value = take_value(&args, &mut index, "--save-baseline")?;
                options.save_baseline = Some(PathBuf::from(value));
            }
            "--baseline" => {
                let value = take_value(&args, &mut index, "--baseline")?;
                options.baseline = Some(PathBuf::from(value));
            }
            "--threshold" => {
                let value = take_value(&args, &mut index, "--threshold")?;
                options.threshold_pct = Some(parse_percent("--threshold", &value)?);
            }
            "--max-cv" => {
                let value = take_value(&args, &mut index, "--max-cv")?;
                options.max_cv_pct = parse_percent("--max-cv", &value)?;
            }
            "--gate-policy" => {
                let value = take_value(&args, &mut index, "--gate-policy")?;
                options.gate_policy = parse_gate_policy(&value)?;
            }
            other => {
                return Err(format!("unknown argument `{other}` (see --help)"));
            }
        }
    }

    if options.threshold_pct.is_some() && options.baseline.is_none() {
        return Err("--threshold requires --baseline".to_string());
    }

    Ok(Some(options))
}

/// Consume the value after a flag and advance past it.
fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    *index += 1;
    let value = args
        .get(*index)
        .cloned()
        .ok_or_else(|| format!("{flag} requires a value"))?;
    *index += 1;
    Ok(value)
}

fn parse_usize(flag: &str, value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|_| format!("{flag} expects a non-negative integer, got `{value}`"))
}

fn parse_percent(flag: &str, value: &str) -> Result<f64, String> {
    let parsed = value
        .parse::<f64>()
        .map_err(|_| format!("{flag} expects a number, got `{value}`"))?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(format!(
            "{flag} must be a finite non-negative percent, got `{value}`"
        ));
    }
    Ok(parsed)
}

fn parse_gate_policy(value: &str) -> Result<GatePolicy, String> {
    match value {
        "strict" => Ok(GatePolicy::StrictCv),
        "median" => Ok(GatePolicy::MedianPrecision),
        other => Err(format!(
            "--gate-policy expects `strict` or `median`, got `{other}`"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Option<Options>, String> {
        parse(args.iter().map(|arg| arg.to_string()))
    }

    #[test]
    fn defaults() {
        let options = parse_args(&[]).expect("parses").expect("not help");
        assert_eq!(options.runs, DEFAULT_RUNS);
        assert_eq!(options.warmup, DEFAULT_WARMUP);
        assert!(!options.json);
        assert_eq!(options.save_baseline, None);
        assert_eq!(options.baseline, None);
        assert_eq!(options.threshold_pct, None);
        assert_eq!(options.max_cv_pct, DEFAULT_MAX_CV_PCT);
        assert_eq!(options.gate_policy, GatePolicy::StrictCv);
    }

    #[test]
    fn parses_every_flag() {
        let options = parse_args(&[
            "--runs",
            "3",
            "--warmup",
            "1",
            "--json",
            "--save-baseline",
            "/tmp/opencode/base.json",
            "--baseline",
            "/tmp/opencode/base.json",
            "--threshold",
            "5.5",
            "--max-cv",
            "25",
            "--gate-policy",
            "median",
        ])
        .expect("parses")
        .expect("not help");
        assert_eq!(options.runs, 3);
        assert_eq!(options.warmup, 1);
        assert!(options.json);
        assert_eq!(
            options.save_baseline,
            Some(PathBuf::from("/tmp/opencode/base.json"))
        );
        assert_eq!(
            options.baseline,
            Some(PathBuf::from("/tmp/opencode/base.json"))
        );
        assert_eq!(options.threshold_pct, Some(5.5));
        assert_eq!(options.max_cv_pct, 25.0);
        assert_eq!(options.gate_policy, GatePolicy::MedianPrecision);
    }

    #[test]
    fn gate_policy_accepts_strict_and_median_only() {
        let strict = parse_args(&["--gate-policy", "strict"])
            .expect("parses")
            .expect("not help");
        assert_eq!(strict.gate_policy, GatePolicy::StrictCv);
        for invalid in ["", "Strict", "cv", "median-precision", "0"] {
            assert!(
                parse_args(&["--gate-policy", invalid]).is_err(),
                "`{invalid}` must be a usage error"
            );
        }
        assert!(parse_args(&["--gate-policy"]).is_err(), "missing value");
    }

    #[test]
    fn warmup_zero_is_allowed() {
        let options = parse_args(&["--warmup", "0"])
            .expect("parses")
            .expect("not help");
        assert_eq!(options.warmup, 0);
    }

    #[test]
    fn runs_upper_bound_is_enforced() {
        assert!(parse_args(&["--runs", "10000"]).is_ok());
        assert!(parse_args(&["--runs", "10001"]).is_err());
    }

    #[test]
    fn help_returns_none() {
        assert!(parse_args(&["--help"]).expect("parses").is_none());
        assert!(parse_args(&["-h"]).expect("parses").is_none());
    }

    #[test]
    fn missing_value_is_an_error() {
        assert!(parse_args(&["--runs"]).is_err());
        assert!(parse_args(&["--baseline"]).is_err());
    }

    #[test]
    fn zero_runs_is_an_error() {
        assert!(parse_args(&["--runs", "0"]).is_err());
    }

    #[test]
    fn threshold_requires_baseline() {
        assert!(parse_args(&["--threshold", "5"]).is_err());
        assert!(parse_args(&["--threshold", "5", "--baseline", "base.json"]).is_ok());
    }

    #[test]
    fn bad_numbers_are_errors() {
        assert!(parse_args(&["--runs", "three"]).is_err());
        assert!(parse_args(&["--warmup", "-1"]).is_err());
        assert!(parse_args(&["--threshold", "abc", "--baseline", "b.json"]).is_err());
        assert!(parse_args(&["--threshold", "-5", "--baseline", "b.json"]).is_err());
        assert!(parse_args(&["--threshold", "inf", "--baseline", "b.json"]).is_err());
        assert!(parse_args(&["--max-cv", "abc"]).is_err());
        assert!(parse_args(&["--max-cv", "-1"]).is_err());
        assert!(parse_args(&["--max-cv", "inf"]).is_err());
    }

    #[test]
    fn unknown_argument_is_an_error() {
        assert!(parse_args(&["--fast"]).is_err());
        assert!(parse_args(&["fixture.md"]).is_err());
    }
}
