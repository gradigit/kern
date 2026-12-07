# KU-win-003 refinement ideas

Advisory brainstorm for the claim-safe benchmark harness. Nothing here is a gate: the unit's
AC-1..AC-6 already pass (see `build/report.md`). This document is input for choosing the next
Windows units and for deciding what "claim-safe" means as the harness grows from an in-process
microbenchmark into a process-level, cross-editor benchmark.

What v1 already gets right, and should not regress: content-addressed fixtures (SHA-256), recorded
environment, discarded warmup, batch-mean sampling for sub-millisecond ops, R type-7 percentiles
(matching the macOS harness), a CV gate that fails loudly instead of publishing noise, baselines
that are just saved reports, and hard errors on fixture or metric-set mismatch.

---

## 0. Executive summary

1. The statistics v1 ships are the right *shape* but are under-powered at the eval's `n=3` and the
   default `n=5`: a CV gate at n=3 has ±50 % relative uncertainty on CV itself, and a 10 %
   regression threshold at n=10 is below the 80 %-power detection floor when CV is 10 %. Keep the
   gate, but add sample-count guards, a bootstrap CI (cheap, distribution-free) and Mann-Whitney
   once n>=10, and stop treating p99 as a number before n>=100.
2. The single highest-value schema change is to persist **raw samples per metric**. Today only
   summaries are stored (`metrics.rs:30-40`), so no future CI/Mann-Whitney analysis can be
   recomputed from an archived run without re-running it. This is a small change with a large
   option value.
3. Process-level measurement is the real frontier: launch, window detection, readiness, first
   present, typing. It needs a small Win32 layer (job objects, EnumWindows, DWM timing, SendInput,
   Desktop Duplication, optionally PresentMon), and it should keep `kern-bench` a single binary
   with subcommands. Do it for Kern only first; the cross-editor roster depends on those
   primitives.
4. Recommended next two units: **KU-win-004 "bench v2: statistics + comparability"** (S/M, low
   risk) and **KU-win-005 "process-level open harness v0 (Kern only)"** (L, medium risk). The
   cross-editor roster unit should wait for KU-win-005.

---

## 1. Statistics

### 1.1 Where v1 is already honest

- Batch means (`bench.rs:130-143`) are the right call for 0.6 ms rope edits and 30 ms parses:
  they dilute a scheduler hiccup across repetitions and keep the sample about the operation.
- CV is the right *cheap* stability signal, and the gate is strict (`>` so exactly 10 % passes,
  `gate.rs:22-33`), which matches the documented policy.
- The regression decision is strict at the boundary (`gate.rs:62-81`), and a baseline from a
  different fixture is a hard error (`gate.rs:95-100`) rather than a silent comparison.
- The variance gate failing the run (exit 1) rather than publishing a number is the correct
  default for a shared machine.

### 1.2 Sample-count math (why n matters)

Approximate standard errors, normal-ish latency data, `c` = true CV, `n` = samples. These are
rules of thumb for choosing defaults and for deciding when a gate is meaningful, not exact
confidence statements.

| n | SE(CV) ≈ c/√(2(n−1)) | SE(median) ≈ 1.253·c/√n | SE(p95) ≈ 2.11·c/√n | Unpaired MDE at 80 % power, c=10 % | Min two-sided Mann-Whitney p |
|---:|---:|---:|---:|---:|---:|
| 3 | 0.50·c | 7.2 % | 12.2 % | 28.6 % | 0.100 |
| 5 | 0.35·c | 5.6 % | 9.4 % | 22.2 % | 0.008 |
| 10 | 0.24·c | 4.0 % | 6.7 % | 15.7 % | 1.1e−5 |
| 20 | 0.16·c | 2.8 % | 4.7 % | 11.1 % | ~2e−8 |
| 30 | 0.13·c | 2.3 % | 3.9 % | 9.1 % | ~1e−11 |
| 100 | 0.07·c | 1.3 % | 2.1 % | 5.0 % | ~1e−28 |

Consequences:

- **The CV gate is a smoke alarm at n=3.** With true CV 10 %, the observed CV at n=3 is plausibly
  5-15 %; the gate can pass a noisy metric or fail a stable one by luck. It becomes a defensible
  gate around n>=10 and a good one at n>=20.
- **A 10 % regression threshold at n=10 is at/below the detection floor** for unpaired samples at
  CV 10 % (MDE ≈ 16 %). Either raise n for regression runs or accept explicitly that the gate only
  catches large regressions. The README/table should say which.
- **Mann-Whitney cannot even reach p<0.05 below n=4 per group** (complete separation gives
  p=0.10 at 3+3). With ties (batch means often tie) the floor is worse. Practically: n>=10 per
  side.
- **p99 is display-only** until n>=100: at n=30 the p99 rank is 28.7, i.e. it is a smoothed max.

Recommendation: default `--runs 10` (keep `--quick` = 5 for laptops), hard-warn below 5, and add a
`statistics.power` block to the report (`n`, `mde_pct_at_80_power`, `p95_is_diagnostic`,
`p99_is_diagnostic`) so a reader cannot mistake a low-power run for a claim.

### 1.3 When bootstrap CI is needed

Not for the intra-run variance gate: CV plus a robust spread is enough there. Bootstrap becomes
necessary when the question is *"is the difference real?"*:

- **Regression vs a saved baseline (unpaired).** With n>=10 per side, bootstrap the distribution
  of the median ratio (10 000 resamples, SplitMix64 seeded 42 for reproducibility, percentile
  method) and report `ci_lower`/`ci_upper` alongside the point ratio. Gate: point ratio beyond
  threshold **and** MWU p<0.05 (see 1.4), or the more conservative "CI lower bound above 1.0".
  The point-estimate gate alone will fire on drift.
- **Cross-editor comparison.** Mandatory: the claim gate in `wiki/windows-benchmark-roster.md`
  is explicitly "p<0.05 and lower CI of the ratio above the practical threshold".
- **Interleaved A/B (paired).** If baseline and current binaries are run alternately in the same
  session, bootstrap the *paired* median difference; drift cancels and the CI narrows by a large
  factor (3-10× when drift dominates). This is the highest-power change available and it costs
  only scheduling work, not samples.

Implementation is cheap: 10 000 resamples × 30 samples is ~300 k operations, microseconds. Seed it
and record the seed and resample count in the report so a CI is reproducible.

### 1.4 When Mann-Whitney is needed

Once the harness compares *different things* (editor A vs B, commit A vs B), not merely repeats of
the same binary:

- Use the exact distribution when n<=8 and there are no ties; otherwise the normal approximation
  with tie correction (the Python `scripts/bench-regression-check.py` already does this).
- Apply **Holm-Bonferroni** across metrics. With 5 metrics, uncorrected α=0.05 gives a 22.6 %
  family-wise false-positive rate per run; that is how benchmark gates become flaky and then get
  ignored.
- Pair it with the practical gate: `p < 0.05` **and** `|Δmedian| > max(5 %, absolute floor)`, and
  additionally require p95 not worse when n>=30. This mirrors the macOS regression policy
  (`BENCHMARKS.md:344-351`).

### 1.5 p50 headline, p95 tail

Yes: p50 stays the headline, but the tail must be visible and gated separately.

- Headline comparisons: p50 (median), with a bootstrap CI.
- Tail: p95, gated only when n>=30; p99 displayed with a diagnostic marker until n>=100.
- Add `p95_over_p50` to the stats and a gate option (macOS variance gate uses a
  `--max-p95-over-p50` threshold, e.g. 1.10). For batch means this ratio should be near 1; a
  sudden 1.5 means a hiccup leaked into a sample.
- Important caveat: batch means measure throughput, and the p95 of batch means is **not** the
  p95 a user experiences on a single keystroke. Do not reuse batch means for process-level
  open/typing latency; those must be single-event samples.

### 1.6 Machine-load noise: detect and mark, never delete

Policy: three verdicts instead of pass/fail.

- `official`: variance gate passed, control within band, environment clean.
- `partial`: missing data, roster mismatch, failed metric, timeout.
- `diagnostic`: machine state suspect (load, thermal/frequency, battery, dirty tree). Still a
  valid number to look at, never a claim.

Mechanisms, cheapest first:

1. **Control metric.** Run a fixed workload (e.g. SHA-256 over 4 MB, or a 32 MB memcpy) once per
   run and record `control_ms`. If `control_ms` deviates > 20 % from the baseline's control, mark
   the run `diagnostic` with reason `machine_slow:control`. This catches external load that the
   metric itself might hide.
2. **System state sampling.** Windows: `GetSystemTimes` idle delta over the run → CPU busy %;
   `GlobalMemoryStatusEx` → available MB; `CallNtPowerInformation(ProcessorInformation)` →
   current/max MHz; `GetSystemPowerStatus` → AC vs battery; active power scheme via
   `PowerGetActiveScheme`. Record start and end values. Laptops on battery are diagnostic-only.
3. **Interleave** when comparing two builds or editors: round-robin A/B per run, shuffle order
   with a recorded seed. This is the only technique that actually cancels slow drift rather than
   detecting it after the fact.
4. **Mark outliers, keep them.** Flag samples beyond `median ± 3·MAD`, keep the raw value, set
   `outliers_flagged` in the report. No silent trimming: the slow tail is the user experience
   (`BENCHMARKS.md:308`).
5. **Rotate metric order per run** (see quick wins): today every run executes metrics in the same
   order (`main.rs:71-78`), so a monotonic thermal drift systematically biases the first metric
   against the last.

### 1.7 Concrete v2 schema additions

- `metrics.<name>.samples_ms: [f64]` (`#[serde(default)]` so old baselines still load) plus
  `median_ci95: [f64]`, `p25`, `p75`, `iqr`, `p95_over_p50`, `mad`.
- `statistics: { resamples, seed, mde_pct_at_80_power, low_power: bool }`.
- `control: { name, ms }` and `machine_state: { cpu_busy_pct, mhz_start, mhz_end, mem_available_mb, power }`.
- `verdict: { classification, reasons: [] }` and a split exit code (see quick wins).

---

## 2. Process-level measurement

### 2.1 What to measure (definitions first)

Borrow the macOS/roster vocabulary and make each definition testable:

| Metric | Definition | Sample unit |
|---|---|---|
| cold open | process created after cache drop, app not already running | one launch |
| warm open | process created with the editor already used once this session | one launch |
| window visible | top-level visible window owned by the PID, non-empty DWM frame | one launch |
| open-ready | window visible **and** a typed character appears and can be undone | one launch + input probe |
| first paint | first DWM present of that window after launch | one launch |
| document-complete | full-fidelity traversal/verification done (app marker) | one launch |
| typing latency | key input timestamp → glyph present on screen | one keystroke |
| quit latency | WM_CLOSE → process exit | one launch |

The roster is explicit that open-ready and document-complete are different claims
(`wiki/windows-benchmark-roster.md:34`), and the macOS experience is that a composite Kern metric
vs a Zed hook is a fairness caveat (`wiki/benchmarks.md:36-39`). On Windows, define the official
metric **externally** (window + UIA/typed-char probe) for every editor, and treat app-side hooks
as diagnostics. Otherwise the harness will happily compare two different readiness boundaries.

### 2.2 Windows mechanism per stage

| Stage | Primary mechanism | Cheap fallback | Notes |
|---|---|---|---|
| launch | `CreateProcessW` + job object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) | `std::process::Command` | job object guarantees cleanup after a crash |
| window found | `EnumWindows` + `GetWindowThreadProcessId` + `IsWindowVisible` + `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` | same | poll at 5-10 ms; event-driven via `SetWinEventHook` later |
| process idle | `WaitForInputIdle` (classic Win32 only) | none | weak for Electron/WinUI; record, don't trust |
| first present | PresentMon ETW CSV (`--process_id`, `--terminate_after_timed`) or DXGI Present ETW | `DwmFlush` loop + `DwmGetCompositionTimingInfo` frame counter | PresentMon is the honest instrument; `DwmFlush` is a vsync clock, not proof of first paint |
| readiness | app writes a ready file/pipe (protocol like macOS `bench_ready`), or UIA document text | UIA TextPattern | ready-file handshake is the most reliable and is editor-agnostic if the protocol is |
| input | `SendInput` key events, cadence 50-250 ms | same | requires foreground window; UIPI blocks elevated targets |
| typing ack | Desktop Duplication (`IDXGIOutputDuplication::AcquireNextFrame`) frame diff around the caret | UIA text-changed event timestamp | app-side ring buffer of (input QPC, present QPC) is far more accurate; support it as an optional protocol |
| quit | `PostMessage(WM_CLOSE)` → `WaitForSingleObject(process)` | `TerminateProcess` after timeout | record graceful vs forced |
| memory | `K32GetProcessMemoryInfo` (working set) | same | record at ready and after open |

Environment preconditions to record per run: AC power, power scheme, display refresh rate,
DWM composition on, DPI awareness (`SetProcessDpiAwarenessContext` must be set before any window
call), interactive session (Desktop Duplication fails on locked/RDP sessions), Defender exclusion
for the bench and editor directories (real-time scanning perturbs launch by tens to hundreds of
ms and will show up as "editor variance").

Cold open on Windows is genuinely hard: the file cache is not per-process. Options are
`SetSystemFileCacheSize` (needs SeIncreaseQuotaPrivilege), a standby-list purge, or "after reboot"
with a recorded marker. v0 should record `mode=warm` only and never claim cold until one of these
is implemented and verified.

### 2.3 Module boundaries inside `kern-bench`

Keep one binary, add subcommands (`micro`, `open`, `typing`, `cross`, `gate`, `archive`) so the
current behavior stays the default and the new path is additive.

```
windows/crates/kern-bench/src/
  main.rs              subcommand dispatch
  cli.rs               flags per subcommand
  metrics.rs           shared stats (add samples + CI)
  env.rs               environment + machine fingerprint
  report.rs            schema v2 (runs, raw samples, classification)
  gate.rs              variance / regression / claim gate
  micro/bench.rs       current workloads (moved, unchanged)
  process/
    mod.rs
    launch.rs          CreateProcessW, job object, profile dirs, child env
    window.rs          EnumWindows, DWM bounds, visibility, foreground activation
    ready.rs           ReadinessProbe trait: ReadyFile | UiaDocument | WowHook | FirstPresent
    input.rs           SendInput, cadence, keymap, undo probe
    capture.rs         Desktop Duplication frame diff, DwmFlush timing
    etw.rs             PresentMon child process + CSV parser (feature-gated)
  roster/
    mod.rs             RosterEntry, TOML loader, exe resolution, version probe
    classify.rs        official/partial/diagnostic + reasons
  archive.rs           artifact packet writer, manifest, history append
```

`bench.rs` stays as-is under `micro/`; `process/`, `roster/` and `archive.rs` are new and
Windows-gated (`#[cfg(windows)]`).

### 2.4 Unsafe and dependency policy

The crate currently has `#![forbid(unsafe_code)]` (`main.rs:10`). `forbid` cannot be overridden by
an `allow`, so this must become `#![deny(unsafe_code)]` with `#[allow(unsafe_code)]` only on the
`process`/`roster` Win32 modules, or the Win32 layer moves into a small `kern-bench-win32` crate.
Prefer the latter if the surface grows: the portable parts stay `forbid(unsafe_code)`.

Use `windows-rs` (matches the program decision) rather than hand-written FFI; the feature list is
the usual Foundation/Threading/JobObjects/WindowsAndMessaging/Input/Accessibility/Dwm/Dxgi/Power/
SystemInformation split. PresentMon is an external tool, not a Rust dependency.

### 2.5 Staging

- **v0 (Kern only, warm):** launch, window visible, ready-file handshake, quit; artifact packet.
  No input, no ETW. Proves lifecycle and cleanup.
- **v1:** SendInput typing probe + Desktop Duplication ack → typing latency and open-ready.
- **v2:** PresentMon first paint and frame stats.
- **v3:** cold open with a verified cache-drop method; multi-editor roster.
- **v4:** cross-editor comparison with Holm-corrected statistics.

---

## 3. Cross-editor harness

### 3.1 Roster config

Move editors out of Rust and into a checked-in `bench/roster.toml` (or JSON). Per entry: `id`,
`name`, `bracket` (B1 plain text / B2 WYSIWYG / B3 stress / B4 terminal floor, per
`wiki/windows-benchmark-roster.md:11-15`), exe resolution list (env override, PATH, known install
dirs, registry `App Paths`), version probe, launch args, profile isolation args, cleanup process
names, per-suite claim eligibility, and readiness strategy. Never merge leaderboards across
brackets; record the bracket in every artifact so a headline claim can be checked for
same-bracket status.

### 3.2 Per-editor lifecycle

- Isolated profile/data dir per editor per run (`--user-data-dir` for Chromium apps, Zed's
  `--user-data-dir`, portable-mode flags where available), under
  `%TEMP%\kern-bench\profiles\<editor>\<run-id>`.
- First-run onboarding suppression (welcome tabs, telemetry prompts, extension installs) via
  pre-seeded settings; otherwise the run measures onboarding, not the editor.
- Pin the editor version in the roster and record the detected version; an unpinned or changed
  version makes the run `partial`.
- Launch once as warmup, then measure; kill via the job object; verify no orphan processes before
  the next editor (a leaked Electron process invalidates the next run).
- Record per-editor failure modes as data: `cannot_render_fixture` (Typora on the 3.6 MB fixture,
  `BENCHMARKS.md:237-250`), `timeout`, `crash`, `window_never_visible`.

### 3.3 Fixture neutrality

The macOS policy is explicit: the cross-editor fixture is content-neutral
(`BENCHMARKS.md:19`). Add a lint that fails the run if the fixture contains editor names,
absolute paths, benchmark numbers, or HTML/comments aimed at one editor; require the fixture
SHA-256 to match the roster's pinned value; forbid `KERN_BENCH_FIXTURE` overrides in official
runs (env override is fine for diagnostics). Also verify the fixture parses under strict
CommonMark/GFM (no Kern extensions) so every editor gets the same document.

### 3.4 Claim-safety classification

Mirror the macOS `RunClassification` idea: classification is computed **from recorded facts**, not
passed in as a flag.

```
classification: "official" | "partial" | "diagnostic"
partial_reasons: [roster_mismatch, missing_metric:<name>, editor_version_unpinned:<id>,
                  fixture_override, fixture_not_pinned, timeout:<id>, failure:<id>, ...]
diagnostic_reasons: [machine_slow:control, battery, thermal_mhz_drop, dirty_tree, non_ac_power]
claim_eligible: bool   # official && !diagnostic && variance_gate.passed && roster exact
```

A run with a diagnostic reason can still be official in the roster sense; it just cannot back a
claim. This three-state model is what prevents "it looked fine" from becoming a published number.

### 3.5 Artifact packet

Per run, a directory (gitignored, like macOS `benchmark-archive`):

```
benchmark-archive/runs/<ts>-<suite>/
  results.json          schema v2: raw runs, samples, stats, classification
  results.md            human table
  env.json              machine, OS build, power, display, toolchain
  roster.lock.json      exact roster + versions used
  fixture.json          path, sha256, bytes, neutrality lint result
  logs/<editor>-<run>.{stdout,stderr}.log
  traces/presentmon-<editor>.csv        (optional)
  MANIFEST.sha256
```

`results.json` must contain raw per-run samples, not only summaries, or the archive cannot be
re-analysed later. Keep a committed `benchmark-history/history.jsonl` (one line per run/metric)
as the durable trend record while the archives stay gitignored.

### 3.6 Baseline per machine

Baselines are only meaningful on the machine that produced them. Add a machine fingerprint to
`environment`:

- OS build (`RtlGetVersion`), architecture, CPU brand (registry `ProcessorNameString`), physical
  cores, RAM (`GlobalMemoryStatusEx`), and optionally GPU adapter name.
- `machine_id = sha256(canonical string)[..16]`.

`--baseline` refuses a mismatched `machine_id` (hard error, `--allow-cross-machine` to override
with a warning). Baselines live outside the repo per machine
(`%LOCALAPPDATA%\kern-bench\baselines\<machine_id>\<suite>.json`), with one canonical reference
baseline for the pinned CI runner. The current harness only checks the fixture SHA
(`gate.rs:95`), so a Linux baseline compared on Windows would silently produce nonsense today.

---

## 4. CI and regression tracking

### 4.1 Baselines: in-repo vs per-machine

Both, with different roles:

- **Per-machine baselines** (not committed): the source of truth for regression gating. Keyed by
  `machine_id` + suite + fixture SHA + harness schema version.
- **In-repo reference baseline** for the pinned CI runner only: committed as an artifact of the
  runner image, refreshed deliberately on a version bump, never on every PR.
- Never commit laptop baselines; they will poison every other machine's comparison.

### 4.2 Threshold policy

Per-metric, tiered, and explicit about sample counts:

| Condition | Policy |
|---|---|
| n>=10, variance gate pass | hard gate: p50 +10 % (or metric-specific), p95 +20 % when n>=30 |
| n<10 or variance gate fail | report-only; CI warning, not failure |
| p99 | never gates |
| sub-millisecond metrics | absolute floor (e.g. 0.2 ms) in addition to the percentage |
| control metric deviation >20 % | run is diagnostic; no gate verdict |

Metric-specific thresholds matter: parse is stable (CV ~2 %) while the flat-string edit is
memory-bandwidth-bound and noisier; one global 10 % threshold is either too loose or too tight
depending on the metric.

### 4.3 Flake handling

- A failed gate triggers one automatic re-run with fresh interleaved samples; only fail CI if
  both attempts fail. Record `attempts: 2` in the artifact so a retry cannot hide a regression.
- Quarantine list with an expiry date and a linked issue; an expired quarantine fails CI.
- Benchmark CI should be label-triggered (`/bench`) or nightly, not on every PR: wall-clock
  benchmarks on shared runners otherwise teach everyone to ignore the check.
- Serialize benchmark jobs on the runner (`concurrency` group) so two jobs never share the GPU/CPU.

### 4.4 Dashboard

Cheap and durable: `benchmark-history/history.jsonl` → generated `benchmark-history/index.md`
trend table (and a PR comment with the delta table). If a visual dashboard is wanted later, it can
read the same JSONL. Do not build a service for this.

---

## 5. Quick wins in the current code

Ordered by value; all inside `windows/crates/kern-bench/**` except where noted.

| # | Change | Where | Why |
|---|---|---|---|
| 1 | Persist raw samples (`samples_ms`) with `#[serde(default)]` | `metrics.rs:30-40`, `report.rs:86` | Without raw data, bootstrap/Mann-Whitney can never be recomputed from an archive; old baselines still parse |
| 2 | Baseline comparability beyond fixture SHA: `config.edits`, `edit_seed`, `batch_budget_ms`, `document`, OS/arch, `machine_id` | `gate.rs:89-110` | A harness default change silently invalidates old baselines today |
| 3 | Machine fingerprint + power/thermal/load fields in `EnvironmentRecord` | `env.rs:63-88` | Baselines and claims are machine-bound; the schema has no machine identity |
| 4 | `--edits`, `--seed`, `--batch-ms` flags recorded in `config` | `bench.rs:21-29`, `cli.rs:12-20` | The workload is currently only reproducible by editing source |
| 5 | Split exit codes: 1 regression, 3 variance gate, 4 equivalence (or emit a JSON `verdict`) | `main.rs:144-154` | CI cannot distinguish "noisy" from "regressed" without parsing JSON |
| 6 | Warn/mark when `n<5`; footnote p99 as diagnostic when `n<100`; add `p95_over_p50` | `cli.rs:8`, `metrics.rs:30-40`, `report.rs:112-164` | Prevents low-power numbers from reading as claims |
| 7 | Add `p25`, `p75`, `iqr` to stats | `metrics.rs:30-40` | Matches the macOS JSON schema and costs ~6 lines |
| 8 | Rotate metric execution order per run with a recorded seed | `main.rs:71-78` | Removes fixed-order thermal bias between metrics |
| 9 | Resolve the repo root from `current_dir()` walk-up first, `CARGO_MANIFEST_DIR` fallback | `env.rs:17-29` | The compile-time path is wrong when the binary is copied to another machine |
| 10 | `CREATE_NO_WINDOW` for `rustc`/`cargo`/`git` probes on Windows | `env.rs:91-116` | Otherwise every run flashes console windows and can steal focus |
| 11 | Refuse (or annotate) `--save-baseline` on a dirty tree | `env.rs:86`, `main.rs:139-142` | `git_dirty` is recorded but never used; a baseline from uncommitted code is unreproducible |
| 12 | `--json` plus a table on stderr (or `--table`) | `main.rs:133-137` | CI logs stay readable while stdout stays machine-readable |
| 13 | Record `tool_version` (`CARGO_PKG_VERSION`) and the baseline's `generated_unix_s` in the comparison | `report.rs:14-15`, `gate.rs:104-109` | Baseline provenance is currently only the file path |
| 14 | `--quick` profile (runs 5, fewer edits) | `bench.rs:21-29` | A full default run is minutes; laptops need a short honest mode |

---

## 6. Ranking and next 2 units

Impact/effort/risk are relative to the Windows program goal ("fastest WYSIWYG Markdown editor on
Windows, without becoming dishonest about the claim").

| Rank | Candidate unit | Impact | Effort | Risk | Notes |
|---:|---|---|---|---|---|
| 1 | **KU-win-004: bench v2 — statistics + comparability** (raw samples, bootstrap CI, Mann-Whitney+Holm, machine fingerprint, low-power warnings, exit codes, quick wins 1-14) | 5 | M | Low | No Win32; unblocks every later claim; all changes inside `kern-bench` |
| 2 | **KU-win-005: process-level open harness v0 (Kern only)** (subcommands, Win32 module, launch/window/ready-file/quit, artifact packet, classification skeleton) | 5 | L | Medium | Win32 unsafe surface, foreground activation and Defender are the real risks; do warm-only |
| 3 | KU-win-006: cross-editor roster v0 (roster TOML, per-editor lifecycle, classification, fixture neutrality lint) | 5 | L | High | Depends on KU-win-005 primitives; fairness/readiness-boundary risk |
| 4 | KU-win-007: noise honesty v2 (control metric, load/thermal sampling, interleaving, diagnostic marking) | 4 | M | Low | Could be folded into KU-win-004 |
| 5 | KU-win-008: baseline/CI policy + dashboard (per-machine baselines, threshold table, flake retries, history) | 3 | M | Low | Only valuable once there is process-level data |

**Recommendation: KU-win-004 first, KU-win-005 second.** KU-win-004 is small, low-risk and makes
every number the program ever publishes auditable; KU-win-005 is the dependency for the
cross-editor roster and is where the remaining honesty questions (readiness boundary, cold open,
input injection) actually live. Do not start the cross-editor unit before the process-level
primitives exist, and do not let v0 of the process harness claim cold-open numbers.

---

## 7. Open questions

1. Is the official Windows readiness metric the external probe (window + typed char) or an app
   hook? The macOS harness has both and documents the fairness caveat; Windows should pick one
   before the roster unit.
2. Cold open: cache-drop method (`SetSystemFileCacheSize` with privilege) or "after reboot" only?
   Until one is verified, cold is a recorded flag, not a metric.
3. Does the CI runner get a dedicated machine? If not, only report-only benchmarks are honest
   there.
4. Where does the Windows evidence live long-term: `benchmark-archive/` (gitignored) plus
   `benchmark-history/` (committed), matching macOS, or something else?
5. Should the microbenchmark keep batch means only, or also report single-op tail samples for
   edit latency? Batch means are right for buffer comparison, but they hide the tail by design.
