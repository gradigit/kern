# KU-win-033 brief

## Objective
Add a command palette: a pure command registry (id, label, detail, availability predicate), a third picker page on Ctrl+Shift+P, filtering over labels/details, and exhaustive dispatch of every command to its action.

## Why
Many features exist but are only reachable by hidden shortcuts (clear recents, settings, find, outline, save as...). A palette is the discoverable surface and a reusable registry for menus later.

## Non-goals
- No keybinding editor.
- No menu bar (palette only).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-033/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - registry: unique ids, non-empty labels, every `Action` has exactly one command (exhaustive match), `when` predicates filter by context (no document, clean vs dirty, picker open);
  - palette: Ctrl+Shift+P opens, filters over label and detail (case-insensitive), selection clamps, Enter dispatches, Escape closes;
  - dispatch: every action produces its expected effect/event (open, save, save as, find, replace, settings, quick open, outline, clear recents, quit...), and the reverse table (action -> command label) is complete;
  - modal stacking with quick open, outline, find strip, and settings sheet;
  - a seeded randomized test of palette events.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-033/build/report.md` with the command table, dispatch model, headless-vs-Windows-only split, and limitations.
