---
type: reference
title: Windows Benchmark Harness
description: Windows application startup, typing, scroll and view change measurements alongside the kern-bench library protocol.
tags: [benchmarks, windows, rust, harness]
timestamp: 2026-12-29
status: stable
---
# Windows Benchmark Harness

`windows/crates/kern-bench` is the Windows-side measurement harness. KU-win-003 built v1 (JSON schema v2). [S1]

## Timing the application

The [PowerShell driver](../windows/scripts/measure-windows.ps1) copies a release build and a disposable fixture to a local volume. It launches each process with a private profile and can alternate two executables with `-Control`. It records file and binary hashes, environment, actual renderer and DPI alongside per-run samples in `windows/target/perf`. In WSL use the shared GPU queue. The [message loop](../windows/scripts/measure-windows.cs) times launch through first redraw, then input through synchronous repaint. Include child windows in the forced redraw because the [active tab](../windows/crates/kern-shell/src/win32/frame.rs) owns the editor surface. The driver checks dirty state, undo, both view switches and shutdown. Display composition, scanout and hardware input are outside those intervals. The driver uses nearest-rank percentiles per launch. Retain raw samples and follow the [claim requirements](../windows/benchmarks/CLAIMS-TEMPLATE.md) before drawing comparisons.

The 2026-12-29 [sidebar smoke runs](raw/windows-2026-12-29-sidebar-runs.csv) compare two intermediate builds, both with the heading pane open. The [control](raw/windows-2026-12-29-sidebar-environment.json) rebuilt the document reference map while generating heading labels on every edit. The fix passes the [view's rebased map](../windows/crates/kern-view/src/state.rs) into [decoration](../windows/crates/kern-core/src/display.rs), and [redraws only the changed range](../windows/crates/kern-shell/src/win32/frame/sidebar.rs). A separate [10× check](raw/windows-2026-12-29-sidebar-10x-runs.csv) used [the fixed build alone](raw/windows-2026-12-29-sidebar-10x-environment.json). Three launches per case while other tests ran are diagnostic only. Reproduce the cache invariant with `drawing_and_following_headings_after_typing_reuses_rebased_references` in [sidebar.rs](../windows/crates/kern-shell/src/outline/sidebar.rs).

The 2026-12-27 desktop smoke runs used an intermediate MSVC build with on-demand layout and the earlier hybrid default. The [alternating runs](raw/windows-2026-12-27-paging-runs.csv) and [environment](raw/windows-2026-12-27-paging-environment.json) identify both binaries by SHA-256. The [larger fixture runs](raw/windows-2026-12-27-paging-10x-runs.csv) used [ten copies](raw/windows-2026-12-27-paging-10x-environment.json). Background workloads were active. Use these files to debug the measurement path only.

## What the library records
- Fixture path and SHA-256; document bytes, chars, lines, and parse events.
- Environment: OS, arch, CPU count, rustc/cargo versions, git commit and dirty flag. Machine identity is recorded but not enforced in v1.
- Warmup runs are discarded; N measured runs; per-metric p50/p95/p99, mean, SD, CV; batch repetition counts.
- `measurement_mode: "library-warm"`: this mode covers calls within one process. Use the application driver above for the Win32 loop.

## Gates
- **Variance gate:** CV <= 10% (configurable with `--max-cv`, diagnostic only) and n >= 3; non-finite values fail.
- **Batch budget:** each sample repeats its operation until 200 ms of measured time by default; `KERN_BENCH_MIN_BATCH_MS` overrides it (500 ms was used for the Windows claim run to stabilize sub-millisecond metrics).
- **Baseline comparison:** validates tool, schema, fixture SHA, edit count/seed, and the baseline's own gate and equivalence verdict before running. A regression requires the p50 delta to exceed the threshold (default 10%) and the pooled noise; this is a heuristic, not a significance test.
- **Exit codes:** 0 pass, 1 regression or gate failure, 2 usage/baseline error.
- `--save-baseline` refuses to persist a failed-gate or failed-equivalence run.

## Known limits
- At n=3 the CV gate is a smoke alarm; p95 needs n>=30 and p99 n>=100 to be meaningful.
- Between-window drift on a shared machine can exceed within-run CV; the noise-aware rule reduces but does not eliminate false regressions.
- Bootstrap CI and Mann-Whitney are deferred to the bench statistics unit (KU-win-004).

## Sources
[S1] Local: windows/crates/kern-bench; .swarm/units/KU-win-003/reconciliation.md
