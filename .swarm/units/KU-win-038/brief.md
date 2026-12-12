# KU-win-038 brief

## Objective
Add a New document action: Ctrl+N, a command-palette row, and a dirty-document prompt (save / discard / cancel) that resets the editor to an empty untitled document with cleared undo history and caret at the start.

## Why
The app can open, edit and save but cannot start a fresh document without restarting. It is the last cheap lifecycle feature and is fully headless-testable.

## Non-goals
- No tabs or multiple documents (a product decision).
- No template or "new from selection".

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-038/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - New from a clean document resets text to empty, path to `None`, title `Untitled - Kern`, caret 0, selection collapsed, undo history empty, scroll 0;
  - New from a dirty document emits a confirmation effect and does nothing until answered: Save -> saves then resets; Discard -> resets without saving; Cancel -> keeps the document, path, text, caret and history intact;
  - save failure during the prompt keeps the document and shows the error (no silent reset);
  - the palette row and Ctrl+N both dispatch the same action, and the row's availability predicate is sensible;
  - recents are unchanged by New;
  - a seeded randomized test interleaving edits, saves and New prompt choices asserting the document equals a reference model.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-038/build/report.md` with the prompt state machine, reset semantics, headless-vs-Windows-only split, and limitations.
