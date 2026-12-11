# KU-win-031 brief

## Objective
Add a generic list overlay and quick open: Ctrl+P opens a filterable list of recent files, typing filters, Up/Down moves, Enter opens the selected path, Escape closes. Recent files are tracked in config (deduped, capped, persisted).

## Why
Quick open is the standard navigation primitive for an editor and the overlay is reusable for later pickers (headings, commands). It is fully headless-testable.

## Non-goals
- No command palette actions (file list only).
- No fuzzy-ranking tuning beyond a documented, tested policy.
- No file-system scanning of the project directory (recents only).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-031/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `ListOverlay` behavior: filter (case-insensitive subsequence with a documented score/order), empty query shows all, no matches, selection clamped after filtering, wrap or clamp policy, page movement, accept/cancel;
  - quick-open filtering over a recent list with paths of mixed case/separators, duplicate basenames, and unicode;
  - recents: add on open/save, dedupe by canonical path, most-recent-first, cap (e.g. 20), persisted in Config and round-tripped, missing files still listed (or filtered - define);
  - accept emits `Effect::OpenPath`; cancel emits nothing; opening clears the overlay;
  - paint plan: overlay rows with label + selected row, filtered count, no matches message, geometry within the client;
  - a seeded randomized test of overlay events with invariants.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-031/build/report.md` with the filter policy, overlay API, recents policy, headless-vs-Windows-only split, and limitations.
