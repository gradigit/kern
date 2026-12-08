# KU-win-014 brief

## Objective
Create the `kern-view` crate: a headless editor view model on top of `kern-core` and `kern-layout` - editor state (document, layout, caret with affinity, selection, scroll/viewport), motion commands, basic editing commands with undo/redo, and reveal-aware layout (markers shown on the caret's line).

## Why
This is the behavior layer the Windows shell will drive. Keeping it headless means the entire editing semantics (motions, selection, edits, undo, reveal) can be tested on Linux with deterministic event traces before any Win32 code exists.

## Non-goals
- No Win32, no rendering, no IME, no clipboard yet (policy hooks only).
- No multi-cursor, no syntax-aware selection beyond what exists.

## Repo state
- `windows/crates/kern-core`: BlockIndex, DisplayMap, decoration, inline, definitions, cache.
- `windows/crates/kern-layout`: Layout, LineBox, height summary, Viewport, hit testing, mock TextMetrics.
- Workspace at `windows/Cargo.toml`.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/crates/kern-layout/src/layout.rs` (only if a reveal-aware build entry point is needed), `windows/crates/kern-layout/src/lib.rs` (exports), `.swarm/units/KU-win-014/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - caret/selection model: anchor + head, normalized range, affinity at soft-wrap and hidden-marker boundaries;
  - motions: left/right (grapheme and hidden-marker atomicity), up/down by visual line (column preserving where possible), word left/right, line start/end (soft vs hard), document start/end, page up/down using the layout viewport; a motion matrix test over generated documents;
  - edits: insert text, backspace/delete, split block (Enter), merge block (join); each applies through `BlockIndex::apply_edit`, keeps the caret valid, and round-trips the document text;
  - undo/redo: edit grouping (a typed run = one undo step or per-keystroke grouping, documented), redo stack cleared on new edit, parity with a replayed command log;
  - reveal-aware layout: the caret's line reveals markers, moving away collapses them, and the layout height updates accordingly;
  - viewport: scroll follows the caret, clamping at document bounds;
  - a seeded randomized test replaying random command sequences and asserting invariants (caret in bounds, selection ordered, document text equals a reference String model).
- AC-3: A micro-benchmark of command throughput (commands/second on the 3.8 MB fixture) is recorded in the report.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-014/build/report.md` with the API, command set, invariants, timings, and limitations.
