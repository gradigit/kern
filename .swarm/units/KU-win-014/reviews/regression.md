# KU-win-014 regression review

- Unit: KU-win-014 - `kern-view` M0 (headless editor view model)
- Baseline: `b78a6e9` (KU-win-013 accepted)
- Candidate: working tree of `~/Projects/kern` (5 modified tracked files, 2 untracked additions: `windows/crates/kern-view/`, `.swarm/units/KU-win-014/`)
- Reviewer: regression review only; no repo file was modified. Scratch evidence lives under `.swarm/scratch/KU-win-014/`.
- Verdict: **pass-with-findings** (1 x S4, no behavioral regression)

## Findings

### F-RR-001 - S4 - high confidence - build report's test summary says "0 ignored" but the workspace run has 1 pre-existing ignored test

- Evidence: `cargo test --workspace` (full log: `.swarm/scratch/KU-win-014/regression-cargo-test.txt`) ends `spec_conformance`: `2 passed; 0 failed; 1 ignored`. The ignored test is `regenerate_spec_golden` in `windows/crates/kern-core/tests/spec_conformance.rs:1527` (`#[ignore = "regenerates tests/golden/spec_golden.jsonl; run on purpose"]`); that file is untouched by this unit and `kern-core` has no working-tree changes. The builder's own saved summary (`.swarm/scratch/KU-win-014/final-test-summary.txt`) shows the same `1 ignored`.
- Expected: build report §7 matches the run: 391 tests passed, 0 failed, **1 ignored** (the pre-existing golden-regeneration test).
- Actual: build report §7 says "391 tests passed, 0 failed, 0 ignored".
- Disposition: documentation accuracy only. The passed counts and per-crate totals are correct; no test was newly ignored or weakened. No regression.

## Baseline

```
git status --porcelain
 M .swarm/program.md
 M windows/Cargo.lock
 M windows/Cargo.toml
 M windows/crates/kern-layout/src/layout.rs
 M windows/crates/kern-layout/src/lib.rs
?? .swarm/units/KU-win-014/
?? windows/crates/kern-view/

git log --oneline -3
b78a6e9 Add headless layout engine (KU-win-013)
6069b17 Add display map for UTF-16 layout (KU-win-012)
4b564d6 Cache parsed inline trees for decoration (KU-win-011)
```

## Regression comparison

| Area | Baseline (HEAD b78a6e9 / KU-win-013) | Candidate | Status |
|---|---|---|---|
| kern-core suite | 221 passed + 1 ignored | 221 passed + 1 ignored (sources untouched) | unchanged |
| kern-layout suite | 60 passed | 60 passed | unchanged |
| kern-bench suite | 62 passed (55 unit + 7 cli_contract) | 62 passed (55 + 7); the known cli_contract load flake did **not** appear (57.98 s) | unchanged |
| kern-view suite | - | 48 passed (3 unit + 45 integration) | new |
| Workspace total | 343 passed | 391 passed | +48, all from kern-view |
| Failures | 0 | 0 | unchanged |
| Workspace members | 3 (`kern-core`, `kern-bench`, `kern-layout`) | 4 (+ `kern-view`) | additive |
| `windows/Cargo.lock` | - | +8 / -0: one `kern-view` package entry (`kern-core`, `kern-layout` deps) | additive, no version churn |
| `cargo metadata --locked` | ok | ok | unchanged |
| `cargo build --release` | ok | ok | unchanged |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | clean (exit 0) | unchanged |
| `cargo fmt --all -- --check` | clean | clean (exit 0) | unchanged |
| kern-layout source | - | `layout.rs` +33/-8, `lib.rs` +3/-2 (docs) | additive entry points |

Counts reconcile with the recorded baseline: KU-win-013's reconciliation records 343 tests with kern-layout at 60, and the build report records kern-core 221 / kern-bench 62 (60 + 221 + 62 = 343). The current run is exactly that plus 48 kern-view tests.

## kern-layout additivity check

`git diff -U0 windows/crates/kern-layout/src/layout.rs` (the complete hunk list) shows:

- Additions only: the new `Layout::<MockMetrics>::build_with_reveal` and `Layout::<M>::build_with_metrics_and_reveal` functions plus their doc comments.
- The only replaced executable lines are the old `DisplayMap::build_cached(..., Reveal::NONE, ...)` call, now `DisplayMap::build_cached(..., reveal, ...)` inside the new function. `build` and `build_with_metrics` now delegate to it with `Reveal::NONE` - the exact value that was hardcoded before - so every pre-existing call path is behaviorally identical.
- `lib.rs` changes are doc text only ("reveal-aware layout is absent" removed). No re-export change is needed because the new functions are methods on the existing `Layout` type.
- No file under `windows/crates/kern-layout/tests/` is modified, and all 60 layout tests (11 unit + 14 hit_testing + 26 layout_contract + 1 randomized + 8 viewport_contract) pass.

## Scope check (AC-5)

| Path | Status | Allowed by brief |
|---|---|---|
| `.swarm/program.md` | modified | yes - orchestrator bookkeeping |
| `windows/Cargo.toml` | modified | yes - OWN |
| `windows/Cargo.lock` | modified | yes - OWN |
| `windows/crates/kern-layout/src/layout.rs` | modified | yes - OWN (reveal-aware build entry point needed) |
| `windows/crates/kern-layout/src/lib.rs` | modified | yes - OWN (exports/docs) |
| `windows/crates/kern-view/` | new | yes - OWN |
| `.swarm/units/KU-win-014/` | new | unit artifacts |

No DENY path is touched. `windows/crates/kern-core` and `windows/crates/kern-bench` working trees are clean (`git status`).

## Evidence

Commands run from `windows/` unless noted (repo root for git):

- `git status --porcelain`, `git diff --stat`, `git diff --numstat`, `git diff -U0`, `git log --oneline -3`
- `cargo metadata --locked --format-version 1 --no-deps` - exit 0
- `cargo build --release` - `Finished release profile` (cached)
- `cargo test --workspace` - 30 test targets, 391 passed, 0 failed, 1 ignored; log at `.swarm/scratch/KU-win-014/regression-cargo-test.txt`
- `cargo clippy --workspace --all-targets -- -D warnings` - exit 0
- `cargo fmt --all -- --check` - exit 0

## Verdict

**pass-with-findings.** No regression: all previous suites still pass with identical counts (kern-core 221 + 1 pre-existing ignored, kern-layout 60, kern-bench 62; the known cli_contract load flake did not appear), `windows/Cargo.lock` is additive with no version churn, the workspace resolves with `--locked`, and the `kern-layout` change is an additive entry point whose default paths still pass `Reveal::NONE`. The single finding is an S4 reporting-count inaccuracy in the build report ("0 ignored" vs 1 pre-existing ignored test), not a code or coverage regression.
