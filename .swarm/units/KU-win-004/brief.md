# KU-win-004 brief

## Objective
Build a block index and an incremental Markdown reparser in `kern-core`: given an edit range and replacement text, reparse only the affected block(s), with a proven invariant that the incremental result equals a full parse for arbitrary edit sequences.

## Why
This is the heart of the WYSIWYG engine. Full parsing is fine on open (30 ms for 3.8 MB) but unacceptable per keystroke. The macOS Kern solves this by re-importing the current paragraph; the Windows core needs a general block-level version with tests that can catch divergence.

## Non-goals
- No inline span parsing or rendering yet (blocks only: paragraphs, headings, lists, fences, blockquotes, tables, thematic breaks, HTML blocks).
- No WYSIWYG decoration, no UI.
- No change to `TextBuffer`'s public API beyond what the block index needs (prefer using it as-is).

## Repo state
- Root: ~/Projects/kern
- Core: `windows/crates/kern-core` (rope TextBuffer, GFM pulldown-cmark baseline)
- Harness: `windows/crates/kern-bench` (claim-safe v2)
- Fixture: `test-fixtures/native-editor-benchmark.md`
- Rust 1.94.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs` (add one incremental-reparse metric), `windows/crates/kern-bench/src/main.rs` (wire it), `.swarm/units/KU-win-004/build/**`
- READ: everything else
- DENY: macOS sources, `wiki/`, `.okf/`, `windows/crates/kern-bench/src/{cli,env,gate,metrics,report}.rs` (harness internals must not be destabilized)

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - block boundary cases: setext heading, fenced code with varying fences, nested lists, blockquote, GFM table, thematic break, reference definition, HTML block;
  - a seeded randomized invariant test (>= 500 edits, alphabet with Markdown metacharacters, `\r`, `\n`, unicode) asserting incremental == full parse after every edit (block kinds and source ranges normalized);
  - empty document, edit at start/end, edit spanning multiple blocks, edit that opens/closes a fence.
- AC-3: `cargo run --release -p kern-bench -- --runs 3 --warmup 1` reports a new `incremental_reparse_ms` metric for a single mid-document paragraph edit, and it is substantially lower than `parse_ms` (record the ratio).
- AC-4: `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean.
- AC-5: No file outside the OWN scope modified.

## Eval contract
```
cd windows && cargo build --release           -> exit 0
cd windows && cargo test                     -> 0 failures
cd windows && cargo clippy --all-targets -- -D warnings -> exit 0
cd windows && cargo fmt --check               -> exit 0
cd windows && cargo run --release -p kern-bench -- --runs 3 --warmup 1 --json -> valid JSON with incremental_reparse_ms
git status --porcelain                       -> only the OWN paths
```

## Output contract
Write `.swarm/units/KU-win-004/build/report.md` with status, changed files, commands/results, the incremental/full ratio, and known limitations (e.g., which block kinds force a reparse tail).
