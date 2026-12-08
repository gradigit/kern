# KU-win-015 brief

## Objective
Add incremental layout to `kern-layout`: a `LayoutEngine` that keeps a `Layout` in sync with a `BlockIndex` after edits, reusing unchanged blocks by `(block id, content_hash, reveal key, definitions stamp)` and updating the height summary exactly. Target: a one-block edit costs ~1-3 ms instead of a full ~230 ms rebuild.

## Why
Every command in `kern-view` currently rebuilds the whole document layout (290-330 ms; ~3.9 commands/s on the 3.8 MB fixture). That is unusable for real typing. Block reuse is the fix with the least API churn.

## Non-goals
- No view integration this unit (the engine API only).
- No viewport-limited lazy layout yet (a follow-up).
- No DirectWrite.

## Repo state
- `windows/crates/kern-layout`: Layout, LineBox, height summary, Viewport, hit testing, mock metrics, `build_with_reveal`.
- `windows/crates/kern-core`: BlockIndex with `Block { id, content_hash, range }`, cached definitions.

## File scope
- OWN: `windows/crates/kern-layout/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-015/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - differential: after every edit in a seeded randomized sequence, `engine.layout()` equals a fresh `Layout::build` (all line boxes, ranges, widths, y positions, total height);
  - reuse: editing one block leaves other blocks' line boxes byte-identical (Arc or equality) and the work counter shows only the edited block was re-measured;
  - height summary: scroll mapping stays exact after insertions/removals of lines and blocks, including zero-height and fractional heights;
  - reveal changes: only blocks whose reveal state changes are re-laid out;
  - definition changes: re-layout follows the definitions stamp;
  - viewport anchoring: a requested anchor line/offset stays stable across a sync that changes content above it.
- AC-3: bench compares full build vs sync after a one-block edit and after a multi-block edit; sync must be at least 20x cheaper for the one-block case. Record p50 over >= 3 runs.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-015/build/report.md` with the API, reuse contract, differential evidence, timings, and limitations.
