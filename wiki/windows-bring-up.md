---
type: evidence
title: Windows Bring-Up Evidence
description: Native Windows observations, repeatable editor and packaging checks, and the limits of historical benchmark runs.
tags: [windows, bring-up, validation, evidence]
timestamp: 2026-12-30
status: stable
---
# Windows Bring-Up Evidence

## 2026-12-30 asynchronous file and image checks

The [clipboard build](raw/windows-2026-12-30-clipboard-private.txt) later took 11,642 ms to complete one Commands and Headings client. The [probe](../windows/crates/kern-shell/examples/uia_probe.rs) now flushes cumulative phase times. After 65 successful pairs, another [100 pairs](raw/windows-2026-12-30-uia-picker-phases.csv) with `-CheckGeometry -CheckProduct` reached at most 195 ms including process startup. In the CSV, Ready, Started and Finished are measured by PowerShell. Client through Uninitialized are relative to the probe entering main. Other is Finished less Started and Uninitialized. The outlier preceded this instrumentation and its cause remains unverified. The release app SHA-256 was EB2760CDCE2BDFC9FFC7DAEAC65DE4D1697011CF7E6C6F432883AB02B14546CA and the instrumented client SHA-256 was 2A8DDD167D936062FB88B4F5C82D483284D393BDAF7BA587BE27D32C2615F542.

The [picker test](../windows/scripts/test-ui-windows.ps1) can repeat the two external clients with `-CheckPickers -PickerRounds 100` and records partial client output on a timeout. After the [single Recent Files timeout](raw/windows-2026-12-30-selection.txt), the same DirectWrite release ran [20 and 100 consecutive pairs](raw/windows-2026-12-30-picker-rounds.csv) with `-CheckGeometry -CheckProduct`. No repetition hit the 15-second deadline. Maximum elapsed times for the 100 pairs were 157 ms for Commands and Headings and 125 ms for Recent Files. Each interval includes client startup and document verification. The initial cause remains unverified.

The [Attachments settings capture](raw/windows-2026-12-30-preview-settings.png) shows the HTTPS switch off and explains the local folder boundary. [Preview verification](raw/windows-2026-12-30-preview-paths.txt) separates the desktop loopback handshake, response parsing, cache invalidation and junction checks.

The [desktop test](../windows/scripts/test-ui-windows.ps1) now checks the five visible rasters and the rotated JPEG's dimensions until they pass or the deadline expires. The earlier 180 ms capture could still show placeholders. The export test reads a complete nonempty snapshot through one handle and compares its contents exactly. A successful existence check was insufficient. Windows [Save dialogs](https://learn.microsoft.com/en-us/windows/win32/api/commdlg/ns-commdlg-openfilenamew) can create a temporary test file and [Kern writes the copy asynchronously](../windows/crates/kern-shell/src/win32/export.rs). The exact cause of the prior transient missing file is unconfirmed. See the [native checks and negative controls](raw/windows-2026-12-30-async-checks.txt).

## 2026-12-27 release build

The [validation recipe](../windows/BRING-UP.md) supersedes the initial bring-up checklist. This run used Windows 11 x64 build 22631, Rust 1.96 MSVC, the checked-out `windows` workspace through WSL and a separate Cargo target directory. Disable incremental compilation for MSVC builds on the WSL share. The [scope](v1-scope.md) distinguishes native observations from headless coverage.

- The [portable ZIP](../windows/scripts/package-windows.ps1) was extracted, compared with the executable and tracked documents, and run with both DirectWrite and forced GDI. [Rendered view](raw/windows-2026-12-27-document.png), [Markdown source](raw/windows-2026-12-27-source.png) and [Find and Replace](raw/windows-2026-12-27-find.png) are unedited captures of the portable DirectWrite build on the synthetic sample. The installed and extracted applications had identical SHA-256 hashes.
- The [accessibility probe](../windows/crates/kern-shell/examples/uia_probe.rs) returned the [exact selected text and offsets](raw/windows-2026-12-27-uia.txt) for `한글🙂` inside bold markers. [Read redirected stdout explicitly as UTF-8](../windows/scripts/test-ui-windows.ps1) on Windows PowerShell 5.1. A length-only check missed the original console code page conversion.
- [Window test](../windows/scripts/test-ui-windows.ps1) — the native menus, rendered task click, save and undo, ordered actions on a Unicode sample, overwrite refusal, UIA client probe and exit succeeded. The script isolates APPDATA, captures its own window and writes the sample and probe output under Cargo's ignored target tree.
- [Private editor tests](../windows/crates/kern-shell/src/win32/tests.rs) — the Korean IME accepted `한글` via `ImmSetCompositionStringW`, displayed that preedit in editor state and committed it once after `ImmNotifyIME`. Synchronous `WM_DPICHANGED` at 96, 144, 192 and 96 DPI recreated the font while preserving text and selection. The two real displays both reported 96 DPI. A physical keyboard session and mixed-scale monitor transition remain unverified.
- [Packaging](../windows/packaging/README.md) — the x64 ZIP and unsigned Inno Setup 7.1.1 installer compiled. The [Setup test](../windows/scripts/test-installer-windows.ps1) installed twice, checked all payload hashes and removed the payload while retaining a personal note. It disabled registration, shortcuts and automatic launch. It also confirmed that Setup and the development install script refused to take over each other's folders. The [script test](../windows/scripts/test-install-windows.ps1) checked modified files and a pre-receipt upgrade.

The installed 0.1.0 app and the executable from the [ZIP](../windows/scripts/package-windows.ps1) matched SHA-256 `9dfe0344a7080df89d78c23a652d68ce53d4145b911fe7ae94d4c56af45326ca`. Both packages passed their checksum checks. Each package has its own checksum because build timestamps can change on repackaging.

The [window test](../windows/scripts/test-ui-windows.ps1) ran with `-IncludeFixtures` against both the installed app and the extracted ZIP. It scrolled copies of eight documents, including [the stress document](../test-fixtures/stress-test.md) and [the 3.8 MB benchmark](../test-fixtures/native-editor-benchmark.md), to the end and back. It edited, undid and saved. It also saved an insertion at the start of the source and undid it in rendered view. The final files matched the input bytes.

The [wide chart capture](raw/windows-2026-12-27-flowchart.png) shows the Windows editor rendering the [macOS showcase fixture](../test-fixtures/readme-showcase.md). The text in the boxes comes from that fixture. Two-point connectors lost their arrowheads because the [GDI drawing code](../windows/crates/kern-shell/src/gdi.rs) discarded the first point before finding the final segment. An offscreen bitmap regression compares directed and undirected strokes. The [layout tests](../windows/crates/kern-layout/src/mermaid.rs) check branch labels in all four directions and word wrapping in wide columns. The [paint tests](../windows/crates/kern-shell/tests/paint_plan.rs) cover shortening a long label.

The [GDI capture](raw/windows-2026-12-27-gdi.png) shows the same formula with the corrected subscript letters. On this Windows installation, Consolas lacked ₕ, ₖ, ₗ, ₘ, ₙ, ₚ, ₛ and ₜ. The [native glyph test](../windows/crates/kern-shell/src/gdi.rs) reproduced the missing characters with `GetGlyphIndicesW` and checked the advance in an independent device context. The GDI backend now uses Times New Roman for normalized formulas at the requested size and weight. [Shape cache keys](../windows/crates/kern-layout/src/metrics.rs) distinguish formulas from ordinary italics. The [source view](../windows/crates/kern-shell/tests/paint_plan.rs) keeps the original markup editable. See [display limits](../windows/LIMITATIONS.md).

The first MSVC build imported `VCRUNTIME140.dll`. The [x64 Cargo configuration](../windows/.cargo/config.toml) now links the C runtime statically. The [final executable's import list](raw/windows-2026-12-27-imports.txt) came from `objdump -p kern-shell.exe` filtered to the DLL names, with its type and SHA-256 recorded alongside. The [packager](../windows/scripts/package-windows.ps1) refused the previous dynamic binary and an x64 executable offered as x86 before changing the ZIP. Start Cargo inside `windows/` for configuration discovery.

### Automated checks on this build

The [workspace checks](../windows/BRING-UP.md) ran 84 suites per configuration. The Windows commands used MSVC. Debug runs kept assertions enabled and set `CARGO_PROFILE_TEST_DEBUG=0` to reduce the size of temporary artifacts.

| Configuration | Passed | Failed | Ignored |
|---|---:|---:|---:|
| Windows x64 release | 1,487 | 0 | 6 |
| Windows x64 debug | 1,487 | 0 | 6 |
| Linux debug, one test thread | 1,469 | 0 | 4 |

The [Korean IMM test](../windows/crates/kern-shell/src/win32/tests.rs) is one of the six ignored on Windows. It passed in a separate run with the other eight native window tests. The opt-in [DirectWrite probe](../windows/crates/kern-shell/src/dwrite_com.rs) also passed. Its [cluster lengths and advances](raw/windows-2026-12-27-directwrite.txt) exactly matched all four [replay examples](../windows/crates/kern-shell/src/dwrite.rs), including the combining accent and astral emoji.

The remaining four ignored tests regenerate fixtures. Regenerating the [two paint fixtures](../windows/crates/kern-shell/tests/paint_plan_golden.rs) left both files unchanged. The [core corpus](../windows/crates/kern-core/tests/spec_conformance.rs) covers source, decoration and display mapping for 1,322 CommonMark and GFM examples. It does not compare rendered HTML.

The [line query budget](../windows/crates/kern-core/tests/fixture_line_perf.rs) and [reference scaling check](../windows/crates/kern-core/tests/reference_links.rs) failed on earlier Linux runs under concurrent load. Both passed in the full run with `-- --test-threads=1` and unchanged thresholds. Formatting, Clippy on Linux and both Windows targets, the GNU cross-check, the shell build check without UI Automation and the [icon comparison](../windows/scripts/gen-icon.py) passed.

The macOS [typing](../scripts/run-typing-behavior-gate.sh), [strict spec](../scripts/test-markdown-spec-conformance.sh) and [snapshot](../scripts/test-native-editor.sh) scripts could not run their tests on WSL. The first two require XcodeGen and the last requires `/usr/bin/defaults`.

## Historical record from 2026-12-12 onward

The following measurements and paths describe earlier checkouts. They do not establish current performance. The interactive host had only ever been type-checked. On 2026-12-12 it was built and run on real Windows through WSL interop. [S1]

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

## Interpreting earlier results

Treat the startup comparisons above as exploratory observations. They have fewer than 50 measured runs. The strict-policy packet lacks a commit ID and is a library measurement. For public numbers, use a pinned checkout and follow the [Windows claims policy](../windows/benchmarks/CLAIMS-TEMPLATE.md).

## Sources
[S1] Local: windows/ subagent bring-up session output; `C:\kern-build` artifacts (qa2-before.png, qa2-typed.png, qa2-backspaced.png).
