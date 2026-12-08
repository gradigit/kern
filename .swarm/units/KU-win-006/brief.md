# KU-win-006 brief

## Objective
Add a document-scoped reference-definition table and make inline parsing resolve cross-block reference links and images (`[foo][bar]`, `[foo][]`, `[foo]`, `![alt][ref]`), with invalidation when a definition block changes.

## Why
KU-win-005's adversarial and technical reviews both found that per-block parsing loses document-wide definitions (`[foo]` in one block, `[foo]: /url` in another). This is a common Markdown construct and a correctness gap.

## Non-goals
- No rendering, no decoration model.
- No full inline cache yet beyond what the definition map needs (a definitions fingerprint is enough).

## Repo state
- `windows/crates/kern-core` has block_index (Block with leaf/content_hash/containers) and inline.rs (InlineSpan, parse_inlines).
- Fixture has zero reference links, so new dedicated fixtures/tests are required.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-006/build/**`
- READ: everything else
- DENY: macOS sources, `wiki/`, `.okf/`, harness internals other than bench.rs/main.rs

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - definition before and after use; duplicate labels (first definition wins per CommonMark); case-insensitive and whitespace-normalized labels; collapsed `[foo][]` and shortcut `[foo]`; image references; missing reference produces no span; multi-line definition block;
  - incremental: edit a definition block and assert the dependent inline spans update (via the definitions fingerprint / recompute);
  - a seeded randomized test: random documents with definitions and references, assert resolved spans match a whole-document pulldown-cmark parse for the reference constructs.
- AC-3: bench still runs with all metrics; add `ref_link_resolution` coverage to the stratified inline sample (or a dedicated metric if cheap).
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope modified.

## Eval contract
Standard command pattern; `git status --porcelain` only OWN paths.

## Output contract
`.swarm/units/KU-win-006/build/report.md` with status, changed files, results, and limitations.
