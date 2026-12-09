# KU-win-019 brief

## Objective
Make the Windows shell a real text editor: selection painting, mouse selection (click, drag, shift-click, double-click word, triple-click line), clipboard copy/cut/paste (plain text), focus/caret state, and a native vertical scrollbar.

## Why
KU-win-018 made the shell able to open, edit by keyboard, save, and close. It cannot yet select with the mouse, copy/paste, or scroll with a scrollbar - table stakes for a usable editor.

## Non-goals
- No find bar, IME, DPI, rich clipboard, or DirectWrite yet.
- No multi-cursor.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/crates/kern-view/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-019/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - selection model: set_selection(anchor, head), normalized range, collapse, select-word and select-line ranges exposed from kern-view;
  - `Command::DeleteSelection` (or equivalent) replaces the selection in one undoable edit;
  - mouse policy in `App`: click positions the caret, drag extends, shift-click extends from the anchor, double-click selects a word, triple-click selects a line, click below the last line clamps;
  - clipboard effects: copy emits the selected text, cut emits + deletes, paste inserts the provided text, empty selection no-ops, multi-line and unicode text;
  - paint plan: selection spans per visible line match the layout (start/end partial lines, full middle lines, soft-wrap boundaries), caret present, no selection when collapsed;
  - focus: caret painted only when focused; focus loss/gain events;
  - scrollbar: scroll range/position effects follow document height and viewport, WM_VSCROLL-equivalent events scroll and clamp;
  - a seeded randomized event sequence with a reference model (text + selection) compared after every event.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-019/build/report.md` with the API, mouse/clipboard/scroll semantics, headless-vs-Windows-only validation split, and limitations.
