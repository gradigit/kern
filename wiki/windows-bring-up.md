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

## Windows-native benchmark (kern-bench, 3.8 MB fixture, 3 runs)
`parse_ms` 22.46 · `incremental_reparse_ms` 0.055 · `edit_rope_ms` 0.98 · `inline_parse_ms` 0.416 · `display_map_ms` 1.87 · `decoration_cache_hit_ms` 1.37 · `decoration_uncached_ms` 2.44. The variance gate failed only on `rope_build_ms` (CV 22.3%), so the packet is diagnostic, not claim-safe yet.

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
