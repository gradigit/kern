# KU-win-023 brief

## Objective
Add IME composition support and a DPI metrics seam: composition text/underline while composing, a composition-aware `EditOutcome` (repaint flag), commit/cancel semantics, and a `set_metrics` path so a DPI change re-lays out with new metrics.

## Why
Real Windows users type with IMEs (CJK, dead keys) and run at non-100% DPI. The app currently has no composition state and a fixed monospace metric at startup; both are correctness/usability gaps.

## Non-goals
- No full TSF; IMM32-style composition events modeled in the headless App.
- No DirectWrite shaping (metrics stay mock/GDI).
- No multi-monitor DPI nuances beyond re-layout + caret clamp.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-023/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - composition: set/update/commit/cancel; composition text is painted with an underline style piece and is NOT part of the document until commit; commit inserts once and clears; cancel removes it; composition over a selection replaces the selection on commit;
  - `EditOutcome` reports composition changes so the host repaints;
  - DPI: `set_metrics` on the view/layout engine rebuilds line boxes with the new line height/advances, preserves the caret's source offset and clamps it into the new document geometry, and updates the viewport/scroll; a `WM_DPICHANGED` arm in the host uses it;
  - a seeded randomized test mixing composition, edits, reveal and DPI changes, asserting the document equals a reference model and no panics.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-023/build/report.md` with the composition API, DPI seam, headless-vs-Windows-only validation split, and limitations.
