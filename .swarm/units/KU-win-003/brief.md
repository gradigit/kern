# KU-win-003 brief

## Objective
Turn `kern-bench` from a timing script into a claim-safe measurement harness v1: fixture hashing, environment record, warmup + repeated runs, percentiles, JSON output, variance gate, and regression detection against a baseline.

## Why
Every later performance claim depends on this. The macOS Kern already has claim-safety discipline (roster, thermal, fixture hash, bootstrap CI, variance gates); the Windows harness must start with the same honesty before there is anything to claim.

## Non-goals
- No editor UI, no cross-editor process launching yet.
- No change to `kern-core` (its API is frozen for this unit).
- No statistical bootstrap CI yet (percentiles + CV are enough for v1); record it as deferred.

## Repo state
- Root: ~/Projects/kern
- Fixture: `test-fixtures/native-editor-benchmark.md`
- Existing bench: `windows/crates/kern-bench/src/main.rs`
- Rust 1.94, cargo with crates.io access.

## File scope
- OWN: `windows/crates/kern-bench/**`, `windows/Cargo.lock`, `.swarm/units/KU-win-003/build/**`
- READ: `windows/crates/kern-core/**`, `test-fixtures/**`, `BENCHMARKS.md`, `wiki/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including percentile math tests (R type-7 against hand-computed values), JSON schema round-trip, and regression-decision tests.
- AC-3: `cargo run --release -p kern-bench -- --runs 3 --warmup 1` prints a human table with fixture SHA-256, environment, and p50/p95/p99 for each metric.
- AC-4: `--json` emits valid JSON containing schema version, fixture path + sha256, environment (os, arch, cpu count, rustc/cargo version if obtainable, git commit), run counts, per-metric p50/p95/p99/mean/sd/cv, and a variance-gate verdict.
- AC-5: `--baseline <file.json>` compares against a saved baseline and exits non-zero when a metric regresses beyond the threshold (default 10% on p50) or when the variance gate fails (CV > 10%); `--save-baseline <file.json>` writes one.
- AC-6: No file outside the OWN scope modified.

## Eval contract
```
cd windows && cargo build --release        -> exit 0
cd windows && cargo test                  -> 0 failures
cd windows && cargo run --release -p kern-bench -- --runs 3 --warmup 1 --json > /tmp/opencode/bench.json -> valid JSON
cd windows && cargo run --release -p kern-bench -- --runs 3 --warmup 1 --save-baseline /tmp/opencode/base.json
cd windows && cargo run --release -p kern-bench -- --runs 3 --warmup 1 --baseline /tmp/opencode/base.json -> exit 0
git status --porcelain                    -> only windows/crates/kern-bench/**, windows/Cargo.lock, .swarm/units/KU-win-003/build/**
```

## Output contract
Write `.swarm/units/KU-win-003/build/report.md` with status, changed files, commands and results, and known limitations (e.g., no bootstrap CI yet, warm/cold is a recorded flag only until a process-level harness exists).
