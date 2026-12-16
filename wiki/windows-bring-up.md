---
type: evidence
title: Windows Bring-Up Evidence
description: First real Windows run of Kern on 2026-12-12 - MSVC build, launched window, verified typing and backspace by pixels and title, clean exit, native shell test suite.
tags: [windows, bring-up, validation, evidence]
timestamp: 2026-12-12
status: verified
---
# Windows Bring-Up Evidence

The interactive host had only ever been type-checked. On 2026-12-12 it was built and run on real Windows through WSL interop. [S1]

## Environment
- Windows-side Rust: stable 1.96.0, `x86_64-pc-windows-msvc`, Visual Studio 2022 Community (linker + `rc.exe`).
- Workspace copied to `C:\kern-build` (source from this repo); WSL interop and WSLg present.
- Linux-side gates remain the primary suite: 1,191+ tests, clippy and fmt clean on host and `x86_64-pc-windows-gnu`.

## What was done
1. `cargo build --release -p kern-shell` on Windows: succeeded in 15.48 s.
2. Launched `kern-shell.exe C:\kern-build\fixture.md`: a 900x700 window titled `fixture.md - Kern`, responding, ~12.8 MB working set.
3. Captured the window with `PrintWindow` and decoded the PNG: 390 colors, real text pixels.
4. Posted `WM_CHAR` for `hello`: title became `*fixture.md - Kern` (dirty) and 3,238 pixels changed (0.51%).
5. Posted five `VK_BACK`: title returned to `fixture.md - Kern` and the frame was pixel-identical to before (0 differing pixels).
6. Closed via `WM_CLOSE`: exit code 0, no panic log written.
7. Ran the `kern-shell` test suites natively on Windows: all pass (the encoding suite needed the repo fixture copied into the Windows tree; it then passed 30/30).

## End-to-end GUI matrix (second pass)
Automated on Windows with `PrintWindow` captures and real input (PostMessage text/mouse, `keybd_event` Ctrl chords after foreground unlock):

| Stage | Evidence |
|---|---|
| Ctrl+F find strip | 23,836 px changed |
| Query `the` | 473 px |
| Enter (next match) | 43,724 px |
| Escape (close) | 66,680 px; vs baseline only 420 px (0.07%) remain |
| Ctrl+P quick open | 45,360 px |
| Ctrl+Shift+O outline | 121,544 px |
| Ctrl+Shift+P palette | 11,241 px |
| Ctrl+, settings sheet | 151,156 px |
| Mouse click | 3,290 px (caret moved) |
| Wheel scroll | 42,153 px |
| Type `hello` | 2,916 px |
| Ctrl+S save | 1,722 px (dirty marker cleared) and `hello` is present in the saved file |

The app exited 0 afterwards.

### Extended matrix (third pass): replace, outline jump, palette, settings, theme, New, dialogs
| Flow | Evidence |
|---|---|
| Ctrl+H + query + Tab + replacement + Alt+A (replace all) | frame changed 7.18%, title became dirty |
| Ctrl+Z while the find strip is focused | 0 px - undo is swallowed by design while the strip owns the keyboard (documented) |
| Ctrl+Shift+O, Down x2, Enter (outline jump) | 6.82% changed |
| Ctrl+Shift+P, "settings", Enter | settings sheet opened (12%) |
| Right (cycle theme), Escape | theme changed (90.97% of the frame), sheet closed, theme persisted |
| Ctrl+N on a dirty document | modal "Kern" dialog; Cancel kept the document; discard closed cleanly (exit 0) |

Config after the session (`%APPDATA%\Kern\config.json`): `"theme": "dark"` (the sheet change persisted) and six deduped `recent_files` entries. This is runtime proof of settings persistence and recents, not just headless tests.

### Native file dialogs
- **Open dialog: driven end-to-end.** Ctrl+O raised the Windows "Open" dialog (owned by the app), the filename field (control id 1148) was set to `C:\kern-build\stress-1x.md`, OK was sent, and the window title changed to `stress-1x.md - Kern`.
- **Save As dialog: driven end-to-end.** Ctrl+Shift+S raised the "Save As" dialog; the target path was typed into its focused filename field with real key events and confirmed with Enter. The window title changed to `saved-as.md - Kern` and `C:\kern-build\saved-as.md` exists (8,724 bytes). Clean exit 0.
- **IME: attempted twice, not exercised.** A Korean IME is installed and the Korean layout is the system default, but the app receives Latin text (`dkssud` saved as ASCII, not Hangul) even after a per-window `WM_INPUTLANGCHANGEREQUEST` and a synthetic Right-Alt Hangul/English toggle. The IME host arms stay type-checked and the composition policy is covered headlessly; a real session needs interactive IME mode handling that synthetic input does not reach.
- **DPI change: not driven on the host.** It requires a display-settings change; the metrics seam is covered headlessly.

## Cross-editor open benchmark (real Windows, 3.8 MB fixture, warm, p50 of 5)
Metric: process start -> main window visible. Zed and Sublime are not installed on this machine, so they are not claimed.

| Editor | p50 open | Memory |
|---|---:|---:|
| Kern | 37 ms | 181 MB |
| Notepad++ | 337 ms | 404 MB |
| VS Code | 315 ms | 286 MB |

This is the open-ready window metric, not full-fidelity completion.

## Stress test (real Windows, fixture multiplied)
Before the KU-win-039 optimization:

| Size | Open-to-window | RSS | Steady edit latency |
|---|---:|---:|---:|
| 3.8 MB | 75 ms | 180 MB | ~15 ms |
| 19 MB | 49 ms | 654 MB | ~32 ms |
| 38 MB | 54 ms | 575 MB | ~50-64 ms |

After the final (conservative) KU-win-039 code, re-measured on an idle machine:

| Size | Open-to-window | RSS | Steady edit latency |
|---|---:|---:|---:|
| 3.8 MB | 141 ms | 142 MB | ~15 ms |
| 19 MB | 52 ms | 573 MB | ~47 ms |
| 38 MB | 43 ms | 642 MB | ~94 ms |

Staged open keeps open-to-window flat, and memory improved at 1x/5x. Edit latency at 19/38 MB regressed (the per-slot audit is O(n) per sync), which is an open item for the next optimization round; the 3.8 MB case is unchanged. The first edit after open can take seconds while staged promotion completes.

Engine-sync profile (2026-12-17, Linux release build, `MockMetrics::monospace`, probe `.swarm/scratch/KU-win-047/probe`, uncommitted): a document of headings, paragraphs, lists, fences and tables, median of 20 iterations after warm-up.

| Document | Blocks | Caret move (reveal change) | One-char edit + sync |
|---|---:|---:|---:|
| 46.6 KB | 1,400 | 0.015 ms | 0.075 ms |
| 466 KB | 14,000 | 0.131 ms | 0.194 ms |
| 2.33 MB | 70,000 | 0.857 ms | 0.943 ms |

Both paths scale linearly (~12 ns per block) - the O(n) audits are cheap per block, so the engine's share of a 38 MB keystroke extrapolates to ~15 ms, not 94 ms. The rest of the app-level figure is not attributed yet; profile the view/paint path before optimizing further. A caret move could be made O(window) by trusting the lineage contract (revision unchanged means no block restructured), but the full-slot audit is a deliberate correctness guard for real edits and should stay there.

## Windows benchmark packet (50 runs, 500 ms batch budget)
First packet: `windows/benchmarks/runs/2026-12-13-windows-msvc-50runs/` - diagnostic (one metric, `edit_rope_ms`, failed at CV 16.5%).

Claim-safe packet (strict policy): `windows/benchmarks/runs/2026-12-13-windows-msvc-50runs-policies/strict-report.json` - **variance gate PASS**, all CV <= 10% (max 5.76%), every median CI <= 0.97%. Windows p50s: parse 19.97 ms; incremental reparse 0.164 ms; display map 1.84 ms; decoration cached 1.38 / uncached 2.40 ms; inline parse 0.411 ms; inline tree 0.581 ms; inline cache hit 0.0268 ms; rope build 0.955 ms; rope 2000 edits 0.634 ms; flat `Vec<char>` 591.2 ms; flat `String` 2083.7 ms.

The same unit also re-ran the packet under the opt-in median-precision policy (`--gate-policy median`): that run failed on `edit_rope_ms` (median CI +/-19.7%) because the machine got noisier between the sequential runs; both policies agree within each run. Caveat: the Windows snapshot was a working tree with no commit id (`git_commit: null`), so provenance should be re-pinned before publishing a number. Per the claims template a `kern-bench` run is not a host run, so no timing claim is marked verified.

## Windows-native benchmark (kern-bench, 3.8 MB fixture, 3 runs)
`parse_ms` 22.46 · `incremental_reparse_ms` 0.055 · `edit_rope_ms` 0.98 · `inline_parse_ms` 0.416 · `display_map_ms` 1.87 · `decoration_cache_hit_ms` 1.37 · `decoration_uncached_ms` 2.44. The variance gate failed only on `rope_build_ms` (CV 22.3%), so the packet is diagnostic, not claim-safe yet.

## Final figures (2026-12-13, after KU-win-041)

| Measure | Windows (MSVC) | Linux host |
|---|---|---|
| Full Markdown parse (3.8 MB) | 20.4 ms p50 | ~28 ms |
| Incremental block reparse | 0.168 ms p50 | ~0.05-0.17 ms |
| Display map | 1.85 ms p50 | ~1.6-1.9 ms |
| Inline parse (stratified sample) | 0.43 ms p50 | ~0.4 ms |
| Decoration cached / uncached | 1.37 / 2.47 ms | ~1.1 / 2.3 ms |
| Rope 2000 random edits | 0.85 ms p50 (CV 16.5%) | ~0.6 ms |
| Flat buffer, same edits | 601 ms (`Vec<char>`) / 2243 ms (String) | 262 / 2312 ms |
| One-block layout sync | 3.4 ms at 37.9 MB | 0.09-0.26 ms at 3.8 MB |
| Command mix | - | 2,670-2,886 cmd/s |
| Engine / EditorState / RSS memory | - | 89.7 / 107.6 / ~113 MB |

Open and stress (Windows, this machine):

| Size | Open-to-window | RSS | Steady edit |
|---|---:|---:|---:|
| 3.8 MB | 141 ms | 142 MB | ~15 ms |
| 19 MB | 52 ms | 573 MB | ~47 ms |
| 38 MB | 43 ms | 642 MB | ~94 ms |

Cross-editor open-to-window on the same 3.8 MB fixture (p50 of 5): **Kern 37 ms**, VS Code 315 ms, Notepad++ 337 ms. Zed and Sublime are not installed, so no claim is made against them.

Test totals: **1,218 Linux tests**, **136 native Windows `kern-shell` tests**, all passing; clippy `-D warnings` and fmt clean on both targets.

## What this proves
- The MSVC build, Win32 window creation, message loop, GDI painting, keyboard text input, backspace, dirty-title updates, and clean shutdown work on real Windows.
- Find, quick open, outline, command palette, settings sheet, mouse click, wheel scroll, typing and saving all function end-to-end on real Windows.
- The `kern-shell` test suite (including the encoding/UTF-16/CRLF fixture round trip) passes natively on Windows.
- The claim-safe harness runs natively on Windows with real timings.

## What it does not prove
- IME, DPI changes, and the native file dialogs were not driven on Windows.
- No visual judgment of the rendering (only pixel-change and pixel-restore measurements); the input was synthetic (posted messages and `keybd_event`), not a human.
- No cross-editor benchmark was run on Windows, and the variance gate was not clean.

## Cleanup
The Windows build tree `C:\kern-build` and its captures remain for later cleanup; nothing in the repo was deleted.

## Sources
[S1] Local: windows/ subagent bring-up session output; `C:\kern-build` artifacts (qa2-before.png, qa2-typed.png, qa2-backspaced.png).
