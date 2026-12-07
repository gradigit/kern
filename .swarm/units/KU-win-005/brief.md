# KU-win-005 brief

## Objective
Extend the block model so a renderer can address leaf constructs, and add inline span parsing over block source ranges: `InlineSpan { kind, range }` for emphasis, strong, code spans, links/images, autolinks, strikethrough, and escapes.

## Why
Block structure alone cannot drive WYSIWYG decoration or inline invalidation. The block index must expose the leaf construct (not only the outermost container) and a content hash, and inline spans must map back to document ranges.

## Non-goals
- No rendering, no decoration model, no incremental inline reparse yet (spans are computed per block on demand).
- No UI.

## Repo state
- `windows/crates/kern-core` has TextBuffer, parser, block_index (BlockIndex/Block/BlockKind/Container).
- `windows/crates/kern-bench` has the claim-safe harness.
- Fixture: `test-fixtures/native-editor-benchmark.md`.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-005/build/**`
- READ: everything else
- DENY: macOS sources, `wiki/`, `.okf/`, harness internals other than bench.rs/main.rs

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - block model: every block exposes an outermost container path and a leaf kind; content hash changes iff content changes; tests for a nested list inside a blockquote, a table, a fence inside a list;
  - inline spans: emphasis, strong, nested emphasis, code span with backticks, link/image with title, autolink, strikethrough, escapes; spans are ordered, non-overlapping, within the block range, and map to document byte offsets;
  - a seeded randomized test over the fixture slice asserting span invariants.
- AC-3: `cargo run --release -p kern-bench -- --runs 3 --warmup 1 --json` includes an `inline_parse_ms` metric for parsing inlines of visible-ish blocks (define the sample: e.g. the first 200 blocks).
- AC-4: `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- AC-5: No file outside OWN scope modified.

## Eval contract
Same command pattern as previous units; `git status --porcelain` only OWN paths.

## Output contract
`.swarm/units/KU-win-005/build/report.md` with status, changed files, results, span coverage, and limitations.
