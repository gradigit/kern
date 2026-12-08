# KU-win-010 brief

## Objective
Add an external conformance lane over the pinned CommonMark/GFM spec corpora already in the repo, and a scoped mutation-testing gate for the inline/decoration core.

## Why
The incremental invariant compares the parser against itself. The spec corpus (652 CommonMark + 670 GFM examples) is an external oracle the macOS Kern already uses, and mutation testing measures whether the tests actually catch injected defects.

## Non-goals
- No HTML renderer parity (we do not render HTML); assert structural/property invariants and curated semantic goldens.
- No UI.

## Repo state
- `test-fixtures/spec/` holds the CommonMark/GFM JSON (locate exact filenames).
- `windows/crates/kern-core` has block index, inline parse, decoration, cache, definitions.
- The Python `cmarkgfm` oracle is used by the macOS suite (`scripts/spec_oracle_render.py`, `spec-requirements.txt`) but is not available on this machine's PATH; do not depend on it.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `windows/scripts/**`, `windows/mutants.toml`, `.swarm/units/KU-win-010/build/**`
- DENY: macOS sources, `wiki/`, `.okf/`, harness internals other than bench.rs/main.rs

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including a spec-conformance integration test that loads every example of both corpora and, for each:
  - builds a BlockIndex and decoration without panicking;
  - asserts decoration pieces tile the document exactly;
  - asserts hidden ranges are source markers;
  - asserts no visible text piece covers a reference-definition span;
  - records aggregate stats (examples, blocks, spans, hidden bytes) in the report.
  Plus a curated golden JSONL subset (>= 40 examples across block and inline features) asserting exact span/decoration output, with a documented regeneration command.
- AC-3: A mutation-testing setup exists: `windows/mutants.toml` scoping `internal.rs`/`cache.rs`/`decoration.rs`, and `windows/scripts/mutants.sh` with a documented bounded run. If `cargo-mutants` can be installed cheaply, run a bounded subset (single file or `--in-diff`) and record the mutation score; otherwise record the exact command and policy as not-run.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-010/build/report.md` with corpus stats, golden subset, mutation policy and any score, and limitations.
