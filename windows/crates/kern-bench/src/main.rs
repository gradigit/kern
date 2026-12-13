//! Claim-safe benchmark harness for the portable Kern core.
//!
//! Every run records the fixture SHA-256 and the environment, warms up,
//! takes N measured samples per metric, and reports R type-7 percentiles
//! with a variance gate (CV by default, or the opt-in median-precision
//! policy). `--baseline` turns the run into a regression gate;
//! `--save-baseline` writes the baseline file.
//!
//! Exit codes: 0 pass, 1 gate/regression/equivalence failure, 2 error.

#![forbid(unsafe_code)]

mod bench;
mod cli;
mod env;
mod gate;
mod metrics;
mod report;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use metrics::MetricStats;
use report::{
    BenchConfig, BenchReport, DocumentRecord, FixtureRecord, MEASUREMENT_MODE, SCHEMA_VERSION, TOOL,
};

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("kern-bench: error: {message}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let options = match cli::parse(std::env::args().skip(1))? {
        Some(options) => options,
        None => {
            write_stdout(cli::usage())?;
            return Ok(ExitCode::SUCCESS);
        }
    };

    let root = env::repo_root()?;
    let (fixture_path, fixture_label) = env::fixture_path(&root);
    let fixture_bytes = fs::read(&fixture_path)
        .map_err(|err| format!("failed to read fixture {}: {err}", fixture_path.display()))?;
    let fixture_sha256 = env::sha256_hex(&fixture_bytes);
    let text = String::from_utf8(fixture_bytes).map_err(|err| {
        format!(
            "fixture {} is not valid UTF-8: {err}",
            fixture_path.display()
        )
    })?;

    let metric_names: Vec<&str> = bench::Metric::ALL
        .iter()
        .map(|metric| metric.name())
        .collect();

    // Fail fast on an unusable baseline: validating after the run would
    // waste the whole measurement.
    let baseline = match &options.baseline {
        Some(path) => {
            let raw = fs::read_to_string(path)
                .map_err(|err| format!("failed to read baseline {}: {err}", path.display()))?;
            let baseline = BenchReport::from_json(&raw)?;
            gate::validate_baseline(
                &baseline,
                &fixture_sha256,
                bench::EDITS,
                bench::EDIT_SEED,
                &metric_names,
            )
            .map_err(|err| format!("baseline {}: {err}", path.display()))?;
            Some(baseline)
        }
        None => None,
    };

    let workload = bench::Workload::new(text, bench::EDITS, bench::EDIT_SEED);
    let environment = env::capture_environment(&root);

    // Warmup passes are discarded: they pay allocator and branch-predictor
    // warmup so the measured samples are not dominated by first-run effects.
    for _ in 0..options.warmup {
        workload.run_once()?;
    }

    let mut samples: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    let mut repetitions: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    for _ in 0..options.runs {
        for sample in workload.run_once()? {
            let name = sample.metric.name();
            samples
                .entry(name)
                .or_default()
                .push(sample.duration.as_secs_f64() * 1000.0);
            repetitions
                .entry(name.to_string())
                .or_default()
                .push(sample.repetitions);
        }
    }

    let mut metric_stats: BTreeMap<String, MetricStats> = BTreeMap::new();
    for (name, values) in samples {
        let stats = MetricStats::from_samples(&values)
            .ok_or_else(|| format!("no samples recorded for `{name}`"))?;
        stats.validate().map_err(|err| format!("{name}: {err}"))?;
        metric_stats.insert(name.to_string(), stats);
    }

    let variance_gate = gate::variance_gate(
        &metric_stats,
        options.runs,
        options.max_cv_pct,
        options.gate_policy,
    );

    let mut report = BenchReport {
        schema_version: SCHEMA_VERSION,
        tool: TOOL.to_string(),
        generated_unix_s: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0),
        measurement_mode: MEASUREMENT_MODE.to_string(),
        fixture: FixtureRecord {
            path: fixture_label,
            sha256: fixture_sha256,
            bytes: workload.doc_bytes,
        },
        document: DocumentRecord {
            bytes: workload.doc_bytes,
            chars: workload.doc_chars,
            lines: workload.doc_lines,
            parse_events: workload.parse_events,
        },
        environment,
        config: BenchConfig {
            runs: options.runs,
            warmup: options.warmup,
            edits: bench::EDITS,
            edit_seed: bench::EDIT_SEED,
            batch_budget_ms: bench::min_batch().as_millis() as u64,
        },
        edit_equivalence: workload.equivalence,
        metrics: metric_stats,
        batch_repetitions: repetitions,
        variance_gate,
        baseline: None,
    };

    if let (Some(path), Some(baseline)) = (&options.baseline, &baseline) {
        let comparison = gate::compare_baseline(
            baseline,
            &report,
            &path.display().to_string(),
            options.threshold_pct.unwrap_or(cli::DEFAULT_THRESHOLD_PCT),
        )?;
        report.baseline = Some(comparison);
    }

    let output = if options.json {
        format!("{}\n", report.to_json_pretty()?)
    } else {
        report.table()
    };
    write_stdout(&output)?;

    // A baseline must describe a claim-safe run: never persist one from a
    // failed gate or a failed equivalence check.
    if let Some(path) = &options.save_baseline {
        if report.variance_gate.passed && report.edit_equivalence {
            fs::write(path, report.to_json_pretty()?)
                .map_err(|err| format!("failed to write baseline {}: {err}", path.display()))?;
        } else {
            eprintln!(
                "kern-bench: not saving baseline {}: the run failed its variance gate \
                 or edit-equivalence check",
                path.display()
            );
        }
    }

    let failed = !report.variance_gate.passed
        || !report.edit_equivalence
        || report
            .baseline
            .as_ref()
            .is_some_and(|baseline| !baseline.passed);
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

/// Write to stdout, treating a closed pipe (`kern-bench ... | head`) as
/// success instead of panicking on `EPIPE`.
fn write_stdout(text: &str) -> Result<(), String> {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    match lock.write_all(text.as_bytes()).and_then(|()| lock.flush()) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(err) => Err(format!("failed to write output: {err}")),
    }
}
