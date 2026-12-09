# KU-win-017 brief

## Objective
Create `kern-shell`, the Windows application layer: a platform-neutral app state machine with a painter abstraction, a pure keymap from input events to `kern-view` commands, and a thin `cfg(windows)` Win32 host (window, message loop, GDI double-buffered painting, keyboard, scroll, resize, file open/save). It must `cargo check` for `x86_64-pc-windows-gnu`.

## Why
Everything below the OS is now fast enough (124 commands/s). The port needs a runnable Windows app. Because this host is Linux, the honest gate is a Windows-target type check plus exhaustive headless tests of the app state machine, keymap and paint plan; the actual window can only be validated on Windows.

## Non-goals
- No DirectWrite/Direct2D yet (GDI monospace is M0), no IME/TSF, no clipboard, no settings UI, no packaging.
- No mouse selection (wheel scroll only).

## Repo state
- `windows/crates/kern-view`: EditorState, Command, LayoutView.
- `windows/crates/kern-layout`: LayoutEngine, MockMetrics.
- `windows/crates/kern-core`: BlockIndex.
- Toolchain: Rust 1.94; `x86_64-pc-windows-gnu` target installed; no linker or Wine (check-only).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/crates/kern-view/src/input.rs`, `windows/crates/kern-view/src/lib.rs`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-017/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds on Linux (shell compiles with `cfg(windows)` host modules excluded and a headless fallback).
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds (the Win32/GDI host type-checks).
- AC-3: `cargo test` passes, including:
  - the keymap: a table of key events -> expected `Command` (arrows, Home/End, PageUp/Down, Ctrl+Z/Y/S, Backspace/Delete/Enter, printable chars via WM_CHAR path), with unknown keys ignored;
  - the app state machine: open a document, type, move, undo, save request, resize, scroll - driven by a scripted event list and asserted through the paint plan and document text;
  - the paint plan: visible viewport only, correct line positions from layout, correct text runs for the first/middle/last visible line, caret rectangle present, no out-of-viewport painting;
  - a seeded randomized event sequence with invariants (document equals a reference model, no panic, paint plan covers the viewport).
- AC-4: clippy `-D warnings` and fmt clean (for both the host and the GNU target check).
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-017/build/report.md` with the crate layout, message map, keymap table, what was validated headlessly vs only type-checked, and exact run instructions for a Windows machine.
