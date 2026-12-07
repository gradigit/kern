# Adversarial review: KU-win-003 (kern-bench claim-safe harness)

- Unit: KU-win-003
- Reviewer: adversarial reviewer (subagent)
- Date: 2026-12-07
- Inputs: `windows/crates/kern-bench/src/{main,cli,metrics,env,report,gate,bench}.rs`,
  `windows/crates/kern-bench/Cargo.toml`, `.swarm/units/KU-win-003/{brief,plan}.md`,
  `.swarm/units/KU-win-003/build/report.md`
- Environment: Linux x86_64, 16 CPUs, rustc 1.94.0; release binary
  `windows/target/release/kern-bench` built from the working tree (commit 9703a1b + KU-win-003 changes).
- Method: read-only source review, `cargo test -p kern-bench` (36/36 pass), end-to-end CLI probes against
  `test-fixtures/stress-test.md` (8.7 KB) and crafted fixtures, and a faithful scratch copy of the crate
  modules under `/tmp/opencode/ar-kbench/probe` for direct `metrics`/`gate` edge-case probes.
  No repository files were modified; all scratch artifacts live under `/tmp/opencode/ar-kbench/`.

Severity legend: **S1** critical (silent wrong claim) · **S2** major (claim-safety hole) ·
**S3** minor (robustness / contract violation) · **S4** trivial (hardening).

## Findings

| ID | Sev | Confidence | Finding | Evidence | Repro | Expected vs actual | Suggested fix |
|---|---|---|---|---|---|---|---|
| F-AR-001 | S2 | High | A single measured run (`--runs 1`) passes the variance gate with CV 0, certifying stability from one sample. | `metrics.rs:55-59` special-cases `n == 1` to `sd = 0`, so `cv_pct = 0`; `gate.rs:23` passes any `cv <= 10`. | `KERN_BENCH_FIXTURE=test-fixtures/stress-test.md windows/target/release/kern-bench --runs 1 --warmup 0 --json` → exit 0, `variance_gate.passed: true`, every metric `n: 1, cv_pct: 0.0`. Same result on an empty fixture. | Expected: a claim-safety gate should not certify a single sample (sample SD is undefined for n=1, not 0). Actual: PASS with zero statistical evidence. | Require `n >= 2` (better `n >= 3`) per metric before the gate can pass; otherwise emit an "insufficient samples" failure and exit 1. |
| F-AR-002 | S3 | High | `--save-baseline` writes baselines from failed runs, and `--baseline` accepts them silently (the saved gate/equivalence verdicts are never checked). | `main.rs:139-142` saves the report before the failure decision at `main.rs:144-149`; `gate.rs:89-110` compares only fixture SHA and metrics. Observed: `--runs 2 --warmup 0 --save-baseline` exited 1 with `variance_gate.passed: false` saved, and a later run with that file as `--baseline` printed `PASS` and exited 0 (with `--threshold 500`). A regressing run with `--save-baseline` also wrote a file whose own `baseline.passed` is false. | See evidence; `/tmp/opencode/ar-kbench/failed-gate-base.json` has `variance_gate.passed = false` yet is accepted as a baseline. | Expected: a baseline that certifies later runs should itself come from a passing, stable run, or loading should reject/warn. Actual: a known-failed baseline is consumed without a word. | Only write the baseline when all gates pass (or refuse to load a baseline with `variance_gate.passed == false` / `edit_equivalence == false`), and validate those fields in `compare_baseline`. |
| F-AR-003 | S3 | High | A huge `--runs` value panics with `capacity overflow` and exits 101 instead of the documented exit 2. | `main.rs:67-70` allocates `Vec::with_capacity(options.runs)`; `cli.rs` only rejects 0. | `windows/target/release/kern-bench --runs 18446744073709551615 --warmup 0` → `thread 'main' panicked ... capacity overflow`, exit 101. | Expected: exit 2 with a usage error (documented code contract). Actual: panic / exit 101. | Bound `--runs` to a sane maximum, or use `try_reserve` and map allocation failure to a clean error. |
| F-AR-004 | S3 | Medium | `timed_batch` has no repetition cap and loops forever if an operation measures as zero duration. | `bench.rs:130-143`: `loop { total += op(); repetitions += 1; if total >= MIN_BATCH { break } }`. `Duration::ZERO` never reaches `MIN_BATCH`. Not reproduced: on Linux even empty-fixture ops measured ≥109 ns; but the crate targets Windows, where a very fast op on a tiny fixture could fall below clock granularity. | Code inspection only (empty fixture run terminated normally on this machine). | Expected: bounded liveness for any clock resolution. Actual: potential infinite loop on a coarse clock. | Cap repetitions (break after N reps) or detect a zero measured total and fall back to a fixed repetition count. |
| F-AR-005 | S4 | High at library level, unreachable via CLI today | Non-finite statistics fail open: `variance_gate` passes a NaN CV, and `compare_metrics` treats a NaN current p50 as "no regression". | `gate.rs:23` (`NaN > 10` is false); `metrics.rs:60` (CV forced to 0 when mean is not positive). Faithful scratch copy: `MetricStats::from_samples([inf, 1])` → `cv_pct: NaN`; `variance_gate(cv = NaN)` → `passed: true`; `compare_metrics(current p50 = NaN)` → no regression. CLI-level unreachable: real samples are finite durations and serde_json rejects non-finite JSON (`1e999` → `number out of range`, exit 2). | `cd /tmp/opencode/ar-kbench/probe && cargo test --offline nan_cv_passes_the_variance_gate nan_current_p50 -- --nocapture` | Expected: non-finite stats fail closed. Actual: they pass the gates. | Reject non-finite `cv_pct`/`p50` in `variance_gate`/`compare_metrics` (treat as failure/error). |
| F-AR-006 | S4 | High | The schema-version check runs after full deserialization, and `tool` is never validated, so incompatible baselines fail with a generic parse error or are accepted. | `report.rs:99-109` parses the whole report first, then checks `schema_version`. | `--baseline v2-missing-field.json` (schema 2, one field removed) → `failed to parse report JSON: missing field variance_gate`, not the schema-version message. `--baseline othertool.json` (`tool: some-other-tool`) → exit 0, accepted. | Expected: version/identity rejection with the intended message. Actual: generic serde error for incompatible v2 shapes; foreign `tool` accepted. | Deserialize a small header (`schema_version`, `tool`) first and validate it, then parse the body. |
| F-AR-007 | S4 | Medium | `edit_equivalence` is a real three-way assertion, but it has no independent oracle: a shared addressing bug in all three buffers would still pass. | `bench.rs:233-244` compares only rope vs flat String vs Vec<char>; `bench.rs:147-176` tracks the shadow document as a length counter only, never its content. | By construction; no failing case found. | Expected: an independent expected-text check. Actual: cross-implementation agreement only. | Maintain a shadow `String` while generating edits and compare every buffer against it. |

## What held up

- **Percentile math.** R type-7 matched 19 hand-computed cases in the scratch probe, covering n=1, n=2 (even split), n=3/4/5/7/10, duplicates, negative values, and p=0/1. Empty input is a documented panic and `MetricStats::from_samples(&[])` returns `None`.
- **Statistics definitions.** `sd` is the sample SD (n−1) and this is documented; CV is documented; zero mean and single-sample CV are handled deliberately (though see F-AR-001).
- **Fixture identity.** SHA-256 is computed over the exact bytes that are then parsed (`main.rs:48-56`), known vectors are tested, and invalid UTF-8 is rejected with exit 2.
- **Honesty of sampling.** Warmup passes are run and discarded before any sample is recorded; each sample is a documented batch mean; `n` equals the measured runs; the variance gate is computed from exactly the same `MetricStats` that are reported.
- **Gate error paths.** Metric-set mismatch, non-positive/NaN/inf baseline p50, different fixture SHA-256, wrong schema version, malformed/truncated/empty JSON all exit 2 with a message. Regression and variance-gate failures exit 1; a passing run exits 0. `--threshold 0` correctly flags any increase; NaN/inf/negative thresholds are rejected by the CLI.
- **CLI input handling.** `--runs 0`, negative runs, missing values, unknown flags, and unwritable `--save-baseline` paths are all clean exit-2 errors; a missing `KERN_BENCH_FIXTURE` file exits 2.
- **`edit_equivalence` is a real assertion**, not a constant: it compares actual buffer contents and a mismatch exits 1 (with the caveat in F-AR-007).
- **No `unwrap`/`expect` on user input** was found; the only `expect` is the internal metric-map invariant. The one user-input panic found is F-AR-003 (`Vec::with_capacity`).

## Verdict

**pass-with-findings.** The core statistics, fixture hashing, sampling honesty, and the main gate/error paths are correct. The findings are claim-safety hardening (single-sample gate pass, failed-run baselines), one input-driven panic, and non-finite/liveness edge cases; none produced a silent wrong comparison in normal CLI use.
