# Technical review - KU-win-003 (claim-safe benchmark harness)

Reviewer role: technical reviewer (read-only on source; scratch work under `/tmp/opencode`).
Scope reviewed: `windows/crates/kern-bench/{Cargo.toml,src/*}`,
`windows/crates/kern-core/src/*` (API consumed, unchanged), `windows/Cargo.lock`,
`.swarm/units/KU-win-003/{brief.md,plan.md,build/report.md}`, `BENCHMARKS.md`, `wiki/benchmarks.md`.

Severity scale used here: **S1** = must fix before merge (incorrectness, crash, broken AC);
**S2** = should fix before this harness is trusted for claims; **S3** = should fix soon / follow-up;
**S4** = nit. Every finding has a confidence and file:line evidence.

## Verdict

**pass-with-findings** - all acceptance criteria reproduce: `cargo build --release` succeeds,
`cargo test` is 36/36 for kern-bench (25 kern-core + 4 integration tests also pass),
`cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean, the bench emits the
documented table/JSON with fixture SHA-256, environment, percentiles and gate verdicts, and
`--baseline`/`--save-baseline` behave as specified. `kern-core` is untouched.

The measurement core is sound (R type-7 is implemented correctly, batch-mean sampling is the right
idea, fixture identity is content-based). The findings are about the *claim-safety edges*: baseline
identity checks stop at the fixture hash, the regression gate is a bare p50 ratio with no noise term,
and several small CLI/schema behaviours are untested or unguarded.

## Findings

### F-TR-001 - Baseline comparison validates only the fixture hash, not the workload, tool identity, or the baseline's own gate verdict

- Severity: **S2** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/gate.rs:89-110` - `compare_baseline` checks `fixture.sha256` and the metric-name set, nothing else.
  - `windows/crates/kern-bench/src/report.rs:34-42` - `BenchConfig` carries `edits`, `edit_seed`, `runs`, `warmup`, `batch_budget_ms`, but none is compared.
  - `windows/crates/kern-bench/src/report.rs:99-109` - `from_json` validates only `schema_version`; `tool` (`report.rs:78`) is never checked.
  - `windows/crates/kern-bench/src/main.rs:139-142` - `--save-baseline` writes even when the variance gate failed, and `gate.rs` will later accept that file as a baseline.
  - Reproduced: saved a baseline from a run whose `variance_gate.passed` was `false`, then
    `--threshold 500 --baseline` against it exited `0` and printed `PASS`; a baseline recorded with
    different `edits`/`edit_seed` would likewise be compared silently (same metric names).
- Expected: a baseline is only comparable if it was produced by the same tool, the same workload
  configuration (edits, seed, batch budget), and a claim-worthy run (variance gate passed, edit
  equivalence ok). Otherwise the comparison is an error or at least a loud warning.
- Actual: a noisy or differently-configured baseline drives a PASS/FAIL verdict with no signal that
  it is incomparable; only a changed fixture or metric set is rejected.
- Suggested fix: in `compare_baseline`, require `tool`, `config.edits`, `config.edit_seed` (and
  arguably `batch_budget_ms`) to match, and reject baselines with `variance_gate.passed == false`
  or `edit_equivalence == false` (or gate that behind an explicit `--allow-unstable-baseline`).
  Add tests for each rejection.

### F-TR-002 - Regression gate is a bare p50 ratio; at n=2-3 a 10% threshold mostly measures which measurement window you got

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/gate.rs:62-82` - regression iff `current_p50 / baseline_p50 > 1 + threshold/100`; baseline `sd`, `n` and the current run's gate verdict are available in the report but unused.
  - Reproduced: baseline p50 `229.339 ms` vs current `256.665 ms` on `edit_flat_vec_char_ms`
    (`+11.9%`) was flagged as a regression while both runs' within-run CV for that metric were well
    under 10% - the difference is session-to-session offset, not a slowdown of the code.
  - The build report itself shows a ~29-40% window-to-window swing with both runs passing the CV gate:
    baseline `edit_flat_string...` p50 `3043.322` and `parse_ms` `40.059` (`build/report.md:142-146`)
    vs comparison `2162.621` and `28.346` (`build/report.md:159-163`). A 10% p50 gate on top of that
    noise is not a claim-safe decision in either direction.
  - Five metrics are compared independently, so the family-wise false-positive rate multiplies.
- Expected: a regression verdict should require the observed delta to exceed the threshold *and* the
  measurement noise (e.g. pooled SD, or a min-absolute delta), and should only be trusted when both
  runs passed the variance gate. The macOS harness uses Mann-Whitney + bootstrap for exactly this.
- Actual: the gate can flag noise as a regression (and a slower baseline hides real ones). It is
  documented as diagnostic (`build/report.md:204-206`), but the CLI exit code is `1`, which reads as
  a hard failure.
- Suggested fix: for v1, require both reports' `variance_gate.passed` before a regression can fail
  the run, and add a `min_abs_ms` term (`delta > threshold% AND delta > k * baseline.sd`); keep the
  bootstrap/Mann-Whitney upgrade as the documented v2. At minimum, print the baseline's `n`/`sd` next
  to the delta so a reader can judge it.

### F-TR-003 - CV gate at n=3 has low power and treats a non-finite CV as a pass

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/metrics.rs:55-60` - sample SD with n-1; at n=3 the CV estimate has roughly 50% relative standard error, so the gate cannot reliably distinguish a true 10% CV from 15-20%.
  - `windows/crates/kern-bench/src/gate.rs:21-28` - `stats.cv_pct > max_cv_pct`; if `cv_pct` were `NaN` (e.g. a non-finite mean), the comparison is `false` and the metric silently passes.
- Expected: a gate that fails closed - non-finite statistics must fail, and the documented power
  limit should be explicit.
- Actual: with the default 5 runs (and the 3-run eval), a lucky triple passes the gate; a NaN CV
  would pass unconditionally.
- Suggested fix: reject `!cv_pct.is_finite()` as a failure; consider a range-based check
  (`(max-min)/median`) or a one-sided upper confidence bound for small n, and state the n<=3 power
  caveat in `--help`/the report.

### F-TR-004 - No integration tests for the exit-code contract or CLI composition

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench` has only `src/*.rs` unit-test modules (`#[cfg(test)]`); there is no `tests/` directory.
  - `windows/crates/kern-bench/src/main.rs:144-154` - the `failed` verdict (variance gate OR edit equivalence OR baseline) is the contract the brief's eval depends on, and it is untested.
  - Compositions exercised only manually: `--json --baseline`, `--save-baseline` + `--json`, `--threshold` without `--baseline`, exit `2` for I/O/JSON/usage errors.
- Expected: the exit-code contract (0 pass, 1 gate/regression/equivalence, 2 error) is pinned by tests,
  because every later CI job and claim gate will depend on it.
- Actual: a regression in `main.rs` wiring (e.g. forgetting `edit_equivalence` in `failed`, or printing
  the JSON before validating a baseline) would pass `cargo test`.
- Suggested fix: add `windows/crates/kern-bench/tests/cli.rs` using `CARGO_BIN_EXE_kern-bench` to assert
  exit codes and valid JSON for: help, bad flag, `--runs 0`, `--json`, `--json --baseline`,
  `--save-baseline` then `--baseline`, fixture mismatch, malformed baseline, and a forced regression.

### F-TR-005 - The baseline is read and validated only after the whole benchmark has run

- Severity: **S3** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/main.rs:71-78` measures all runs first; `main.rs:120-131`
  reads/parses/compares the baseline afterwards.
- Reproduced: `--baseline /tmp/opencode/does-not-exist.json` ran the full workload (~15 s at
  `--runs 2`) before printing `failed to read baseline` and exiting `2`; a fixture mismatch behaves
  the same (verified with `KERN_BENCH_FIXTURE=test-fixtures/stress-test.md`).
- Expected: fail fast - a bad baseline path, malformed JSON, wrong schema, or wrong fixture is known
  before any measurement (the fixture hash is computed at `main.rs:50`).
- Actual: every invalid-baseline invocation wastes a full benchmark run.
- Suggested fix: load and validate the baseline right after computing the fixture hash, before
  warmup/measurement; keep only the comparison itself after the metrics are collected.

### F-TR-006 - Metric name to sample order is an unguarded parallel-array invariant

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/bench.rs:32-38` - `METRIC_NAMES` order.
  - `bench.rs:120-127` - the returned `[Duration; 5]` literal order must match it.
  - `windows/crates/kern-bench/src/main.rs:72` - `METRIC_NAMES.iter().zip(workload.run_once())` labels samples by position.
  - `bench.rs:260-266` - the only test checks `samples.len()`, not which duration belongs to which name.
- Expected: names and samples are structurally coupled so a reorder cannot silently mislabel.
- Actual: swapping two entries in `run_once` (or in `METRIC_NAMES`) would attribute e.g. `parse_ms`
  numbers to `rope_build_ms` with no test failure.
- Suggested fix: return `[( &'static str, Duration); N]` from `run_once` (or a small struct), or add a
  test workload whose per-metric durations are distinct sentinels and assert the mapping.

### F-TR-007 - `--save-baseline` writes failed-gate reports, and `--threshold` is silently ignored without `--baseline`

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-bench/src/main.rs:139-142` - saves regardless of `report.variance_gate.passed` / `edit_equivalence`.
  - `windows/crates/kern-bench/src/cli.rs:86-89` parses `--threshold`; `main.rs:128` uses it only inside the `--baseline` branch.
- Expected: a "baseline" is a reference for future claims, so it should either be refused when the
  run is not claim-worthy or marked (the file does contain `variance_gate.passed`, but nothing reads
  it - see F-TR-001). A threshold that has no effect should warn or be a usage error.
- Actual: `kern-bench --save-baseline base.json` on a noisy run exits `1` but still writes
  `base.json`; `kern-bench --threshold 50` without a baseline behaves exactly like the default.
- Suggested fix: refuse to save (or require `--force`) when the gate/equivalence failed; error on
  `--threshold` without `--baseline`.

### F-TR-008 - "Warm/cold is a recorded flag" is not true: the schema has no mode flag

- Severity: **S4** - Confidence: **high**
- Evidence: `.swarm/units/KU-win-003/build/report.md:201-203` says "Warm/cold is a recorded flag
  only. The report records that a run is warm (warmup passes precede measurement)"; the schema at
  `windows/crates/kern-bench/src/report.rs:34-42,76-89` has only `config.warmup`, no `warm`/`cold`/`mode` field.
- Expected: either a recorded flag (`"mode": "warm"` / `"cold"`) or a limitation statement that says
  only the warmup count is recorded.
- Actual: a cold-start run and a warm run are indistinguishable in a saved baseline except by
  `warmup`, and `warmup=0` does not imply cold.
- Suggested fix: add `mode` to `BenchConfig` (with a schema bump), or correct the report wording.

### F-TR-009 - `repo_root()` is bound to the compile-time manifest path, so a moved checkout or relocated binary fails

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/env.rs:17-29` - `Path::new(env!("CARGO_MANIFEST_DIR")).ancestors()`.
- Expected: running the binary from any checkout of the repo finds `test-fixtures/` (the previous
  review already flagged the same compile-time coupling, F-TR-014 in `KU-win-001`).
- Actual: the release binary always looks under the build machine's source path; copying the
  checkout or the binary elsewhere produces "could not find a repo root" even when the cwd is a
  valid repo.
- Suggested fix: try `CARGO_MANIFEST_DIR` first, then ancestors of `std::env::current_dir()` as a
  fallback (the `KERN_BENCH_FIXTURE` override already covers the rest).

### F-TR-010 - `--runs` is unbounded, so a typo can abort on allocation

- Severity: **S4** - Confidence: **medium**
- Evidence: `windows/crates/kern-bench/src/cli.rs:67-73` only rejects `0`;
  `windows/crates/kern-bench/src/main.rs:67-70` does `Vec::with_capacity(options.runs)` per metric.
- Expected: user input produces a usage error, never an abort.
- Actual: `--runs 100000000000` attempts a huge allocation (Vec aborts on OOM) before any run could
  complete; even a merely large value means the process runs for days.
- Suggested fix: cap `--runs` (e.g. 10_000) in `cli.rs`, or use `try_reserve` and return a usage
  error.

### F-TR-011 - JSON compatibility policy is implicit: additive fields break old baselines, and `baseline` is serialized as `null`

- Severity: **S4** - Confidence: **medium**
- Evidence:
  - `windows/crates/kern-bench/src/report.rs:76-89` - plain serde derive, no `#[serde(default)]` / `skip_serializing_if`.
  - `report.rs:99-109` - unknown `schema_version` is rejected, and unknown fields are ignored (good), but a *new* field added later without a default makes every older v1 baseline fail to parse.
- Expected: an explicit compatibility rule - either additive fields always carry `#[serde(default)]`
  within a schema version, or any additive change bumps `SCHEMA_VERSION`.
- Actual: the first additive change silently invalidates all saved baselines with
  "missing field ...".
- Suggested fix: document the rule in `report.rs`, add `#[serde(default)]` to optional additions,
  and consider `skip_serializing_if = "Option::is_none"` for `baseline` if `null` is not wanted.

### F-TR-012 - Machine identity is recorded but never used in the comparison (documented limitation)

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/env.rs:76-88` captures os/arch/cpu/toolchain/git;
  `windows/crates/kern-bench/src/gate.rs:89-110` ignores `environment` entirely;
  `build/report.md:207-209` documents "comparing across machines is a user error for v1".
- Expected: since the environment is in the baseline, a cross-machine comparison is detectable and
  should at least warn.
- Actual: a baseline from a different OS/arch/CPU count compares silently.
- Suggested fix: warn on stderr (or refuse with an override flag) when `os`, `arch`, or `cpu_count`
  differ; keep it a documented limitation only if the warning is too noisy.

### F-TR-013 - Printing panics on a closed stdout (broken pipe)

- Severity: **S4** - Confidence: **medium**
- Evidence: `windows/crates/kern-bench/src/main.rs:133-137` uses `println!`/`print!`;
  `windows/crates/kern-bench/src/report.rs:112-216` builds a `String` and `main` prints it.
- Expected: `kern-bench --json | head -1` exits quietly.
- Actual: Rust's `print!` macros panic on a failed stdout write, so the process panics with a broken
  pipe.
- Suggested fix: write through a locked `stdout()` handle and handle the error (treat
  `BrokenPipe` as success), or use `writeln!` with explicit error handling.

### F-TR-014 - Batch repetitions per sample are not recorded, so "batch mean" is not uniform across metrics

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/bench.rs:130-143` returns only the mean duration;
  `windows/crates/kern-bench/src/report.rs:34-42` records only `batch_budget_ms`.
- Expected: the report lets a reader audit how many repetitions each sample averaged (a 0.6 ms rope
  edit averages ~300 reps; the ~2.2 s flat-string edit gets exactly 1 rep because a single op already
  exceeds the 200 ms budget).
- Actual: percentiles for the slow metrics are single-shot samples dressed as batch means; there is
  no way to tell from the JSON.
- Suggested fix: record per-sample repetition counts (or min/max) in `MetricStats`/`config`, or
  normalize the budget per metric and document that slow ops are single-rep.

## Strengths

- Clean module decomposition (`cli`, `env`, `metrics`, `report`, `gate`, `bench`, `main`) with each
  module documented at the top and a single responsibility per file; `#![forbid(unsafe_code)]` at
  `main.rs:10`.
- No user-input panics on the normal paths: every CLI, file, UTF-8 and JSON error is returned as
  `Result<_, String>` and mapped to exit code `2` (`main.rs:27-35,37-56,120-131`); the only
  `expect`/`assert`s are internal invariants (`main.rs:75`, `metrics.rs:16-20`).
- Correct R type-7 percentile (`metrics.rs:15-26`) with hand-computed even/odd/2/1-sample tests,
  plus sample SD (n-1) and a clear CV definition (`metrics.rs:42-72`).
- Fixture identity is content-based (SHA-256) and recorded in every report; a baseline from a
  different fixture is a hard error, never a silent skip (`gate.rs:95-101`).
- JSON schema is complete for AC-4: schema version, tool, fixture path/sha/bytes, document shape,
  environment (os/arch/cpu/rustc/cargo/git commit + dirty), config, per-metric n/min/max/p50/p95/p99/
  mean/sd/cv, variance verdict and optional baseline verdict (`report.rs:76-89`); baseline reuse of
  the report format is elegant, and unknown schema versions are rejected (`report.rs:99-109`).
- Environment capture is privacy-clean: no hostname, username, or serial numbers; toolchain/git
  fields are best-effort `None` rather than failures (`env.rs:62-116`), and `git_dirty` is recorded.
- Exit-code contract is documented in `--help` (`cli.rs:41-44`) and implemented consistently
  (verified: help `0`, bad flags `2`, missing baseline `2`, fixture mismatch `2`, variance/regression
  failures `1`, pass `0`).
- Dependencies are justified: `serde`/`serde_json` for the versioned schema, `sha2` for the fixture
  hash; `Cargo.lock` changes are purely additive (verified in the diff), and no arg-parsing crate was
  pulled in for a six-flag CLI.
- Test suite is meaningful where it exists: 36 unit tests including R type-7 hand values, JSON
  round-trip with/without baseline, schema rejection, gate boundaries (`10.0` passes, `10.001` fails;
  `+10.0%` passes, `+10.1%` fails), metric-set mismatch, fixture mismatch, and CLI edge cases.
- Build report is honest about the big limitations (no bootstrap CI, shared-machine noise, machine-
  specific baselines, wall-clock timings) and reproduces the eval contract; the only inaccurate
  statement is the warm/cold flag (F-TR-008).

## Verification performed

All commands from `~/Projects/kern/windows` unless noted; scratch output in
`/tmp/opencode/`.

- `cargo build --release` -> exit 0.
- `cargo test` -> kern-bench 36 passed, kern-core 25 passed, fixture_line_perf 1, randomized_buffer 3,
  doc-tests 0; 0 failures.
- `cargo clippy --all-targets -- -D warnings` -> exit 0.
- `cargo fmt --check` -> exit 0.
- `cargo run --release -p kern-bench -- --runs 2 --warmup 0 --save-baseline /tmp/opencode/tr-base.json`
  -> table with fixture sha256 `b353c617...364ca`, environment, p50/p95/p99, `variance_gate = PASS`, exit 0.
- `--json --baseline ... --save-baseline ...` -> valid JSON, exit 1 (variance gate failed on one
  metric; baseline regression also reported); confirmed the saved baseline embeds the comparison.
- `--baseline` against a baseline whose variance gate failed -> accepted, `PASS`, exit 0 with
  `--threshold 500` (F-TR-001).
- `--baseline` with a missing file, malformed JSON, and a different fixture -> exit 2 (after the full
  run; F-TR-005).
- `--threshold nan`, `--runs 0`, `--bogus` -> exit 2 with clear messages; `--help` -> exit 0.
- Reproduced an `+11.9%` p50 "regression" on `edit_flat_vec_char_ms` between two runs whose
  within-run CV for that metric was low (F-TR-002).
