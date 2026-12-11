# KU-win-034 plan

## Approach A (chosen)
- `kern-shell/src/latency.rs`: `LatencyLog { file: Option<File>, start: Instant, enabled }`, `LatencyLog::from_env()`, `record(event: &'static str, phase: &'static str, dur: Duration)`, `flush`; CSV with a version header; static fields only.
- Instrument `App::handle` and the expensive internal phases (open, edit apply, layout sync, find, decoration, save) with `Instant` guards that are no-ops when disabled. Keep the data flow unchanged; differential tests compare outputs with the log on and off.
- `kern-shell/src/bin/shell-bench.rs`: load a fixture, then measure: open-to-first-layout, N command applications by kind, a find query, a decoration sweep; print JSON with fixture hash, env, and p50/p95 over runs. Reuse the existing perf helpers where possible.
- `windows/benchmarks/README.md`: packet layout, metric repeatability rules (same machine/session/DPI, N>=50 for claims, raw data published), and `CLAIMS-TEMPLATE.md` with bounded-wording rules.
- Rewrite `windows/BRING-UP.md` from the current feature set.

## Approach B (rejected)
- Adding shell rows to `kern-bench` (a core-only harness): would add a cross-crate dependency and churn the claim-safety code; the shell bench is a separate binary in the same packet.

## Risks
- Instrumentation overhead when disabled must be zero-ish; test the disabled path.
- Timing noise on a shared machine: the packet rules say diagnostic-only unless quiet.
- Latency file location and cleanup; rotation size cap.
- Keeping the bench environment record consistent with `kern-bench`'s schema.

## Rollback
Revert the commit; no behavior depends on the log or bench.
