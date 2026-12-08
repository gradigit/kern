# KU-win-012 brief

## Objective
Build a display map over decorated blocks: a bidirectional mapping between source byte offsets and display UTF-16 offsets, accounting for hidden markers (zero width), visible text, and atomic widgets, with affinity at boundaries and line segmentation.

## Why
DirectWrite lays out a display string in UTF-16, while the editor model is source bytes. Every caret, selection, hit-test, and IME operation needs a lossless mapping that never lands inside a surrogate pair, never splits a widget, and knows which side of a hidden marker a caret belongs to.

## Non-goals
- No actual DirectWrite, no layout, no UI.
- No viewport/height tree yet (per-block map only, with a document-wide helper if cheap).

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-012/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - tiling: entries cover the block's source range and the display range exactly, in order;
  - widths: visible text entry display width equals the UTF-16 length of its source slice; hidden entries are zero width; widgets are one atomic unit;
  - monotonicity: source order matches display order, round-trip source->display->source is identity for text positions;
  - surrogate clamp: no display offset lands inside a surrogate pair, including for emoji/astral text;
  - affinity: a position at a hidden-marker boundary resolves deterministically to before/after, and both affinities produce the same display offset but distinct source positions;
  - lines: CRLF, hidden line breaks, and no phantom trailing line;
  - a naive per-UTF-16-unit differential test over generated documents;
  - the spec-corpus sweep builds a display map for every example without panic and satisfies the invariants.
- AC-3: `cargo run --release -p kern-bench -- --runs 3 --warmup 1 --json` reports `display_map_ms`.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-012/build/report.md` with the API, invariants, corpus stats, timings, and limitations.
