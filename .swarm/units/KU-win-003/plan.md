# KU-win-003 plan

## Approach A (chosen)
- Keep `kern-bench` as a single binary with a small CLI parser (std args; no clap dependency unless it earns its keep).
- `metrics.rs`: metric sample collection, R type-7 percentile, mean, SD, CV.
- `env.rs`: fixture SHA-256 (`sha2`), OS/arch, available parallelism, git commit via `git rev-parse HEAD`, cargo/rustc version via `cargo --version`/`rustc --version` (best effort, recorded as null if unavailable).
- `report.rs`: serde structs + `serde_json`; schema version string; human table printer.
- `gate.rs`: variance gate (CV <= 10%) and baseline comparison (p50 ratio > 10% => regression); exit codes 0 pass, 1 regression, 2 error.
- Warmup runs are discarded; N measured runs; each metric reports p50/p95/p99.

## Approach B (rejected for v1)
- Bootstrap CI and Mann-Whitney: correct long-term, but needs more samples than a laptop bench can afford; deferred to the cross-editor harness unit where run counts are 30+.

## Risks
- Noisy laptop timings: the variance gate may fail often; document that a failed gate is diagnostic-only, not a claim.
- `git rev-parse` from a subdirectory: run with `--show-toplevel`-derived cwd or accept the failure and record null.
- JSON schema drift: pin `schema_version` and test round-trip.

## Rollback
Revert `windows/crates/kern-bench` to the previous commit; no other files are touched.
