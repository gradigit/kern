# KU-win-010 technical review

Reviewer: TECHNICAL REVIEWER subagent · Date: 2026-12-08 · Unit: KU-win-010
(spec-corpus conformance lane + mutation gate)
Repository: `~/Projects/kern`

Scope read: `windows/crates/kern-core/tests/spec_conformance.rs`,
`windows/crates/kern-core/tests/golden/spec_golden.jsonl`,
`windows/mutants.toml`, `windows/scripts/mutants.sh`,
`windows/crates/kern-core/src/{block_index.rs,decoration.rs,cache.rs}`,
`windows/crates/kern-core/tests/block_differential.rs`,
`windows/crates/kern-core/Cargo.toml`, `windows/Cargo.lock`, and the unit's
brief/plan/build report.

Verdict in one line: **PASS** - the two scanner fixes are correct against
CommonMark and pulldown-cmark, all claimed gates reproduce, and the report's
numbers are exact; the findings below are test-architecture and robustness
improvements, none blocking.

## Findings

### F-TR-001 · medium · confidence high - No document-level block completeness check

- Evidence: `windows/crates/kern-core/tests/spec_conformance.rs:378-428`
  (`for block_index in 0..index.blocks().len()`), plus the aggregate smoke
  asserts at `:472-476`.
- Expected: a scanner regression that drops or merges a block should fail the
  conformance lane, since the lane is the external-oracle regression gate for
  `block_index.rs`.
- Actual: every invariant is evaluated only over blocks the index produced.
  Bytes outside every block are never decorated and therefore never checked
  by tiling, hidden-mask, marker or definition checks. A dropped block would
  silently disappear from the report. I probed all 1,322 examples: the only
  non-whitespace bytes currently outside blocks are bare container markers on
  empty quote lines (7 examples / 10 bytes per corpus, e.g.
  `">\n>  \n> \n"`), which the differential test already allows as a known
  divergence. So a completeness assertion is feasible today.
- Fix: assert that every non-whitespace byte is inside a block or on a
  container-only line, or reuse `block_differential.rs`'s role projection over
  all corpora examples (the projection would then also catch nesting changes).

### F-TR-002 · medium · confidence high - Golden subset pins only the no-caret view

- Evidence: `windows/crates/kern-core/tests/spec_conformance.rs:611-624`
  (`encode_document` always calls `decorate_block(..., Reveal::NONE)`); golden
  entries in `tests/golden/spec_golden.jsonl` contain no caret field.
- Expected: the golden is described as pinning "exact span/decoration output"
  (`spec_conformance.rs:22-24`, `build/report.md:85-93`); caret reveal is half
  of `decorate_block`'s contract and the mode the editor uses while typing.
- Actual: only `Reveal::NONE` output is frozen. Reveal-specific behavior
  (marker visibility, image re-partitioning, line-scoped block markers) is
  covered only by property checks (which are one-directional, see F-TR-003
  context) and small unit tests - and the mutation run that might catch reveal
  regressions was only executed for `cache.rs`.
- Fix: include one or two caret views (e.g. caret at block start and midpoint)
  in `encode_document` for the golden entries, or explicitly state the
  no-caret limitation in the module doc and report.

### F-TR-003 · low · confidence high - New setext differential case does not discriminate the bug it claims to pin

- Evidence:
  `windows/crates/kern-core/tests/block_differential.rs:164-166`
  (`quote_lazy_setext_after_lazy`, `"> foo\nbar\n==="`),
  `block_differential.rs:100-118` (`index_roles` records one role per line at
  the block's start line, from `block.kind`), and
  `windows/crates/kern-core/src/block_index.rs:973-983` (`public_kind` returns
  the outermost container kind, so a setext heading inside a quote projects to
  `Role::Quote` exactly like a paragraph).
- Expected: a case that fails against the pre-fix scanner (which promoted the
  lazy `===` to a setext underline).
- Actual: both the old and new scanners project line 0 to `Role::Quote` and
  the following lines to `None`, so the case passes either way. The spec lane
  is the only guard for the setext-lazy fix. Accordingly,
  `build/report.md:40-42` ("pins all three shapes") is overstated - the two
  list shapes are real guards, the setext one is not.
- Fix: add a `block_index.rs` unit test asserting `blocks()[0].leaf` is
  `Paragraph` (not `SetextHeading`) for `"> foo\nbar\n==="`, or extend the
  differential projection to record the leaf role; correct the report claim.

### F-TR-004 · low · confidence high - The 94.4% mutation score conflates two files

- Evidence: `build/report.md:121-138`. The recorded run is
  `./scripts/mutants.sh cache.rs`, yet it reports
  `crates/kern-core/src/decoration.rs:806:17: delete field range ...` as the
  single miss, and computes "17 caught of 18 viable = 94.4%". Verified: the
  `--re` filter used by the script yields exactly 20 mutants - 18 from
  `cache.rs` and 2 struct-field mutants from `decoration.rs` - because
  cargo-mutants pushes struct-literal field mutants without applying
  `allows_mutant` (`cargo-mutants-27.1.0/src/visit.rs:738-745` vs
  `:329-341`). The report's "cargo-mutants quirk" explanation is accurate.
- Expected: a score attributable to a file/scope.
- Actual: the percentage mixes a fully-run `cache.rs` with an incidental
  `decoration.rs` sample; the reader cannot tell the per-file numbers from the
  recorded output (and `mutants.sh:5` still says "18 cache mutants" for a run
  that finds 20).
- Fix: report per-file outcomes (e.g. `cache.rs`: all viable caught;
  `decoration.rs`: 1 of 2 caught), keep 94.4% only as the aggregate of the
  recorded run, and align the script's comment.

### F-TR-005 · low · confidence high - In-place mutation runs are not hardened against a hard interrupt

- Evidence: `windows/scripts/mutants.sh:13-18` (warns only about concurrent
  edits and relies on "restores the mutated file after each mutant"),
  `:71-76` (`--in-place`).
- Expected: after any interruption the working tree is restored.
- Actual: cargo-mutants reverts the mutant on normal completion and on
  interrupt/internal error (`cargo-mutants-27.1.0/src/lab.rs:308,315`), so
  Ctrl-C is fine; but SIGKILL or a harness/CI timeout can leave a mutated
  source file in the checkout. The script has no backup/trap of its own.
- Fix: document the residual risk, or save a copy of the target file and
  restore it from an `EXIT`/`INT`/`TERM` trap (and a `git diff --quiet` guard
  before starting).

### F-TR-006 · low · confidence high - Golden coverage gaps and a few low-value entries

- Evidence: `windows/crates/kern-core/tests/golden/spec_golden.jsonl` (47
  entries; verified equal as a set to `GOLDEN_SELECTION`). No entry contains a
  `task_box` role, a closing code fence (`code_fence` appears only once, the
  opening fence of example 128), or a table alignment row. Nine GFM entries
  duplicate CommonMark examples with identical markdown (GFM 161/206/231/338/
  360/493/602/632/653 duplicate CM 192/228/253/329/350/482/594/613/648), and
  GFM 621/624/629 pin plain text because GFM autolink literals are deliberately
  not enabled (`parser.rs:21-28`) - so `build/report.md:79-83`'s "covering ...
  autolinks" overstates the GFM side.
- Expected: the curated subset exercises every `BlockMarkerRole` variant and
  the report describes what is actually pinned.
- Actual: `TaskBox` (both states) is never golden-pinned, the fence-close path
  is never golden-pinned, and some entries add no distinct coverage.
- Fix: add `- [ ]`/`- [x]`, a closed fence, and a `:---:` alignment table;
  reword the report's coverage sentence.

### F-TR-007 · low · confidence high - Regeneration test writes a tracked fixture non-atomically and silently

- Evidence: `windows/crates/kern-core/tests/spec_conformance.rs:629-654`
  (`std::fs::write(golden_path(), out)`).
- Expected: regeneration is an explicit, safe, verifiable operation.
- Actual: a direct overwrite - an interrupt can truncate the golden, and
  `cargo test -- --include-ignored` rewrites a tracked file as a side effect
  with no console message or post-write verification.
- Fix: write to a sibling temp file and rename, print the written path and
  entry count, and optionally re-run the comparison after writing.

### F-TR-008 · low · confidence high - `reveal_error` can panic instead of reporting a bad marker index

- Evidence: `windows/crates/kern-core/tests/spec_conformance.rs:304`
  (`&parse.nodes[*marker_of]`) vs `:275` (`parse.nodes.get(*marker_of)` in
  `hidden_marker_error`).
- Expected: a malformed `marker_of` produces a precise failure message.
- Actual: the no-caret pass reports it, but the caret passes index directly
  and panic; `catch_unwind` turns that into an opaque "panicked" line for the
  example instead of the marker detail.
- Fix: use `.get()` in `reveal_error` and return an error message on `None`.

### F-TR-009 · low · confidence high - The "three columns" check is byte-counted, so tabs still diverge (pre-existing)

- Evidence: `windows/crates/kern-core/src/block_index.rs:604-617` (new
  `indent <= 3` guard) and `:998-1004` (`count_spaces` counts a tab as one
  byte). Verified with probes:
  `"- a\n\t- b\n"` is nested by pulldown-cmark (list inside item) but a
  sibling here; `"- a\n\t  - b\n"` is the reverse (pulldown one item, scanner
  nested list). The same tab/column disagreement is already documented as
  F-AR-004 in `windows/crates/kern-core/src/decoration.rs:486-490`.
- Expected: sibling detection in CommonMark columns (a tab advances to the
  next tab stop of 4).
- Actual: the new code comment says "three columns" while the value is a byte
  count; behavior for tab-indented markers is unchanged from before the fix,
  so this is not a regression.
- Fix: at minimum document the tab caveat next to the new guard; ideally count
  columns with tab stops for this check.

### F-TR-010 · low · confidence high - Golden file is not checked for set equality with the selection

- Evidence: `windows/crates/kern-core/tests/spec_conformance.rs:699-745`
  (iterates the file, checks duplicates and `checked == GOLDEN_SELECTION.len()`).
- Expected: the golden file contains exactly the selected examples.
- Actual: because the assertion is a count plus duplicate detection, a
  hand-edited file that swaps one valid example for another (both from the
  corpus) still passes. Regeneration happens to keep them equal, so this only
  matters for manual edits.
- Fix: collect `seen` and assert it equals the `GOLDEN_SELECTION` set.

## Strengths

- The corpora are embedded with `include_str!` and the example count is pinned
  (`spec_conformance.rs:60-69,440-444`): cwd-independent, and a corpus change is
  a deliberate test change. Reproduced exactly: 652 + 670 examples.
- The conformance stats in the report are exact, not approximated. I reran the
  lane: `examples=1322 blocks=2032 caret_runs=8128 ... definition_spans=165`,
  matching `build/report.md:69-71` byte for byte, with a measured runtime of
  0.46 s in debug - the 4-carets-per-block strategy is cheap enough to add
  more carets later.
- The property set is well chosen and independent where it can be: exact
  tiling, hidden-must-not-be-pulldown-text, inline marker must lie in its node,
  definitions never visible, reveal honesty. The oracle is the same one used
  by `tests/decoration.rs:54-86` (verified), and it is the check that caught
  the two real scanner bugs.
- The scanner fixes are correct on the evidence:
  - setext lazy continuation: CommonMark 93 (`"> foo\nbar\n==="`) now yields
    a paragraph inside the quote, matching the spec HTML and pulldown; a
    quoted underline (`"> foo\n> ==="`) still promotes, and `"> Foo\n---"`
    (example 92) still closes the quote and yields a rule - all probed
    directly against pulldown-cmark and `BlockIndex`.
  - list marker indentation: CommonMark 312 now gives four sibling items with
    `"- e"` as text and 313 gives two items plus `3. c` as indented code,
    matching the spec HTML; probed via `BlockIndex` block ranges.
  - decoration mirrors the same `indent <= 3` rule
    (`decoration.rs:565-601`), and the setext claim is gated on the block's
    leaf kind (`decoration.rs:452-464`), so decoration cannot disagree with
    the scanner on these paths.
- `serde_json` is a dev-dependency only (`kern-core/Cargo.toml:14-17`), and the
  lock change is additive: the only diff is one dependency edge under
  `kern-core`; the `serde_json` package was already locked through
  `kern-bench`.
- The mutation setup is real, not just policy: `cargo-mutants 27.1.0` is
  installed, `mutants.toml` parses, and `cargo mutants --list` reproduces the
  report's scope sizes exactly - 580 mutants (cache 18, decoration 344, inline
  218). The `internal.rs` substitution is justified (the file does not exist);
  `inline.rs` is the parser core. CLI `--timeout` correctly overrides the
  config multiplier (`timeouts.rs:64-70`).
- The report is candid about the bounded score, the in-place caveat, the
  one-directional oracle, sampled carets and the single-file-full-run
  limitation. Its cargo-mutants quirk explanation is factually correct.
- All gates reproduce: full workspace test suite (54+7+123+23+1+7+1+1+12+3+3+
  15+2 passing), clippy `-D warnings`, `cargo fmt --check`, and the release
  build target is up to date. The report's gate transcript matches my run.

## Verdict

**PASS.** AC-1..AC-5 are evidenced: the conformance lane runs all 1,322 pinned
examples in under a second and caught two genuine scanner bugs (both fixed
consistently in scanner and decoration), the golden subset is deterministic and
documented, and the mutation gate is configured, runnable and honestly
bounded.

Recommended follow-ups, in order: F-TR-001 (document-level completeness),
F-TR-002 (reveal goldens), F-TR-003 (make the setext regression case
discriminating and correct the report), then the remaining low findings.
