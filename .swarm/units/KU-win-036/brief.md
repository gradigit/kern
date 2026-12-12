# KU-win-036 brief

## Objective
Make every list overlay mouse-interactive: a shared row hit test derived from the paint geometry, click-to-select, double-click/Up-on-selected to accept, click-away to cancel, and wheel scrolling with clamping - for quick open, outline, and command palette - and route mouse events from the Win32 host while an overlay is open.

## Why
The overlay paint plan already carries row geometry, and the host already sends mouse events, but `app.rs` drops them while a picker is open. Mouse interaction is the main remaining usability gap in the overlays.

## Non-goals
- No mouse editing of the find strip or settings sheet (separate units).
- No drag selection in overlays.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-036/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `OverlayPaint` exposes row rects (or a `row_at(point)` helper) consistent with the drawn geometry and the scroll offset;
  - click selects the row under the cursor; click on the already-selected row accepts (or a documented double-click policy); click outside the panel cancels; click on the footer/query area does nothing harmful;
  - wheel scrolls the row window and clamps at both ends, keeping the selection visible;
  - the same behavior for all three pages (files, outline, commands) and with a filtered list;
  - no overlay -> clicks go to the editor as before;
  - a seeded randomized test of mouse events over the overlay.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-036/build/report.md` with the hit-test API, mouse policy, headless-vs-Windows-only split, and limitations.
