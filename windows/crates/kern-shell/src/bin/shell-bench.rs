//! Headless shell benchmark: the app's event and paint paths on a fixture.
//!
//! Rows (all on `App<MockMetrics>`, no window, no GDI):
//!
//! - `open_to_first_layout_ms`: open the fixture and build the first frame.
//! - `command_mix_ms`: a fixed key/text script applied to a freshly opened app.
//! - `find_query_ms`: open find, set a query and walk to the first match.
//! - `decoration_sweep_ms`: paint a fixed number of pages spread over the
//!   whole document (the decoration work only, scrolling excluded).
//!
//! Every report carries the fixture SHA-256 and the environment (OS, arch,
//! CPUs, toolchain, git state), what the rows actually did (preconditions),
//! per-metric `n/min/max/p50/p95/p99/mean/sd/cv_pct` over the measured runs (R
//! type-7 percentiles, like `kern-bench`), and a variance gate (`n >= 3`,
//! `CV <= 10%`). `cv_pct` is `null` when a single sample cannot estimate it -
//! never `0`, which would read as perfectly stable.
//!
//! These are **headless MockMetrics** numbers: they describe the state machine
//! and the paint plan, never the Windows host's GDI/DirectWrite cost.
//!
//! Exit codes: 0 pass, 1 variance gate failed (the report is still printed),
//! 2 error. `--json` prints the machine-readable report.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kern_shell::{App, Event};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Tool name recorded in every report.
const TOOL: &str = "shell-bench";
/// Report schema version (bumped on a breaking field change).
const SCHEMA_VERSION: u32 = 1;
/// What kind of numbers these are: in-process, after warmup, headless.
const MEASUREMENT_MODE: &str = "headless-mock-metrics";
/// Default fixture, the same one `kern-bench` measures.
const DEFAULT_FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";
/// Fixture override, shared with `kern-bench`.
const FIXTURE_ENV: &str = "KERN_BENCH_FIXTURE";
/// Client width of every measured app, in pixels.
const WIDTH: f32 = 1000.0;
/// Client height of every measured app, in pixels.
const HEIGHT: f32 = 800.0;
/// Pages painted by the decoration sweep.
const SWEEP_PAGES: usize = 20;
/// Query typed by the find row.
const FIND_QUERY: &str = "the";
/// Times the command script is applied per sample.
const MIX_STEPS: usize = 20;
/// Default measured runs.
const DEFAULT_RUNS: usize = 10;
/// Default discarded warmup runs.
const DEFAULT_WARMUP: usize = 2;
/// Upper bound of `--runs`/`--warmup`: a typo must be a usage error, not an
/// hours-long run (the same bound as `kern-bench`).
const MAX_RUNS: usize = 10_000;
/// Fewer measured runs than this cannot estimate variance.
const MIN_GATE_RUNS: usize = 3;
/// Largest coefficient of variation a gated row may show, in percent.
const MAX_CV_PCT: f64 = 10.0;
/// Runs needed before anything may be used as a claim (the packet's floor).
const CLAIM_FLOOR: usize = 50;

fn main() -> std::process::ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            print!("{}", usage());
            return std::process::ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("{TOOL}: error: {message}");
            return std::process::ExitCode::from(2);
        }
    };
    let report = match run(&options) {
        Ok(report) => report,
        Err(message) => {
            eprintln!("{TOOL}: error: {message}");
            return std::process::ExitCode::from(2);
        }
    };
    let output = if options.json {
        match report.to_json() {
            Ok(json) => json,
            Err(message) => {
                eprintln!("{TOOL}: error: {message}");
                return std::process::ExitCode::from(2);
            }
        }
    } else {
        report.table()
    };
    print!("{output}");
    if report.variance_gate.passed {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::from(1)
    }
}

// -- options ---------------------------------------------------------------

/// What one invocation asks for.
#[derive(Debug, Clone, PartialEq)]
struct Options {
    /// Fixture override (else `KERN_BENCH_FIXTURE`, else the default).
    fixture: Option<PathBuf>,
    /// Measured runs per row.
    runs: usize,
    /// Discarded runs per row.
    warmup: usize,
    /// Print the JSON report instead of the table.
    json: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fixture: None,
            runs: DEFAULT_RUNS,
            warmup: DEFAULT_WARMUP,
            json: false,
        }
    }
}

/// Parse the command line. `Ok(None)` means `--help` was asked for.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--json" => options.json = true,
            "--fixture" => {
                let value = args.next().ok_or("--fixture needs a path")?;
                options.fixture = Some(PathBuf::from(value));
            }
            "--runs" => {
                let value = args.next().ok_or("--runs needs a count")?;
                options.runs = count(&value, "--runs", 1)?;
            }
            "--warmup" => {
                let value = args.next().ok_or("--warmup needs a count")?;
                options.warmup = count(&value, "--warmup", 0)?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Some(options))
}

/// Parse a run count in `minimum..=MAX_RUNS`.
fn count(value: &str, flag: &str, minimum: usize) -> Result<usize, String> {
    let parsed: usize = value
        .parse()
        .map_err(|_| format!("{flag}: not a count: {value}"))?;
    if parsed < minimum {
        return Err(format!("{flag} must be at least {minimum}"));
    }
    if parsed > MAX_RUNS {
        return Err(format!("{flag} must be at most {MAX_RUNS}"));
    }
    Ok(parsed)
}

/// The `--help` text.
fn usage() -> String {
    format!(
        "{TOOL}: headless shell benchmark (App<MockMetrics>, no window)\n\
         \n\
         usage: {TOOL} [--fixture PATH] [--runs N] [--warmup N] [--json]\n\
         \n\
         --fixture PATH  markdown file to measure (default: {DEFAULT_FIXTURE},\n\
         or ${FIXTURE_ENV}); a relative path is resolved against the\n\
         repository root\n\
         --runs N        measured runs per row, 1..={MAX_RUNS} (default: {DEFAULT_RUNS})\n\
         --warmup N      discarded runs per row, 0..={MAX_RUNS} (default: {DEFAULT_WARMUP})\n\
         --json          print the JSON report instead of the table\n\
         \n\
         exit codes: 0 pass, 1 variance gate failed (report still printed), 2 error\n"
    )
}

// -- report ----------------------------------------------------------------

/// Which fixture was measured, identified by content.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct FixtureRecord {
    path: String,
    sha256: String,
    bytes: usize,
}

/// Machine and toolchain facts recorded with every run (provenance only).
#[derive(Debug, Clone, PartialEq, Serialize)]
struct EnvironmentRecord {
    os: String,
    arch: String,
    cpu_count: Option<usize>,
    rustc: Option<String>,
    cargo: Option<String>,
    git_commit: Option<String>,
    git_dirty: Option<bool>,
}

/// What was asked of the harness for this run.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct BenchConfig {
    runs: usize,
    warmup: usize,
    viewport_width: f32,
    viewport_height: f32,
    sweep_pages: usize,
    mix_steps: usize,
    find_query: String,
    claim_floor: usize,
}

/// What the rows actually did: evidence that each measured its question.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Preconditions {
    /// Matches of the find query in the fixture (a row over zero matches
    /// would measure nothing).
    find_matches: usize,
    /// Document bytes before and after one command-mix script: equal means
    /// the script's inserts and deletes (undo/redo) still balance.
    mix_bytes_before: usize,
    mix_bytes_after: usize,
    /// Distinct scroll offsets the decoration sweep painted.
    sweep_positions: usize,
}

/// Summary statistics for one row's samples (milliseconds).
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Stats {
    n: usize,
    min: f64,
    max: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    mean: f64,
    sd: f64,
    /// `None` when one sample cannot estimate variation - never a fake `0`.
    cv_pct: Option<f64>,
}

/// One row that failed the variance gate.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct VarianceFailure {
    row: String,
    /// CV when it exists; `null` for a single sample.
    cv_pct: Option<f64>,
    reason: String,
}

/// Verdict of the coefficient-of-variation gate.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct VarianceGate {
    max_cv_pct: f64,
    min_runs: usize,
    runs: usize,
    passed: bool,
    failures: Vec<VarianceFailure>,
    /// Run-level reasons the gate failed (e.g. too few measured runs).
    reasons: Vec<String>,
}

/// One complete shell benchmark report.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Report {
    schema_version: u32,
    tool: String,
    generated_unix_s: u64,
    measurement_mode: String,
    fixture: FixtureRecord,
    environment: EnvironmentRecord,
    config: BenchConfig,
    preconditions: Preconditions,
    metrics: BTreeMap<String, Stats>,
    variance_gate: VarianceGate,
    /// The gate passed and the run count clears the packet's claim floor:
    /// necessary, never sufficient, for a claim.
    claim_safe: bool,
}

impl Report {
    /// The pretty JSON form (the machine-readable output).
    fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self)
            .map_err(|err| format!("failed to serialize report: {err}"))
    }

    /// The human-readable table.
    fn table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "== {TOOL} ==");
        let _ = writeln!(
            out,
            "fixture = {} ({} bytes, sha256 {})",
            self.fixture.path, self.fixture.bytes, self.fixture.sha256
        );
        let env = &self.environment;
        let cpu_count = env
            .cpu_count
            .map(|count| count.to_string())
            .unwrap_or_else(|| "?".to_string());
        let rustc = env.rustc.as_deref().unwrap_or("?");
        let git = env.git_commit.as_deref().unwrap_or("?");
        let _ = writeln!(
            out,
            "environment = {} {}, cpus {cpu_count}, {rustc}, git {git}",
            env.os, env.arch
        );
        let _ = writeln!(
            out,
            "config = runs={} warmup={} viewport={}x{} mode={}",
            self.config.runs,
            self.config.warmup,
            self.config.viewport_width,
            self.config.viewport_height,
            self.measurement_mode
        );
        let pre = &self.preconditions;
        let _ = writeln!(
            out,
            "preconditions = find_matches={} mix_bytes={}->{} sweep_positions={}",
            pre.find_matches, pre.mix_bytes_before, pre.mix_bytes_after, pre.sweep_positions
        );
        let _ = writeln!(
            out,
            "{:<30} {:>3} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7}",
            "metric", "n", "p50", "p95", "p99", "mean", "sd", "cv%"
        );
        for (name, stats) in &self.metrics {
            let cv = stats
                .cv_pct
                .map(|cv| format!("{cv:.1}"))
                .unwrap_or_else(|| "n/a".to_string());
            let _ = writeln!(
                out,
                "{:<30} {:>3} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>7}",
                name, stats.n, stats.p50, stats.p95, stats.p99, stats.mean, stats.sd, cv
            );
        }
        let gate = &self.variance_gate;
        let _ = writeln!(
            out,
            "variance_gate = {} (CV <= {:.1}%, n >= {})",
            if gate.passed { "PASS" } else { "FAIL" },
            gate.max_cv_pct,
            gate.min_runs
        );
        for reason in &gate.reasons {
            let _ = writeln!(out, "  {reason}");
        }
        for failure in &gate.failures {
            let _ = writeln!(out, "  {}: {}", failure.row, failure.reason);
        }
        let claim_reason = if !gate.passed {
            "the variance gate failed"
        } else if self.config.runs < self.config.claim_floor {
            "fewer runs than the claim floor"
        } else {
            "the gate passed and the run count clears the floor"
        };
        let _ = writeln!(
            out,
            "claim_safe = {} ({} runs, floor {}; {claim_reason})",
            if self.claim_safe { "yes" } else { "no" },
            self.config.runs,
            self.config.claim_floor
        );
        out
    }
}

// -- statistics ------------------------------------------------------------

/// Percentile `p` in `0..=1` of an ascending sample, R type 7 (the estimator
/// `kern-bench` and the macOS tooling use, so numbers compare).
fn percentile(sorted: &[f64], p: f64) -> f64 {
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

/// Summary statistics of one row's samples (milliseconds).
///
/// This duplicates `kern-bench/src/metrics.rs` on purpose: `kern-bench` is a
/// binary crate and this unit may not change it. The percentile tests below
/// replay `kern-bench`'s hand-computed vectors, so the two copies cannot drift
/// silently; extracting a shared library is the real fix.
fn stats(samples: &[f64]) -> Option<Stats> {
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
    Some(Stats {
        n,
        min: sorted[0],
        max: sorted[n - 1],
        p50: percentile(&sorted, 0.50),
        p95: percentile(&sorted, 0.95),
        p99: percentile(&sorted, 0.99),
        mean,
        sd,
        // One sample has no spread estimate: `0` would claim perfect
        // stability. Two samples have a spread but no usable CV.
        cv_pct: (n > 1 && mean > 0.0).then(|| sd / mean * 100.0),
    })
}

/// The variance gate: at least [`MIN_GATE_RUNS`] runs and every row's CV at
/// most [`MAX_CV_PCT`].
fn variance_gate(metrics: &BTreeMap<String, Stats>, runs: usize) -> VarianceGate {
    let mut gate = VarianceGate {
        max_cv_pct: MAX_CV_PCT,
        min_runs: MIN_GATE_RUNS,
        runs,
        passed: true,
        failures: Vec::new(),
        reasons: Vec::new(),
    };
    if runs < MIN_GATE_RUNS {
        gate.reasons.push(format!(
            "{runs} measured run(s) < {MIN_GATE_RUNS}: cv_pct is not meaningful"
        ));
    } else {
        for (row, stats) in metrics {
            match stats.cv_pct {
                Some(cv) if cv <= MAX_CV_PCT => {}
                Some(cv) => gate.failures.push(VarianceFailure {
                    row: row.clone(),
                    cv_pct: Some(cv),
                    reason: format!("CV {cv:.1}% > {MAX_CV_PCT}%"),
                }),
                None => gate.failures.push(VarianceFailure {
                    row: row.clone(),
                    cv_pct: None,
                    reason: "no CV from one sample".to_string(),
                }),
            }
        }
    }
    gate.passed = gate.reasons.is_empty() && gate.failures.is_empty();
    gate
}

// -- environment -----------------------------------------------------------

/// Repository root: nearest ancestor of this crate with `test-fixtures/`.
fn repo_root() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| dir.join("test-fixtures").is_dir())
        .map(Path::to_path_buf)
}

/// Lowercase hex SHA-256 of `bytes`.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Capture the environment; toolchain and git fields are best effort.
fn capture_environment() -> EnvironmentRecord {
    let root = repo_root();
    EnvironmentRecord {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_count: std::thread::available_parallelism()
            .ok()
            .map(|count| count.get()),
        rustc: command_line("rustc", &["--version"]),
        cargo: command_line("cargo", &["--version"]),
        git_commit: root
            .as_deref()
            .and_then(|root| git(root, &["rev-parse", "HEAD"])),
        git_dirty: root
            .as_deref()
            .and_then(|root| git(root, &["status", "--porcelain"]))
            .map(|out| !out.is_empty()),
    }
}

/// First stdout line of `program args`, trimmed; `None` if it cannot run.
fn command_line(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

/// One git command's trimmed stdout, or `None`.
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// -- rows ------------------------------------------------------------------

/// Resolve a fixture value (flag or environment) with the one rule: an
/// absolute path stays, a relative one is joined to the repository root.
fn resolve_fixture(value: &OsStr, root: Option<&Path>) -> (PathBuf, String) {
    let path = match root {
        Some(root) => root.join(PathBuf::from(value)),
        None => PathBuf::from(value),
    };
    (path, value.to_string_lossy().into_owned())
}

/// Resolve the fixture path: the flag, then the environment, then the
/// repository default.
fn fixture_path(options: &Options) -> Result<(PathBuf, String), String> {
    let root = repo_root();
    if let Some(path) = &options.fixture {
        return Ok(resolve_fixture(path.as_os_str(), root.as_deref()));
    }
    if let Some(value) = std::env::var_os(FIXTURE_ENV) {
        if !value.is_empty() {
            return Ok(resolve_fixture(&value, root.as_deref()));
        }
    }
    let root = root.ok_or_else(|| {
        format!(
            "could not find a repo root with a test-fixtures/ directory above {DEFAULT_FIXTURE}"
        )
    })?;
    Ok((root.join(DEFAULT_FIXTURE), DEFAULT_FIXTURE.to_string()))
}

/// Open the fixture with the headless metrics.
fn open_app(path: &Path) -> Result<App<MockMetrics>, String> {
    App::open(MockMetrics::monospace(), path, WIDTH, HEIGHT)
        .map_err(|err| format!("failed to open {}: {err}", path.display()))
}

/// Milliseconds since `start`.
fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

/// Open the fixture and build the first frame: the layout a user sees on
/// window creation, including the paint plan.
fn open_to_first_layout(path: &Path) -> Result<f64, String> {
    let start = Instant::now();
    let app = open_app(path)?;
    let _plan = app.paint_plan();
    Ok(elapsed_ms(start))
}

/// The fixed key/text script of the command mix: inserts and deletes balance
/// (the delete removes the inserted char, undo/redo returns), so the document
/// size is stable and the script can repeat.
fn mix_script() -> Vec<Event> {
    vec![
        Event::Text("x".to_string()),
        Event::Key(KeyEvent::new(Key::Left)),
        Event::Key(KeyEvent::new(Key::Right)),
        Event::Key(KeyEvent::new(Key::Backspace)),
        Event::Key(KeyEvent::new(Key::Down)),
        Event::Key(KeyEvent::new(Key::Up)),
        Event::Key(KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL)),
        Event::Key(KeyEvent::new(Key::Char('y')).with(Modifiers::CTRL)),
    ]
}

/// Apply the command script [`MIX_STEPS`] times to a fresh app, recording the
/// time each script event class took (printed to stderr).
fn command_mix(path: &Path) -> Result<f64, String> {
    let mut app = open_app(path)?;
    let script = mix_script();
    let mut per_event = [0.0f64; 8];
    let start = Instant::now();
    for _ in 0..MIX_STEPS {
        for (event_index, event) in script.iter().enumerate() {
            let event_start = Instant::now();
            let _effects = app.handle(event.clone());
            per_event[event_index] += event_start.elapsed().as_secs_f64() * 1000.0;
        }
    }
    let total = elapsed_ms(start);
    // Per-event attribution is opt-in so the bench contract (empty stderr on
    // success, one JSON document on stdout) stays intact for callers.
    if std::env::var_os("KERN_BENCH_MIX_ATTRIBUTION").is_some() {
        let names = [
            "text",
            "left",
            "right",
            "backspace",
            "down",
            "up",
            "undo",
            "redo",
        ];
        for (name, ms) in names.iter().zip(per_event) {
            eprintln!("mix/{name:<10} {ms:9.2} ms total over {MIX_STEPS} steps");
        }
    }
    Ok(total)
}

/// Open find, type the query and walk to the first match.
fn find_query(path: &Path) -> Result<f64, String> {
    let mut app = open_app(path)?;
    let _setup = app.handle(Event::FindOpen);
    let start = Instant::now();
    let _query = app.handle(Event::FindQueryChanged(FIND_QUERY.to_string()));
    let _next = app.handle(Event::FindNext);
    Ok(elapsed_ms(start))
}

/// Paint [`SWEEP_PAGES`] pages spread over the document.
///
/// Returns the summed paint-plan time (the scroll between pages is outside
/// the measurement) and the number of distinct scroll offsets painted.
fn sweep_pages(app: &mut App<MockMetrics>) -> (Duration, usize) {
    let viewport = app.state().viewport_height();
    let span = (app.document_height() - viewport).max(0.0);
    let step = if SWEEP_PAGES > 1 {
        span / (SWEEP_PAGES - 1) as f32
    } else {
        0.0
    };
    let mut painted = Duration::ZERO;
    let mut positions = BTreeSet::new();
    for _ in 0..SWEEP_PAGES {
        positions.insert(app.state().scroll().to_bits());
        let start = Instant::now();
        let _plan = app.paint_plan();
        painted += start.elapsed();
        if step > 0.0 {
            let _scroll = app.handle(Event::Wheel(step));
        }
    }
    (painted, positions.len())
}

/// The decoration sweep row: open and paint [`SWEEP_PAGES`] viewports.
fn decoration_sweep(path: &Path) -> Result<f64, String> {
    let mut app = open_app(path)?;
    let (painted, _positions) = sweep_pages(&mut app);
    Ok(painted.as_secs_f64() * 1000.0)
}

/// One named row.
type Row = (&'static str, fn(&Path) -> Result<f64, String>);

/// Every row, in report order.
const ROWS: [Row; 4] = [
    ("open_to_first_layout_ms", open_to_first_layout),
    ("command_mix_ms", command_mix),
    ("find_query_ms", find_query),
    ("decoration_sweep_ms", decoration_sweep),
];

/// What each row actually did, checked once before the measured runs.
///
/// A row whose precondition fails is an error, not a normal-looking number:
/// a fixture without the find query, or a keymap whose undo/redo no longer
/// balances the mix, would silently measure something else.
fn preconditions(path: &Path) -> Result<Preconditions, String> {
    let mut app = open_app(path)?;
    let _ = app.handle(Event::FindOpen);
    let _ = app.handle(Event::FindQueryChanged(FIND_QUERY.to_string()));
    let find_matches = app.find().map_or(0, |find| find.match_count());
    if find_matches == 0 {
        return Err(format!(
            "the fixture has no match for {FIND_QUERY:?}: the find row would measure nothing"
        ));
    }

    let mut app = open_app(path)?;
    let mix_bytes_before = app.text().len();
    for event in mix_script() {
        let _ = app.handle(event);
    }
    let mix_bytes_after = app.text().len();
    if mix_bytes_before != mix_bytes_after {
        return Err(format!(
            "the command mix changed the document size ({mix_bytes_before} -> \
             {mix_bytes_after}): the keymap's undo/redo no longer balances the script"
        ));
    }

    let mut app = open_app(path)?;
    let (_painted, sweep_positions) = sweep_pages(&mut app);

    Ok(Preconditions {
        find_matches,
        mix_bytes_before,
        mix_bytes_after,
        sweep_positions,
    })
}

// -- run -------------------------------------------------------------------

/// Measure every row and assemble the report.
fn run(options: &Options) -> Result<Report, String> {
    let (path, label) = fixture_path(options)?;
    let bytes = std::fs::read(&path)
        .map_err(|err| format!("failed to read fixture {}: {err}", path.display()))?;
    let fixture = FixtureRecord {
        path: label,
        sha256: sha256_hex(&bytes),
        bytes: bytes.len(),
    };
    let preconditions = preconditions(&path)?;

    let mut metrics = BTreeMap::new();
    for (name, row) in ROWS {
        for _ in 0..options.warmup {
            let _ = row(&path)?;
        }
        let mut samples = Vec::with_capacity(options.runs);
        for _ in 0..options.runs {
            samples.push(row(&path)?);
        }
        let stats = stats(&samples).ok_or_else(|| format!("no samples recorded for `{name}`"))?;
        for value in [
            stats.min, stats.max, stats.p50, stats.p95, stats.p99, stats.mean, stats.sd,
        ] {
            if !value.is_finite() {
                return Err(format!("`{name}` produced a non-finite statistic"));
            }
        }
        metrics.insert(name.to_string(), stats);
    }

    let variance_gate = variance_gate(&metrics, options.runs);
    Ok(Report {
        schema_version: SCHEMA_VERSION,
        tool: TOOL.to_string(),
        generated_unix_s: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0),
        measurement_mode: MEASUREMENT_MODE.to_string(),
        fixture,
        environment: capture_environment(),
        config: BenchConfig {
            runs: options.runs,
            warmup: options.warmup,
            viewport_width: WIDTH,
            viewport_height: HEIGHT,
            sweep_pages: SWEEP_PAGES,
            mix_steps: MIX_STEPS,
            find_query: FIND_QUERY.to_string(),
            claim_floor: CLAIM_FLOOR,
        },
        preconditions,
        claim_safe: variance_gate.passed && options.runs >= CLAIM_FLOOR,
        metrics,
        variance_gate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hand-computed R type-7 values, the exact vectors `kern-bench`'s
    /// metrics tests use: the two copies of the estimator are cross-checked
    /// against the same expected numbers.
    #[test]
    fn percentile_matches_kern_bench_vectors() {
        let even = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(percentile(&even, 0.0), 1.0);
        assert_eq!(percentile(&even, 0.50), 2.5);
        assert!((percentile(&even, 0.95) - 3.85).abs() < 1e-12);
        assert!((percentile(&even, 0.99) - 3.97).abs() < 1e-12);
        assert_eq!(percentile(&even, 1.0), 4.0);
        let odd = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&odd, 0.50), 3.0);
        assert!((percentile(&odd, 0.95) - 4.8).abs() < 1e-12);
        assert_eq!(percentile(&[10.0, 20.0], 0.50), 15.0);
        assert_eq!(percentile(&[7.0], 0.99), 7.0);
    }

    #[test]
    fn stats_are_finite_and_ordered() {
        let stats = stats(&[3.0, 1.0, 2.0]).expect("non-empty");
        assert_eq!(stats.n, 3);
        assert_eq!(stats.min, 1.0);
        assert_eq!(stats.max, 3.0);
        assert_eq!(stats.p50, 2.0);
        assert!(stats.p50 <= stats.p95);
        assert!(stats.p95 <= stats.p99);
        assert!(stats.p99 <= stats.max);
        assert_eq!(stats.sd, 1.0);
        assert_eq!(stats.cv_pct, Some(50.0));
    }

    #[test]
    fn one_sample_has_no_cv() {
        let single = stats(&[5.0]).expect("non-empty");
        assert_eq!(single.n, 1);
        assert_eq!(single.cv_pct, None, "a single sample is not a 0% CV");
        assert!(stats(&[]).is_none());
    }

    #[test]
    fn the_gate_needs_three_runs() {
        let metrics = BTreeMap::from([("row".to_string(), stats(&[10.0, 10.0, 10.0]).unwrap())]);
        let gate = variance_gate(&metrics, 1);
        assert!(!gate.passed);
        assert!(!gate.reasons.is_empty(), "the run count is the reason");
        assert!(gate.failures.is_empty(), "no per-row verdict without runs");
        let gate = variance_gate(&metrics, 3);
        assert!(gate.passed, "{gate:?}");
    }

    #[test]
    fn the_gate_fails_a_noisy_row() {
        let metrics = BTreeMap::from([("row".to_string(), stats(&[1.0, 10.0, 20.0]).unwrap())]);
        let gate = variance_gate(&metrics, 3);
        assert!(!gate.passed);
        assert_eq!(gate.failures.len(), 1);
        assert_eq!(gate.failures[0].row, "row");
        assert!(gate.failures[0].cv_pct.is_some());
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn parse_defaults_and_flags() {
        let options = parse(Vec::<String>::new()).expect("ok").expect("some");
        assert_eq!(options, Options::default());
        let options = parse(
            [
                "--fixture",
                "doc.md",
                "--runs",
                "3",
                "--warmup",
                "0",
                "--json",
            ]
            .map(String::from)
            .to_vec(),
        )
        .expect("ok")
        .expect("some");
        assert_eq!(options.fixture, Some(PathBuf::from("doc.md")));
        assert_eq!(options.runs, 3);
        assert_eq!(options.warmup, 0);
        assert!(options.json);
    }

    #[test]
    fn parse_rejects_bad_input() {
        assert_eq!(parse(["--help".to_string()]), Ok(None));
        assert!(parse(["--nope".to_string()]).is_err());
        assert!(parse(["--runs".to_string()]).is_err());
        assert!(parse(["--runs".to_string(), "0".into()]).is_err());
        assert!(parse(["--runs".to_string(), "x".into()]).is_err());
        assert!(
            parse(["--runs".to_string(), (MAX_RUNS + 1).to_string()]).is_err(),
            "an unbounded run count would be an hours-long typo"
        );
        assert!(parse(["--warmup".to_string(), (MAX_RUNS + 1).to_string()]).is_err());
    }

    #[test]
    fn fixture_resolution_has_one_rule() {
        let root = Path::new("/repo");
        assert_eq!(
            resolve_fixture(OsStr::new("test-fixtures/a.md"), Some(root)),
            (
                PathBuf::from("/repo/test-fixtures/a.md"),
                "test-fixtures/a.md".to_string()
            )
        );
        assert_eq!(
            resolve_fixture(OsStr::new("/abs/a.md"), Some(root)).0,
            PathBuf::from("/abs/a.md"),
            "an absolute path is never joined"
        );
    }

    #[test]
    fn report_json_carries_fixture_environment_gate_and_stats() {
        let metrics = BTreeMap::from([(
            "open_to_first_layout_ms".to_string(),
            stats(&[10.0, 10.0, 10.0]).expect("stats"),
        )]);
        let report = Report {
            schema_version: SCHEMA_VERSION,
            tool: TOOL.to_string(),
            generated_unix_s: 1_797_000_000,
            measurement_mode: MEASUREMENT_MODE.to_string(),
            fixture: FixtureRecord {
                path: DEFAULT_FIXTURE.to_string(),
                sha256: "a1b2c3d4".repeat(8),
                bytes: 3_789_017,
            },
            environment: EnvironmentRecord {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_count: Some(16),
                rustc: Some("rustc 1.94.0".to_string()),
                cargo: Some("cargo 1.94.0".to_string()),
                git_commit: Some("84e02ae".to_string()),
                git_dirty: Some(false),
            },
            config: BenchConfig {
                runs: 10,
                warmup: 2,
                viewport_width: WIDTH,
                viewport_height: HEIGHT,
                sweep_pages: SWEEP_PAGES,
                mix_steps: MIX_STEPS,
                find_query: FIND_QUERY.to_string(),
                claim_floor: CLAIM_FLOOR,
            },
            preconditions: Preconditions {
                find_matches: 42,
                mix_bytes_before: 100,
                mix_bytes_after: 100,
                sweep_positions: 20,
            },
            metrics: metrics.clone(),
            variance_gate: variance_gate(&metrics, 10),
            claim_safe: false,
        };
        let json = report.to_json().expect("serializes");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema_version"], SCHEMA_VERSION);
        assert_eq!(value["tool"], TOOL);
        assert_eq!(value["measurement_mode"], MEASUREMENT_MODE);
        assert_eq!(value["fixture"]["sha256"].as_str().map(str::len), Some(64));
        assert_eq!(value["environment"]["os"], "linux");
        assert_eq!(value["environment"]["cpu_count"], 16);
        assert_eq!(value["config"]["runs"], 10);
        assert_eq!(value["config"]["claim_floor"], CLAIM_FLOOR);
        assert_eq!(value["preconditions"]["find_matches"], 42);
        assert_eq!(value["variance_gate"]["passed"], true);
        assert_eq!(value["claim_safe"], false, "10 runs is below the floor");
        for field in ["p50", "p95", "p99", "mean", "sd", "cv_pct"] {
            assert!(value["metrics"]["open_to_first_layout_ms"][field].is_number());
        }
        let table = report.table();
        assert!(table.contains("sha256"));
        assert!(table.contains("open_to_first_layout_ms"));
        assert!(table.contains("variance_gate = PASS"));
        assert!(table.contains("claim_safe = no"));
    }
}
