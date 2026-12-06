---
type: reference
title: Kern Benchmark Pipeline
description: Benchmark suites, fixtures, claim-safety rules, and the supported and unsupported Kern-vs-Zed claims.
tags: [benchmarks, performance, zed, claim-safety]
timestamp: 2026-12-07
status: verified
---
# Kern Benchmark Pipeline

## Suites and fixtures
Four cross-editor suites: `benchmark`, `benchmark_open_ready`, `benchmark_full_fidelity`, `wow_internal`. Committed fixtures include `native-editor-benchmark.md` (~3.6 MB, feature-dense), `cross-editor-benchmark.md` (~18 KB, GFM-only), `stress-test.md`, `ultimate-stress-test.md`, and `mega-stress-test.md`. Fixture identity is SHA-256 hashed into every report. [S1]

## Harness
`scripts/kern-bench` is a macOS-only Swift package using ScreenCaptureKit, CoreGraphics, and Accessibility. It launches editors, detects windows, injects input, captures frames, and writes JSON reports. The wrapper `scripts/cross-editor-benchmark.sh` applies claim-safe defaults (10 runs, 1 warmup, 1500 ms cooldown). Statistics are R type-7 percentiles with seeded bootstrap CIs; regression detection uses Mann-Whitney U with a p<0.05 and |Δmedian| > max(5%, 50 ms) gate. [S2]

## Claim safety
A run is `official` only if the roster exactly matches the suite's claim-safe roster, run counts and cooldowns are met, no profile overrides are injected, thermal is 100% throughout, permissions are present, the fixture hash is recorded, and every required metric is present without failures or timeouts. [S3]

## Current official numbers (2026-03-13, 3.6 MB fixture, warm, 10 runs)
| Editor | Open p50 | Full-fidelity p50 | Full-fidelity p95 |
|---|---:|---:|---:|
| Kern | 295.06 ms | 3113.35 ms | 3629.27 ms |
| Zed | 1202.36 ms | 1202.36 ms | 1219.23 ms |

## What the data supports
- Kern is materially faster than Zed on **open latency** (~4x at p50). [S4]
- Kern does **not** beat Zed on **full-fidelity completion**; the repo says so plainly. [S4]
- Strict CommonMark/GFM conformance is 652/652 and 670/670 on the pinned corpora. [S5]

## What it does not support
- A general "Kern is faster than Zed" claim.
- Claims against VS Code, Sublime Text, or TextEdit: they are in locked roster v1, but no numbers are published.
- The 2026-03-08 interleaved diagnostics: explicitly not claim-safe (Kern p50 5719 ms interleaved vs 2988 ms single-editor). [S4]

## Caveats before reusing this for Windows
- The Zed used is a **fork** with a custom bench-ready hook (`~/Projects/zed-fork-bench`), not stock Zed. [S6]
- Kern's open metric is a composite (`windowVisibleMs + wow_open_ready`); Zed's is the hook time. [S6]
- In the published table Zed's open and full-fidelity p50 are identical, which suggests the hook's readiness boundary may be the same for both suites.
- Raw archives are gitignored, so only the table survives, not the runs.

## Sources
[S1] Local: BENCHMARKS.md:3-19
[S2] Local: scripts/kern-bench; BENCHMARKS.md:332-351
[S3] Local: scripts/kern-bench/Sources/KernBench/RunClassification.swift:140-222
[S4] Local: BENCHMARKS.md:21-47
[S5] Local: docs/plans/markdown-spec-failure-tracker.md:18-27
[S6] Local: scripts/cross-editor-benchmark.sh:787, 1032-1055; KernBenchMain.swift:1067-1102
