# KU-win-041 regression review

Role: regression reviewer. Unit: DirectWrite text rendering (metrics + painter + GDI fallback).
Baseline: HEAD `0ca8aed` (the brief named `7d7ace7`; `0ca8aed` is its child, an OKF-pilot commit that touches only `wiki/`).
Working tree: uncommitted unit changes plus `.swarm/program.md` (orchestrator).

Verdict: **pass-with-findings** (no S1/S2; the GDI path is unchanged and every gate reproduces).

Severity scale: S1 blocker, S2 major, S3 minor, S4 trivial. Confidence: high / medium / low.

## Summary

- No test removed or weakened: no `#[test]`, `#[ignore]` or assertion was removed from any tracked file (the only tracked source changes are `gdi.rs`, `lib.rs`, `win32.rs`, none of which contained tests); new tests were added (6 in `dwrite.rs`, 3 in `text_backend.rs`, 3 in `dwrite_com.rs`, two of which run only on Windows plus the ignored recorder).
- All suites pass, re-run in this session: Linux workspace 1215 passed / 0 failed / 4 ignored (78 suites, exit 0); Windows-host `kern-shell` lib 134 passed / 0 failed / 1 ignored. The known `kern-bench` timing flake (`cli_contract::json_combines_with_save_and_compare_baseline`) passed in both runs.
- The GDI path is unchanged: the pre-change baseline capture, the GDI-forced capture and a fresh capture I took on the Windows host are byte-identical (MD5 `2ae58c04b3a48027d7682bc134d5a992`, 900x700). The GDI drawing loop is also preserved in the diff (the composition underline just moved after the loop).
- `windows/Cargo.lock` is additive only: exactly 12 packages added, nothing removed, no existing package version changed.
- GNU-target check, host release build, clippy (`-D warnings`, host + GNU) and fmt all pass.
- Scope is clean: only OWN paths (`windows/crates/kern-shell/**`, `windows/Cargo.lock`, `.swarm/units/KU-win-041/build/**`) plus `.swarm/program.md`. `windows/.swarm/` is pre-existing untracked scratch (newest file 2026-12-12 13:46, before this unit started), not produced by this unit.
- Native Windows evidence is recorded with counts (`build/windows-test-lib.log`, 134/0/1) and reproduces.

## Findings

### F-RR-001 `KERN_TEXT_BACKEND=gdi` stops forcing GDI after a settings change

- Severity: S3
- Confidence: high
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:576` reads `TEXT_BACKEND_ENV` in `platform_metrics`, but `FallbackMetrics::with_config` (`dwrite_com.rs:548-553`) retries `DirectWriteMetrics::new(dpi, config.font_size)` unconditionally. A font-size change flows `TabbedMetrics::with_config` → `CachingMetrics<FallbackMetrics>::with_config` (`dwrite_com.rs:559-563`) → `FallbackMetrics::with_config`. No other code reads the variable except `report_backend` (`dwrite_com.rs:619`).
- Expected: the documented force ("`gdi` disables DirectWrite", "a broken driver can be escaped without a rebuild") holds for the process lifetime.
- Actual: after changing font size in settings, DirectWrite is re-created and, if it initializes, becomes the active backend again even though the user forced GDI. The escape hatch silently stops applying, and a mid-session A/B is unreliable. Not reachable at startup and not part of the capture evidence (captures are taken with no settings change), so it does not weaken the regression evidence.

### F-RR-002 The cached DirectWrite paint target is not dropped when the backend falls back

- Severity: S4
- Confidence: high
- Evidence: `windows/crates/kern-shell/src/win32.rs:95` documents the field as "recreated only on resize (or dropped when the backend falls back)", but `paint_frame` (`win32.rs:753-785`) only skips the sink when `dwrite` is `None`, and `ensure_target` (`dwrite_com.rs:643-672`) replaces the slot only on a width/height mismatch. Nothing clears `text_target` on fallback.
- Expected: the comment implies release when the backend falls back.
- Actual: the bitmap render target (a window-sized DIB, about 2.5 MB at 900x700) stays allocated until the next resize. Memory retention only; no correctness effect.

### F-RR-003 `widget_advance` has no GDI fallback while DirectWrite is active

- Severity: S4
- Confidence: high
- Evidence: `FallbackMetrics::widget_advance` (`dwrite_com.rs:495-500`) forwards to `DirectWriteMetrics::widget_advance` (`dwrite_com.rs:409-414`) whenever `dwrite` is `Some`; that computes `advance_styled('\u{FFFC}').max(advance_styled(' ') * 2.0)`, and `advance_styled` is `try_advance(...).unwrap_or(0.0)` (`dwrite_com.rs:405-407`).
- Expected: the stated fallback policy ("every TextMetrics method tries DirectWrite and falls back to GDI on failure"): GDI's `advance('\u{FFFC}').max(char_width * 2.0)`.
- Actual: a COM/shaping failure at that moment yields a zero-width widget, while the neighbouring methods fall back. Edge-only; the GDI path itself is unaffected.

### F-RR-004 The pre-change baseline capture's provenance is not recorded

- Severity: S4
- Confidence: high (that provenance is missing; the 0-px result itself is re-verified)
- Evidence: `build/ku041-gdi-baseline.png` has no accompanying log naming the exe, commit or command it was captured from; the report only asserts "pre-change GDI exe". Timestamps: baseline 01:05, report 01:38, final captures 01:40.
- Expected: the exe/commit behind the baseline recorded next to it, so the 0-px comparison cannot be circular.
- Actual: assertion only. I re-ran the capture on the Windows host from the current tree (`C:\kern-build`, whose sources are MD5-identical to the repo's `windows/` sources) with `KERN_TEXT_BACKEND=gdi`; the new capture is byte-identical to both the baseline and the stored GDI-forced capture. That independently reproduces the pixel identity for the current GDI path; only the baseline's "pre-change" origin remains unproven from artifacts.

### F-RR-005 The report's Windows build time does not match the archived log

- Severity: S4
- Confidence: high
- Evidence: `build/report.md:147` says "Finished `release` profile [optimized] target(s) in 7.92s"; `build/windows-build.log` says 5.67s. The captures and logs were regenerated after the report was written (report 01:38, PNGs/render logs 01:40, workspace test log 01:44), so some quoted numbers come from an earlier run.
- Expected: quoted evidence matches the archived logs.
- Actual: mismatch; no claim depends on it (the build itself succeeds and was re-verified).

## Comparison table

| Check | Recorded / claimed | Independently re-verified | Result |
|---|---|---|---|
| GDI capture vs pre-change baseline | 0 of 630,000 px (0.00%), 0 rows | Baseline, GDI-forced and fresh host re-run PNGs share MD5 `2ae58c04…`; 0 differing pixels | pass |
| GDI-forced vs DirectWrite capture | 82,350 of 630,000 px (13.07%), 593 rows | Recomputed from the stored PNGs: exactly 82,350 px (13.07%), 593 rows | pass |
| Capture content statistics | DWrite 380 colors, 81.0% background; GDI 361 | Exact counts: DWrite 380 / 81.0%, GDI 361 / 80.7% | pass |
| Linux workspace tests (`--no-fail-fast`) | 1215 passed, 0 failed | Re-run: 1215 passed, 0 failed, 4 ignored, 78 suites, exit 0 | pass |
| Windows native tests (`-p kern-shell --lib --release`) | 134 passed, 0 failed, 1 ignored | Re-run on the Windows host: 134 passed, 0 failed, 1 ignored | pass |
| GNU-target check | exit 0 (windres warning) | Re-run: exit 0, same documented warning | pass |
| Host release build | exit 0 | Re-run: exit 0 | pass |
| Clippy `-D warnings` host + GNU | exit 0 | Re-run: exit 0 (GNU with the same warning) | pass |
| `cargo fmt --check` | exit 0 | Re-run: clean | pass |
| `windows/Cargo.lock` | 12 windows-family packages added | Set diff vs HEAD: 12 added, 0 removed, no version change; only `syn`/`windows-link` dependency lines disambiguated | pass |
| Test removal / weakening | none | No test or assertion removed in the tracked diff; new tests added | pass |
| Scope | OWN + orchestrator `program.md` | `git status`: only those; `windows/.swarm/` is older pre-existing scratch | pass |
| Known flake | `kern-bench` `json_combines…` timing flake | Passed in the stored run and in my re-run | note |

## Method

Everything above was run in this checkout; no repo file was modified. The Windows-host checks used the interop toolchain against `C:\kern-build` (same sources as this tree, no sync needed, nothing deleted). Scratch logs and the re-run capture are under `.swarm/scratch/KU-win-041/` (gitignored).
