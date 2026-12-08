# KU-win-009 regression review

Reviewer: regression subagent. Baseline: HEAD `ffb2449` (KU-win-008 accepted).
Scope reviewed: working-tree diff vs HEAD, unit artifacts, and the kern-core test suite.

## Baseline

```
git log --oneline -3
ffb2449 Add decoration model with ancestry and marker reveal (KU-win-008)
5fcff94 Harden inline cache key and tests (KU-win-007)
05d2675 Add bounded inline span cache (KU-win-007)

git status --porcelain
 M .swarm/program.md
 M windows/crates/kern-core/src/block_index.rs
 M windows/crates/kern-core/src/decoration.rs
 M windows/crates/kern-core/src/definitions.rs
 M windows/crates/kern-core/src/lib.rs
 M windows/crates/kern-core/tests/decoration.rs
?? .swarm/units/KU-win-009/
?? windows/crates/kern-core/tests/block_decoration.rs

git diff --stat
 .swarm/program.md                            |   3 +-
 windows/crates/kern-core/src/block_index.rs  |  44 +-
 windows/crates/kern-core/src/decoration.rs   | 786 +++++++++++++++++++++++++--
 windows/crates/kern-core/src/definitions.rs  |  45 ++
 windows/crates/kern-core/src/lib.rs          |   5 +-
 windows/crates/kern-core/tests/decoration.rs |  14 +-
 6 files changed, 824 insertions(+), 73 deletions(-)
```

No changes to `windows/crates/kern-bench/**`, `Cargo.toml`, `Cargo.lock`,
`inline.rs`, `cache.rs`, `parser.rs`, `buffer.rs` or `rng.rs`.

## Findings

### F-RR-001 - `PieceKind::HiddenBlock` is additive but breaks exhaustive matches

- Severity: S4 (informational; no in-repo consumer affected)
- Confidence: high
- Evidence: `decoration.rs` adds `PieceKind::HiddenBlock { role: BlockMarkerRole }`.
  `grep` shows no non-`kern-core` consumer of `PieceKind`; `cargo build --release`
  and the whole workspace test suite compile and pass, so every in-repo match is
  either updated or non-exhaustive.
- Expected: existing public APIs compatible or additive.
- Actual: the API grows by one variant, which is additive for callers that use
  `..`/`_` arms but a compile break for external code matching exhaustively.
  This is the plan's chosen design ("New `HiddenBlock` piece kind"), so it is a
  compatibility note, not a defect.

### F-RR-002 - `Definition.span` is additive but changes the struct's literal/equality surface

- Severity: S4 (informational)
- Confidence: high
- Evidence: `definitions.rs` adds `pub span: Range<usize>` to `Definition`.
  `Definition` derives `PartialEq, Eq`, and `DefinitionMap` (which also derives
  `PartialEq`) gains a `spans` field, so equality now also compares the span
  vector. `map_fingerprint` and `definition_epoch` are unchanged and do **not**
  hash the span, so cache keys and resolution identity are unchanged.
- Expected: additive field with no identity change.
- Actual: additive field; external struct literals/exhaustive destructuring
  would need updating (only `DefinitionMap::build` constructs `Definition`
  in-repo). Equality is stricter but consistent, and all existing tests pass.
  Correctness of the value itself is verified under F-RR-004's evidence: it is
  exactly pulldown-cmark's `LinkDef::span` (label, destination, title,
  continuation lines), not a re-derived range.

### F-RR-003 - `.swarm/program.md` is modified outside the unit's OWN paths

- Severity: S4 (process; not builder code)
- Confidence: high for "not source code", medium for "pre-existing"
- Evidence: `git diff .swarm/program.md` only changes the status table
  (KU-win-008 row gains its commit hash, KU-win-009 row is added as
  "in progress"). The build report states it was already modified when the unit
  started; nothing in the diff is decoration work, and no other file outside
  `windows/crates/kern-core/**` changed.
- Expected: only `windows/crates/kern-core/**` and
  `.swarm/units/KU-win-009/build/**` touched by this unit.
- Actual: the source changes are exactly in scope; the one out-of-scope tracked
  file is orchestrator bookkeeping. Recorded as an exception, same as KU-win-007's
  reconciliation did for process files. The unit directory itself
  (`brief.md`, `plan.md`, `refinement/ideas.md`, `build/report.md`) is
  orchestrator/builder process material, not source.

### F-RR-004 - `spans()` is effective definitions only (doc precision)

- Severity: S4
- Confidence: high
- Evidence: a scratch probe (`DefinitionMap::from_text("[dup]: /first\n\n[dup]: /second\n")`)
  returns exactly one span, covering `[dup]: /first`; the shadowed duplicate has
  no span. This matches `iter()` (first-wins) and the build report's documented
  limitation, but the sentence "Every definition's source span" can be read as
  including shadowed duplicates.
- Expected: a positional view of the map's effective definitions.
- Actual: exactly that; only the wording is imprecise. No behavioral issue for
  decoration: `ReferenceDefinition` blocks are hidden wholesale, and a duplicate
  inside a paragraph is the documented deferred gap.

## Comparison table

| # | Check | Method | Result |
|---|---|---|---|
| 1 | Public APIs compatible/additive; previous tests present and passing; none weakened | Source diff of every public item; `cargo test` full workspace; test-name inventory diff HEAD vs working tree | **Pass with notes.** All HEAD tests still exist and pass except one rename. 225 HEAD tests -> 242 now: +16 `block_decoration` tests, +1 `definitions::spans_are_sorted_...`; `reference_definition_blocks_stay_visible_text_for_now` was renamed to `reference_definition_blocks_have_no_inline_nodes` with an **identical body** (only the name/comment changed to reflect that hiding moved to `decorate_block`). The only edited existing test file, `tests/decoration.rs`, merely extends two helper patterns to treat `HiddenBlock` as hidden; no assertion was removed or relaxed, and `decorate` never emits that variant. See F-RR-001/F-RR-002. |
| 2 | Inline decoration output unchanged for the same inputs | A/B harness compiled from identical source against a HEAD copy and the working-tree copy of `kern-core`; corpus = every `*.md` under `test-fixtures/` plus 200 seeded generated documents; per block, carets at `None`, start/end, every node/content/link boundary (sampled to 128 when larger), start-1 and end+1; pieces hashed (range, kind, styles, `marker_of`, widget payload) | **Pass.** 39,111 blocks / 485,776 caret runs; the two dumps are byte-identical (`diff` empty). Artifacts: `.swarm/scratch/KU-win-009/ab/dump-{head,current}.txt`. |
| 3 | Span-only output, reference resolution, cache, block incremental invariant still pass | `cargo test --offline` filtered | **Pass.** `inline_spans` 3/3, `reference_links` 15/15, cache tests 6/6, `incremental_blocks` 12/12, lib 122/122, `block_differential` 1/1, `fixture_block_index` 1/1, `fixture_line_perf` 1/1, `randomized_buffer` 3/3, `decoration` 7/7, `block_decoration` 16/16, kern-bench 54+7. Zero failures. |
| 4 | `Definition.span` addition is additive and correct | Source review of `DefinitionMap::build`; slice probe printing `&text[span]` | **Pass.** The field is copied from pulldown-cmark's `LinkDef::span` (already used for block attribution at HEAD), not recomputed. Probe: `[a]: /u "t"\n` -> `0..11` = `[a]: /u "t"`; multiline -> `[b]:\n  /b\n  "title"`; in a quote -> `[c]: /c` (prefix excluded, `>` is claimed separately); duplicate -> first only. Trailing newline is excluded and the decoration extends over the rest of the line (documented). |
| 5 | Scope | `git status`, `git diff --name-only`, `git diff .swarm/program.md` | **Pass with exception.** All source/test changes are under `windows/crates/kern-core/**`; `.swarm/program.md` is orchestrator status bookkeeping (F-RR-003). |
| 6 | No kern-bench changes, no schema change | `git status`; no `Cargo.toml`/`Cargo.lock` diff; kern-bench untouched | **Pass.** kern-bench source and tests are unchanged (they still pass), and no manifest, lockfile or serialized schema changed. `Definition`/`DefinitionMap` are in-memory Rust types, not a serialized schema. |

## Additional observations

- `block_index.rs` changes are visibility-only (`fn` -> `pub(crate) fn`, field
  visibility) plus the new `BlockIndex::block_byte_range`; no scanner logic
  changed. `block_byte_range` converts the block's char range with
  `TextBuffer::char_to_byte` in one place and is the only new bridge between
  the char and byte coordinate systems.
- `decorate` itself is untouched; the only change to pre-existing code is the
  extraction of `Decorator`'s push helpers into free functions. I read the
  moved bodies line by line: they are identical, and the A/B run confirms no
  behavioral change.
- `DefinitionMap::fingerprint` and `Definition::epoch` exclude the new span, so
  the inline cache key and resolution identity are unchanged; no
  `INLINE_PARSER_VERSION` bump is needed and none was made.
- `cargo build --release --offline` is up to date (exit 0).

## Verdict

**pass-with-findings** - no regression found. Inline decoration is
byte-identical to HEAD over 39,111 blocks / 485,776 caret runs, every previous
test still exists and passes (one semantically identical rename), and all
span/reference/cache/incremental suites pass. The findings are S4
compatibility/process notes (F-RR-001, F-RR-002, F-RR-003) and one S4 doc
precision note (F-RR-004).
