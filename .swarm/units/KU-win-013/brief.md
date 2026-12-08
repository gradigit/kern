# KU-win-013 brief

## Objective
Create the `kern-layout` crate: a platform-independent layout engine over `DisplayMap` and `BlockIndex`, with a `TextMetrics` trait (mock metrics for tests), line wrapping, line boxes, a height-summary index for scroll mapping, viewport computation, and hit testing (point -> source offset, source offset -> caret rect).

## Why
This is the layer between the text model and the Windows renderer. Keeping it headless means wrapping, scrolling, and hit testing can be tested exhaustively on Linux before any DirectWrite code exists; the Windows backend will implement `TextMetrics` with DirectWrite.

## Non-goals
- No Win32, no DirectWrite, no painting.
- No editing commands or selection model yet (next unit).
- No incremental layout cache yet; correctness first, with a documented performance measurement.

## Repo state
- `windows/crates/kern-core` has BlockIndex, DisplayMap, decoration, inline, cache, definitions.
- Workspace at `windows/Cargo.toml`; `kern-bench` at `windows/crates/kern-bench`.

## File scope
- OWN: `windows/crates/kern-layout/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-013/build/**`
- READ: everything else
- DENY: macOS sources, `wiki/`, `.okf/`, other crates' sources

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - wrapping at a width with mock metrics: greedy word wrap, long-word hard break, explicit breaks, CRLF, tabs (documented policy), unicode widths (mock returns UTF-16 width), empty blocks;
  - line boxes carry exact source and display ranges and tile the block;
  - height summary: scroll offset <-> block/line mapping is exact and consistent under insertion/removal of blocks (O(log n) prefix structure);
  - viewport: given scroll offset + viewport height, the visible block/line range is correct, including at document start/end and with zero-height blocks;
  - hit testing: `offset_to_caret_rect` and `point_to_offset` round-trip for every caret position on generated documents; points outside clamp; x positions inside a line map to the nearest caret;
  - a seeded randomized test over generated Markdown with random widths and scroll positions.
- AC-3: A layout benchmark is recorded in the report (build time for the 3.8 MB fixture at a fixed width, plus a hit-test microbench), with p50 over at least 3 runs. Do not add it to kern-bench this unit (no harness churn).
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-013/build/report.md` with the API, invariants, measured timings, and limitations.
