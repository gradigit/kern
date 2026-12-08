# KU-win-010 adversarial review

- **Unit:** KU-win-010 - spec-corpus conformance lane + mutation gate
- **Reviewer:** adversarial reviewer subagent (SubQ Savant), read-only on the repo
- **Date:** 2026-12-08
- **Verdict:** **pass-with-findings**

## Scope and method

Read: `windows/crates/kern-core/tests/spec_conformance.rs` (746 lines),
`tests/golden/spec_golden.jsonl` (47 entries), `windows/mutants.toml`,
`windows/scripts/mutants.sh`, `src/{block_index.rs,decoration.rs,cache.rs}`,
`tests/{decoration.rs,block_differential.rs,block_decoration.rs}`,
`.swarm/units/KU-win-010/{brief.md,plan.md,build/report.md}`, and the
cargo-mutants 27.1.0 sources/docs in the local registry.

Experiments ran only in the builder's scratch copy
`.swarm/scratch/KU-win-010/ab` (a byte-identical copy of `windows/` with a warm
target dir) and in new files under `.swarm/scratch/KU-win-010/`. No repo
source file was modified (`git status` after the review matches the state
before it).

I tried to make the lane vacuous, make the goldens self-fulfilling, and make
the mutation score misleading. The lane survived the main attacks; the
findings below are about test-oracle strength, golden hygiene and mutation
operational risk, not about the correctness of the two scanner fixes.

## Findings

### F-AR-001 - `GOLDEN_SELECTION` is not enforced as a set; a swapped entry silently goes unpinned

- **Severity:** S3
- **Confidence:** high (demonstrated)
- **Evidence:** `spec_conformance.rs:699-745` iterates the *golden file*, and the
  only cross-check against `GOLDEN_SELECTION` is
  `assert_eq!(checked, GOLDEN_SELECTION.len())` (`:741-745`) plus a duplicate
  check (`:715-718`). Count equality plus uniqueness does not imply set
  equality: one entry can be missing from the file while another file entry
  is not in the selection, and the counts still match.
- **Repro:** in the scratch copy, change
  `("commonmark-0.31.2", 80)` to `("commonmark-0.31.2", 81)` in
  `GOLDEN_SELECTION` without regenerating, then run
  `cargo test -p kern-core --test spec_conformance curated_golden`.
- **Expected vs actual:** expected a failure ("selection entry 81 is not
  pinned"); actual `test ... ok`. Example 80 is still checked, example 81 is
  not checked at all, and nothing says so.
- **Fix:** collect the file's `(corpus, number)` pairs into a `BTreeSet`, sort
  `GOLDEN_SELECTION` into another, and `assert_eq!` the two sets (or iterate
  the selection and look each entry up in the file).

### F-AR-002 - `cargo test -- --ignored` silently re-blesses the checked-in golden

- **Severity:** S3
- **Confidence:** high (demonstrated)
- **Evidence:** `spec_conformance.rs:629-654`: the `#[ignore]`d
  `regenerate_spec_golden` unconditionally calls `std::fs::write(golden_path(),
  out)` with the *current* decoration output and asserts nothing. Running
  ignored tests is a normal action (`cargo test -- --ignored` or
  `--include-ignored`), and in this binary that runs exactly the regenerator,
  not the comparison.
- **Repro:** in the scratch copy, corrupt one expected range in
  `spec_golden.jsonl`; the normal test fails
  (`commonmark-0.31.2 example 62 block 0 piece 0: expected ... got ...`). Run
  `cargo test -p kern-core --test spec_conformance -- --ignored`: the
  regenerator passes and overwrites the file. The normal golden test is green
  again. If the corruption had come from a decoration regression instead of a
  hand edit, the regression would have been blessed the same way.
- **Expected vs actual:** expected an ignored diagnostic to be unable to
  rewrite a checked-in oracle as a side effect; actual it does, and the run
  looks successful.
- **Fix:** gate regeneration on an explicit environment variable (for example
  `UPDATE_SPEC_GOLDEN=1`, asserting it is set), or write to a temp path and
  require a deliberate move, or move regeneration into a separate script that
  also prints the diff before writing.

### F-AR-003 - In-place mutation has no guard for ungraceful termination; a killed run can poison the source tree

- **Severity:** S3
- **Confidence:** medium (mechanism verified in cargo-mutants source and docs;
  the unhandled-signal path was not executed)
- **Evidence:** `scripts/mutants.sh:15-18` documents in-place mode and
  `:71-76` enables it by default (`--in-place`, no `--jobs`). Reverting is an
  ordinary statement, not a drop guard:
  `cargo-mutants-27.1.0/src/lab.rs:308` (error path) and `:314-316` (normal
  completion). A single Ctrl-C *is* handled: `src/interrupt.rs:16` installs a
  ctrlc handler that sets a flag, `src/process.rs:112-116` terminates the
  child and returns an error, and the error path reverts. What is not
  handled is SIGTERM, SIGHUP (closing the terminal/SSH session), SIGKILL,
  OOM, a crash or power loss - and cargo-mutants' own docs warn that sudden
  interruptions may leave mutations in place (`book/src/cautions.md:21`,
  `book/src/in-place.md:11`). The script has no `trap`, no backup, and no
  clean-tree check before or after.
- **Repro:** start `./scripts/mutants.sh cache.rs`, then `kill -TERM` the
  cargo-mutants process (or close the terminal) during one of the ~14 s
  mutant test runs; `git diff` can show a mutated `cache.rs`/`decoration.rs`.
  (Not executed to avoid touching the repo; the revert is a non-signal-safe
  statement and SIGTERM has its default disposition.) The next run then
  treats the leftover mutant as the original, and any concurrent session
  testing the same checkout sees the mutated code.
- **Expected vs actual:** expected the tree to be restored or at least
  detected after an interrupted run; actual only Ctrl-C is restored, and
  nothing detects a leftover mutation.
- **Fix:** refuse to start when `git status --porcelain` is dirty for the
  scoped files; keep a backup and `trap 'cp backup file' EXIT HUP TERM`; and
  after the run, fail if the scoped files differ from the pre-run state. At
  minimum document the termination risk next to the in-place rationale.

### F-AR-004 - 94.4% is a mixed-run score, not the `cache.rs` score

- **Severity:** S4
- **Confidence:** high (from `mutants.out`)
- **Evidence:** `.swarm/scratch/KU-win-010/mutants/out/mutants.out` shows
  `caught.txt` = 16 `cache.rs` mutants + 1 `decoration.rs` mutant,
  `missed.txt` = 1 `decoration.rs` mutant,
  `unviable.txt` = 2 `cache.rs` mutants. So `cache.rs` alone is 16/16 viable
  = **100%**; the 17/18 = 94.4% figure is the mixed run that `--re` produced
  (18 cache + 2 decoration, reproduced with
  `cargo mutants --list --config mutants.toml --re '^crates/kern-core/src/cache\.rs:'`).
- **Expected vs actual:** the report does say "bounded" and explains the
  quirk (`report.md:134-138`), but the line "Mutation score: ... 94.4%"
  directly under the `mutants.sh cache.rs` run invites reading it as the
  cache score, when the only miss is in `decoration.rs`.
- **Fix:** report per file: "cache.rs: 16/16 viable caught (2 unviable);
  mixed run: 17/18 = 94.4%; the miss is decoration.rs:806".

### F-AR-005 - The missed `subtract_widgets` mutant is not demonstrably a "real test gap"

- **Severity:** S4
- **Confidence:** medium
- **Evidence:** I applied exactly that mutant
  (`Claim { range, ..claim.clone() }` -> `Claim { ..claim.clone() }`,
  `decoration.rs:805-808`) in the scratch tree and compared the no-caret
  decoration of all 1322 spec examples plus 12 targeted widget/claim inputs
  (images in tables, inside definitions, pipes in destinations/titles, task
  boxes). Output was byte-identical; only the unused-variable warning
  differed. The mutant is missed because no test distinguishes it - but I
  could not construct an input that distinguishes it either.
- **Expected vs actual:** `report.md:136-138` calls it "a real test gap for
  widget/claim overlap, left recorded rather than papered over". Actual
  evidence says it may be an equivalent mutant (or the overlap is
  unreachable), not a demonstrated gap.
- **Fix:** either add the input that shows the overlap and the wrong output
  (which would kill the mutant), or label it "possibly equivalent - no
  observable behavior found; revisit if widget/claim overlap becomes
  reachable".

### F-AR-006 - Per-example invariants are one-directional: 88% of examples pass with a decoration that hides nothing

- **Severity:** S4 (residual risk; the report discloses the one-way oracle)
- **Confidence:** high (measured)
- **Evidence:** all hidden/reveal checks only inspect `Hidden`/`HiddenBlock`
  pieces (`spec_conformance.rs:246-325`). Replacing `decorate_block`'s output
  with one plain `Text` piece per block yields
  `SPEC-CONFORMANCE total examples=1167 blocks=1707 ... hidden_pieces=0 ...
  widgets=0` and only 155 violations (77 CommonMark + 78 GFM examples), every
  one of them "visible text piece covers definition span". So 1167/1322
  examples (88%) satisfy every per-example invariant while hiding nothing and
  emitting no widgets.
- **Expected vs actual:** the doc comment and report are honest that
  "hidden is syntax" is the checked direction, and the aggregate
  non-vacuity asserts (`:472-476`) do catch the global all-text case. Actual:
  a per-construct regression that merely *stops hiding* one marker type is
  invisible to this lane unless the golden subset pins that construct.
- **Fix:** add the converse where an oracle exists - compare the displayed
  text (non-hidden pieces) against pulldown's text content with entity/escape
  normalization, or assert per-example hidden-piece counts for examples whose
  source contains inline constructs. At minimum state the 88% figure in the
  report's limitations instead of only "one-directional".

### F-AR-007 - Golden subset omits the shapes that just failed and task lists

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `GOLDEN_SELECTION` (`spec_conformance.rs:492-544`) contains
  no CommonMark 93, no 312/313, and no task-list example, although
  `BlockMarkerRole::TaskBox` has two variants and both corpora contain the
  fixed shapes. `report.md:40-42` says "the spec lane keeps them covered by
  example" - true for the property lane, not for the exact-output golden.
  `block_differential.rs:166-176` pins the three shapes structurally and
  `block_decoration.rs:636-681` covers task boxes, so this is a duplication
  gap, not a correctness hole.
- **Expected vs actual:** expected the examples that motivated a fix to be
  pinned exactly; actual they are not in the golden file.
- **Fix:** add CM 93, 312, 313 and one task-list example to
  `GOLDEN_SELECTION`, regenerate (through the guarded path from F-AR-002).

## What held up

- **Corpus coverage is complete and honest.** Both JSONs are embedded with
  `include_str!`; `load_examples` reads the real `markdown` field, panics on
  malformed entries rather than skipping, and the test asserts
  652 + 670 = 1322. The printed stats reproduce exactly: 1322 examples,
  2032 blocks, 8128 caret runs, 2859 hidden inline bytes, 5989 hidden block
  bytes, 165 definition spans, 44 widgets. No example is silently dropped.
- **Runtime and flakiness are fine.** 0.53 s wall on this machine, no RNG, no
  timeouts, no ordering dependence. Machine load cannot flip it.
- **The lane is not vacuous overall.** It found six real failures during the
  build (three shapes in both corpora), the non-vacuity asserts require
  hidden inline/block bytes, definitions and widgets, and it re-fails if the
  global decoration hides nothing (my all-text experiment dies on those
  asserts). The hidden-over-visible-text oracle is the same independent
  pulldown mask as `tests/decoration.rs` and it does catch the dangerous
  direction (hiding rendered text).
- **The golden format is well formed.** 47 unique entries (29 CommonMark,
  18 GFM), exact piece comparison, markdown freshness checked against the
  corpus, duplicate entries rejected, block count compared. The failure
  message identifies the first differing block/piece.
- **Mutation scope claims check out.** `cargo mutants --list` gives exactly
  580 mutants (cache 18, decoration 344, inline 218); the `--re` quirk is
  real (18 cache + 2 decoration); `exclude_re = ["impl Debug"]` leaves 0
  Debug mutants (it is inert today - there are no manual `impl Debug` - but
  not wrong); `cache.rs`'s viable mutants are all caught.
- **The two scanner fixes match the spec.** CommonMark 93 expects
  `> foo\nbar\n===` to stay one quoted paragraph; 312 expects `d\n- e` as item
  text; 313 expects `3. c` as indented code. The `!lazy` promotion guard
  (`block_index.rs:848-861`) and the three-column sibling rule
  (`:604-640`, mirrored in `decoration.rs:565-600`) produce exactly those
  shapes. A 4000-document list/quote fuzz against pulldown shows mismatching
  documents dropping from 965 (pre-fix HEAD) to 884 (current); the only three
  documents that mismatch now but not before are explained by a pre-existing
  lazy empty-list-item divergence (`> foo\nbar\n-` behaves identically on
  HEAD). cmark-gfm, the reference implementation, agrees with pulldown and
  markdown-it that the bare `-` there opens a list, so it is a genuine
  pre-existing Kern divergence - just not one this unit introduced.
- **In-place mode restores correctly on a normal run and on Ctrl-C.**
  cargo-mutants reverts after each mutant and on the interrupt error path;
  the risk in F-AR-003 is only ungraceful termination (SIGTERM/SIGHUP/kill).

## Verdict

**pass-with-findings.** The acceptance criteria are met: the conformance lane
really loads and checks all 1322 examples with meaningful invariants, the
golden subset is exact and well-formed, the mutation gate is scoped and its
score is bounded as described, and the two scanner fixes are spec-aligned.
The findings are about hardening the oracle (F-AR-001, F-AR-002, F-AR-006),
operational safety (F-AR-003) and precise reporting (F-AR-004, F-AR-005,
F-AR-007). None of them invalidates the lane; F-AR-001 through F-AR-003 are
worth fixing before this becomes a shared gate.
