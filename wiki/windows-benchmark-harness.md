---
type: reference
title: Windows Benchmark Harness
description: Windows application startup, typing, scroll and view change measurements alongside the kern-bench library protocol.
tags: [benchmarks, windows, rust, harness]
timestamp: 2026-12-30
status: stable
---
# Windows Benchmark Harness

`windows/crates/kern-bench` is the Windows-side measurement harness. KU-win-003 built v1 (JSON schema v2). [S1]

## Timing the application

Use `-SourceFind -FindRefresh -ReferenceEdits -EditDuringFind` with the [PowerShell driver](../windows/scripts/measure-windows.ps1) to exercise Source after the normal view round trip. The [client](../windows/scripts/measure-windows.cs) checks the Source window title for every edit. Query time includes entering ten characters, clicking Replace, the resulting edit and flushing the frame. The refresh interval starts at Undo and includes replacing the restored hit via the Replace command. Both are wall times. CPU covers the entire application run.

On 2026-12-30, [nine paired Source runs](raw/windows-2026-12-30-source-search-runs.csv) on the [37,890,301 byte fixture](raw/windows-2026-12-30-source-search-environment.json) measured medians of 130.74 and 22.47 ms for query through edit, 31.47 and 8.90 ms for refresh, and 1015.62 and 718.75 ms CPU. Median per-run typing p95 with Find open rose from 2.40 to 2.45 ms and private bytes at Find rose 0.17 MiB. [Seven rendered pairs](raw/windows-2026-12-30-rendered-search-runs.csv) on the [same fixture](raw/windows-2026-12-30-rendered-search-environment.json) measured 170.51 and 152.37 ms for query through edit and 9.18 and 8.88 ms for refresh. These are single-host observations. See the [intermediate comparisons and UI verification](raw/windows-2026-12-30-source-navigation.txt).

Use `-FindRefresh -ReferenceEdits -EditDuringFind` for an Undo followed immediately by Replace with Find still open. The [driver](../windows/scripts/measure-windows.cs) times Undo through the restored hit's replacement and frame flush. It sends the Replace command to the editor and checks the changed title, polling every 1 ms subject to the Windows scheduler. Real button clicks have [separate UI coverage](../windows/scripts/test-ui-windows.ps1). The overlap samples are a separate typing burst during a fresh search.

On 2026-12-30 the [eight initial pairs](raw/windows-2026-12-30-find-refresh-runs.csv) on the [37.9 MB fixture](raw/windows-2026-12-30-find-refresh-environment.json) cut the median refresh from 258 to 24 ms. Median per-run typing p95 during Find rose from 3.58 to 7.16 ms. A [diagnostic build](raw/windows-2026-12-30-find-reader.txt) showed the editor cloning its index in six out of ten first edits. Each [worker](../windows/crates/kern-view/src/find/projection/parallel.rs) now releases the index before inline parsing.

[Nine new pairs](raw/windows-2026-12-30-find-sections-runs.csv) with the [same control](raw/windows-2026-12-30-find-sections-environment.json) measured medians of 238.45 and 8.77 ms for Undo through Replace and 209.19 and 175.69 ms for the cold query through Replace. The median per-run typing p95 during indexing was 2.79 and 2.70 ms. The worst of 216 overlapping edits per build was 10.08 and 4.04 ms. The median sample after the initial replacement cost 2.84 MiB more private memory. Total process CPU medians across the exercise were 2828 and 1922 ms. These are local paired observations, with background work continuing through later steps.

The 2026-12-30 [file codec](../windows/crates/kern-shell/src/encoding.rs) runs used 9afb665 as the control. For [uniform CRLF](raw/windows-2026-12-30-crlf-10x-environment.json), join ten copies of `test-fixtures/native-editor-benchmark.md` with LF, replace every LF with CRLF, then pass the result once to `-Fixture`. In [twelve pairs](raw/windows-2026-12-30-crlf-10x-runs.csv) the median time from launch through repaint fell from 263 to 245 ms. With [mixed endings](raw/windows-2026-12-30-mixed-10x-environment.json), convert one copy first and pass `-Repeat 10`. The driver inserts nine lone LF separators. In [eleven pairs](raw/windows-2026-12-30-mixed-10x-runs.csv) the median fell from 321 to 255 ms. Median private bytes after open were about 99 MiB for uniform input and 136 MiB for mixed input in both builds. Mixed files require original bytes for a clean save. The runs include 24 input steps on a shared host and do not measure save throughput.

On 2026-12-30 [nine paired launches](raw/windows-2026-12-30-references-10x-runs.csv) compared 27d657e with [bounded parsing of reference definitions](../windows/crates/kern-core/src/definitions/context.rs). The [37.9 MB input](raw/windows-2026-12-30-references-10x-environment.json) has a reference near the start and a definition at the end. With `-ReferenceEdits` and 24 steps, median open fell from 526 to 264 ms and median process CPU from 1,063 to 547 ms. Median typing P95 was 1.40 and 1.33 ms respectively. Median scroll P95 rose from 3.72 to 4.06 ms. This measures a sparse reference section on a shared host. Files with ambiguous context or definitions throughout can still require a full parse.

On 2026-12-30 the [block summaries](../windows/crates/kern-core/src/block_index/summary.rs) moved after boundary detection. Independent workers read disjoint spans of the same rope when a scan covers at least 1,048,576 characters. Edits use the size of the reparsed span. [A local page edit](../windows/crates/kern-core/src/block_index/pages.rs) uses the same routine to refresh its line count, bracket state and content hash.

The [ten large pairs](raw/windows-2026-12-30-summary-10x-runs.csv) used the [37.9 MB fixture](raw/windows-2026-12-30-summary-10x-environment.json) and compared the e9012d8 checkpoint with the change above. Median Source entry fell from 74.8 to 36.9 ms, and median open from 293 to 244 ms. Whole-process CPU rose from 508 to 563 ms. The [twelve smaller pairs](raw/windows-2026-12-30-summary-1x-runs.csv) used the [3.8 MB fixture](raw/windows-2026-12-30-summary-1x-environment.json). Median open stayed near 110 ms and Source entry fell from 15.5 to 12.3 ms. Typing tails moved in opposite directions across these two sizes. These short runs on a shared host are diagnostic only.

The [PowerShell driver](../windows/scripts/measure-windows.ps1) copies a release build and a disposable fixture to a local volume. It launches each process with a private profile and can alternate two executables with `-Control`. It records file and binary hashes, environment, actual renderer and DPI alongside per-run samples in `windows/target/perf`. In WSL use the shared GPU queue. The [message loop](../windows/scripts/measure-windows.cs) times launch through first redraw, then input through synchronous repaint. Include child windows in the forced redraw because the [active tab](../windows/crates/kern-shell/src/win32/frame.rs) owns the editor surface. The driver checks dirty state, undo, both view switches and shutdown. Display composition, scanout and hardware input are outside those intervals. The driver uses nearest-rank percentiles per launch. Retain raw samples and follow the [claim requirements](../windows/benchmarks/CLAIMS-TEMPLATE.md) before drawing comparisons.

For in-progress search regressions use `-FindEdits -EditDuringFind`. The [driver](../windows/scripts/measure-windows.cs) times a replacement, undoes it, opens Find, issues a new query, clicks the document, types `-Steps` characters and checks undo. `OverlapSamplesMs` gives every key in order. The 4 ms pause before each key is outside the timed interval. Inspect the first key and maximum in addition to per-launch percentiles. A held search reader can cause an expensive index copy on that first edit.

On 2026-12-29, [12 pairs](raw/windows-2026-12-29-typing-find-readers-runs.csv) of the [37.9 MB case](raw/windows-2026-12-29-typing-find-readers-environment.json) tested releasing readers before thread joins. The slowest of 384 concurrent edits in that candidate was 4.79 ms. After sharing container paths and simplifying HTML recognition, [five paired launches](raw/windows-2026-12-29-typing-find-large-runs.csv) of the [same fixture](raw/windows-2026-12-29-typing-find-large-environment.json) gave medians of 111.2 and 98.9 MiB private at open, 251.8 and 133.2 ms from query to replacement, and 3.12 and 1.65 ms for each launch's median edit during Find. The worst key across those 160 overlapping edits per build was 4.91 and 5.20 ms. [Eight pairs](raw/windows-2026-12-29-typing-find-runs.csv) on the [3.79 MB fixture](raw/windows-2026-12-29-typing-find-environment.json) gave medians of 38.2 and 21.5 ms through replacement. Control was `fb29724` throughout. These are local exploratory results with varying system load.

The [December 29 fence diagnostic](raw/windows-2026-12-29-fence-runs.csv) starts at offset zero in a [1,100,019-byte fixture](raw/windows-2026-12-29-fence-environment.json) generated by [the desktop test](../windows/scripts/test-ui-windows.ps1). The control inserted before the opening fence, invalidating the entire code block. The corrected build inserts into the first body line. These three launches per binary exercise different edits. Use this trace to recognize the failure mode. [Regression tests](../windows/crates/kern-shell/tests/rendered_editing.rs) check the resulting text, undo, caret and size of the reparse directly.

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
