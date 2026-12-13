# KU-win-044 brief

## Objective
Add a documented **median-precision variance policy** as an opt-in gate, keeping the strict CV gate as the default: bootstrap 95% CI of each metric's median (p50), reported per metric, with `--gate-policy strict|median` (default strict) deciding pass/fail. Under `median`, a metric passes when the CI half-width <= 5% of the median.

## Why
On a busy desktop, sample CV exceeds 10% even when the median is precise (e.g. edit_rope_ms CV 16.5% at n=50 implies a median standard error of ~2.3%). The strict gate stays the default; the median policy is an explicit, documented alternative for claim evaluation, not a silent relaxation.

## Non-goals
- No change to the default gate behavior.
- No change to the benchmark workloads.

## File scope
- OWN: `windows/crates/kern-bench/**`, `windows/benchmarks/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-044/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test -p kern-bench` passes, including:
  - `bootstrap_median_ci_pct`: deterministic for a seed; constant samples -> 0; empty -> None; n=1 -> documented behavior; a skewed sample has a positive CI that shrinks as n grows;
  - the gate decision under both policies: strict fails on CV > 10 while median passes when the CI is tight, and vice versa; non-finite values always fail;
  - CLI parsing: `--gate-policy strict` (default), `--gate-policy median`, invalid value exits 2;
  - JSON schema: the new fields are present, the schema version is bumped, and a strict-policy report is otherwise byte-identical in its metric statistics to before.
- AC-3: `windows/benchmarks/README.md` documents the policy, its statistic, the 5% threshold and when each policy may be used for a claim.
- AC-4: On the Windows host, re-run the 50x packet with `--gate-policy median` (500 ms batch budget) and record the JSON under `windows/benchmarks/runs/` with a NOTES.md stating the policy and the result; the strict-policy verdict is recorded alongside.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-044/build/report.md` with the statistic definition, the policy table, the Windows run result under both policies, and limitations.
