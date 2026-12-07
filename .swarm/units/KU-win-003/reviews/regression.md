# Regression review: KU-win-003 (claim-safe benchmark harness)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `9703a1b` (KU-win-001, accepted) - `windows/crates/kern-core` frozen for this unit
- Inputs: `.swarm/units/KU-win-003/{brief,plan,build/report}.md`, `.swarm/units/KU-win-001/reconciliation.md`,
  `windows/crates/kern-bench/src/*`, `windows/Cargo.lock`
- Method (read-only; scratch under `/tmp/opencode/`):
  - `git diff 9703a1b --stat` and per-path diffs for scope and `kern-core` identity.
  - Pristine `9703a1b` tree extracted with `git archive` into `/tmp/opencode/kern-9703a1b` and the **old**
    harness built and run there (4 invocations, plus an instrumented copy) for same-machine comparison.
  - New harness: `cargo build --release`, `cargo test`, `cargo clippy --all-targets -- -D warnings`,
    `cargo fmt --check -p kern-bench`, and 6 runs of `--runs 3 --warmup 1` (4 with a passing variance
    gate, plus `--json`/`--save-baseline`/`--baseline` round-trips).
  - External load: shared 16-CPU machine, load average 7.2 at the start rising to 10.5 (other
    opencode/agent sessions). The GPU queue is irrelevant here (CPU-only benchmark).

**Verdict: pass-with-findings** - no regression, no S1/S2 finding, previous unit intact. The findings
are comparability/documentation issues: one baseline metric is not comparable across harness versions,
one old output field is silently lost, and the baseline gate is not reproducible under shared load.

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S3 | High | `rope_build_ms` is **not comparable** to the KU-win-001 baseline: the new harness reports ~1.0 ms vs the recorded ~3.0 ms (0.35x). This is a measurement-methodology change, not a speedup or a regression. | Old binary at `9703a1b` re-run today prints `rope_build_ms = 3.06-3.24` (4 invocations), reproducing the baseline exactly. New harness prints `0.993-1.097` (4 gate-passing runs). Instrumenting the old binary to measure the same closure *late* in the same process gives `1.061 ms`; a scratch probe shows the first single build is `~3.4 ms` and every later build `~1.0 ms`. | Expected: ~3 ms within noise. Actual: ~1 ms. The 3 ms baseline was a process-cold first-allocation measurement; the batch mean in `bench.rs:132-143` measures warm steady state. Both are "correct" for their definition, but the numbers must never be mixed in a trend or claim. |
| F-RR-002 | S3 | High | `parse_events` (old output: `parse_events = 423212`) is gone from both the table and the JSON; nothing records how much work the parse actually did. | Old `main.rs` printed it; new `report.rs` `DocumentRecord`/`BenchReport` has no events field, and the table (`report.rs:112-216`) omits it. The 36 unit tests do not cover it because it no longer exists. | Expected: a workload-validation counter preserved in the report (or an explicit note that it was dropped). Actual: silently lost. A parser change returning fewer events at the same elapsed time would now be invisible; `edit_equivalence` only validates the edit buffers. |
| F-RR-003 | S3 | High | The `--save-baseline` -> `--baseline` round trip is not reproducible on this shared machine: within-run CV can pass while p50 moves >10% between runs, so the gate alternates PASS/FAIL. | Baseline saved from run C (`edit_flat_vec_char_ms` p50 250.448 ms, CV 1.1%); immediate comparison run D failed: `250.448 -> 279.651 ms (+11.7%)`, both runs' gate PASS, exit 1. A further run passed the baseline (`244.017`) but failed the variance gate (exit 1); the next run failed both (`parse_ms` CV 25.2%, `rope_build_ms` 13.6%, `edit_rope_ms` 13.8%, four metrics >10% over baseline). Vec-char p50 across runs: 237.8, 250.4, 279.7, 282.3. This independently reproduces technical-review F-TR-002. | Expected (brief eval contract): `--baseline` right after `--save-baseline` exits 0. Actual: exit 0 or 1 depending on the load window. The variance gate certifies within-run dispersion only (n=3 makes the CV estimate itself noisy); it does not certify cross-run stability. The build report mentions the gate under load but not this baseline false-positive behaviour. |

Not counted as findings: the two `edit_speedup_*` lines are also no longer printed, but both ratios are
directly derivable from the metric table (and were based on best-of-3 values anyway). Everything else
from the old output is preserved.

## Baseline comparison

Same fixture (`test-fixtures/native-editor-benchmark.md`, 3,789,017 bytes, sha256
`b353c617...364ca`), same machine. Old = `9703a1b` harness; new = working tree, `--runs 3 --warmup 1`,
p50. Medians of 4 invocations each.

| Metric | KU-win-001 baseline (reconciliation) | Old harness re-run today | New harness today | New / baseline | Assessment |
|---|---|---|---|---|---|
| `rope_build_ms` | 3.0 | 3.14 | 1.05 | 0.35x | **not comparable** (F-RR-001: cold vs warm) |
| `parse_ms` | 30.0 | 30.50 | 28.65 | 0.96x | within noise |
| `edit_rope_ms` | 0.598 | 0.608 | 0.641 | 1.07x | within noise |
| `edit_flat_string_incl_utf8_index_ms` | 2311.6 | 2312.9 | 2254.3 | 0.97x | within noise |
| `edit_flat_vec_char_ms` | 261.8 | 262.6 | 265.0 | 1.01x | within noise, but high between-run spread (237.8-282.3) |

The old harness re-run today reproduces the KU-win-001 numbers, so the baseline was not stale and the
machine has not drifted; the only large delta is caused by what each harness measures for
`rope_build_ms`.

## Check results

1. **`kern-core` untouched: PASS.** `git diff 9703a1b -- windows/crates/kern-core` is empty (byte-identical).
   `git diff 9703a1b --stat` lists only `.swarm/program.md`, `windows/Cargo.lock`,
   `windows/crates/kern-bench/{Cargo.toml,src/main.rs}`; fixtures and integration tests are unchanged.
   `cargo test`: kern-bench 36, kern-core 25, fixture_line_perf 1, randomized_buffer 3, doc-tests 0 - all pass.
2. **Cargo.lock additive: PASS.** +176 lines, all additions: serde/serde_core/serde_derive, serde_json
   (itoa, zmij), sha2 (digest/block-buffer/crypto-common/generic-array/typenum/cpufeatures/cfg-if/version_check),
   proc-macro2/quote/syn/unicode-ident, libc. `ropey 1.6.1`, `pulldown-cmark 0.13.6` and `memchr 2.8.4` are
   untouched context lines - no version churn.
3. **Baseline metrics: 4/5 within noise, `rope_build` not comparable** (table above; F-RR-001).
4. **Output compatibility: mostly preserved, one silent loss.** The table keeps fixture identity (now
   with SHA-256), document shape, all five metrics with p50/p95/p99/mean/SD/CV, the variance verdict and
   `edit_equivalence = ok`; `--json` adds the versioned schema (all AC-4 fields present, validated with
   `python3 -c json.load`). `parse_events` is lost (F-RR-002). No in-repo consumer parses the old
   `key = value` output (the only `kern-bench` reference in `scripts/` is the unrelated macOS
   cross-editor wrapper test that fakes its own JSON tool), so the format change breaks nothing.
5. **Reproducibility: mixed.** Runs A and B (both gate PASS) agree within 1-7% for 4 metrics;
   `edit_flat_vec_char_ms` differs 18.7% (282.3 vs 237.8). Under the later, heavier load the gate and
   baseline comparison fail (F-RR-003). The harness behaves as designed - it refuses noisy numbers - but
   `--runs 3` on this machine is not enough for a stable baseline verdict.
6. **Scope: PASS.** `git status --porcelain` shows only the OWN paths (`windows/crates/kern-bench/**`,
   `windows/Cargo.lock`, `.swarm/units/KU-win-003/`) plus the pre-existing `.swarm/program.md`
   orchestrator edit (adds KU-win-003, marks KU-win-001 accepted) and this review file.

## Quality claims spot-checked

- `cargo build --release`: exit 0.
- `cargo clippy --all-targets -- -D warnings`: clean.
- `cargo fmt --check -p kern-bench`: clean.
- JSON/baseline round trip: `--json --save-baseline` produced valid JSON and exit 0; `--baseline`
  correctly reported a regression and exit 1 when the p50 moved beyond 10% (F-RR-003 explains why that
  happened between two consecutive runs).
