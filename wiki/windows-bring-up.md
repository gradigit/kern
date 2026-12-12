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

## What this proves
- The MSVC build, Win32 window creation, message loop, GDI painting, keyboard text input, backspace, dirty-title updates, and clean shutdown work on real Windows.
- The `kern-shell` test suite (including the encoding/UTF-16/CRLF fixture round trip) passes natively on Windows.

## What it does not prove
- No mouse, find, outline, quick open, palette, settings, IME, DPI, or file-dialog interaction was driven on Windows in this session.
- No visual judgment of the rendering (only pixel-change and pixel-restore measurements).
- No cross-editor benchmark was run on Windows.

## Cleanup
The Windows build tree `C:\kern-build` and its captures remain for later cleanup; nothing in the repo was deleted.

## Sources
[S1] Local: windows/ subagent bring-up session output; `C:\kern-build` artifacts (qa2-before.png, qa2-typed.png, qa2-backspaced.png).
