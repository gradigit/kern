# KU-win-010 regression review

- Unit: KU-win-010 - spec-corpus conformance lane (CommonMark + GFM) + scoped mutation-testing gate
- Baseline: `5c1df3c` (KU-win-009 accepted)
- Candidate: working tree of `~/Projects/kern` (7 modified files, 5 untracked additions)
- Reviewer: regression review only; no repo file was modified. Scratch evidence lives under `.swarm/scratch/KU-win-010/`.
- Verdict: **pass-with-findings** (3 x S4, no behavioral regression)

## Findings

### F-RR-001 - S4 - high confidence - `windows/Cargo.lock` changed outside the brief's OWN scope

- Evidence: `git status --porcelain` shows ` M windows/Cargo.lock`; `git diff -U0 windows/Cargo.lock` shows one added line, `+ "serde_json",`, inside the `kern-core` package dependency list. `git show HEAD:windows/Cargo.lock` already contains `[[package]] name = "serde_json" version = "1.0.157"` as a `kern-bench` dependency, so no package, version or checksum is added.
- Expected: brief AC-5/OWN list is `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/{bench,main}.rs`, `windows/scripts/**`, `windows/mutants.toml`, `.swarm/units/KU-win-010/build/**` - the workspace lockfile is not listed.
- Actual: the lockfile is modified (mechanical consequence of the `serde_json` dev-dependency). No functional impact; the build report lists it explicitly.
- Disposition: accept as a documented mechanical exception, or add `windows/Cargo.lock` to OWN. Not a code defect.

### F-RR-002 - S4 - high confidence - `.swarm/program.md` changed outside OWN scope

- Evidence: `git diff .swarm/program.md` records `KU-win-009 ... accepted (5c1df3c)` and adds `KU-win-010 ... in progress`. The build report does not mention this file.
- Expected: only OWN paths modified (AC-5).
- Actual: swarm bookkeeping file modified; no code impact.
- Disposition: if this was written by the orchestrator rather than the builder, it is fine; it is flagged only because AC-5 is literal.

### F-RR-003 - S4 - high confidence - the build report overstates what the differential corpus pins

- Evidence: the build report says "The differential corpus now pins all three shapes (`quote_lazy_setext_after_lazy`, `list_deep_marker_is_text`, `list_deep_marker_after_blank_is_code`)". Running `cargo test --test block_differential` in a scratch copy of the workspace with the **HEAD** sources and the **new** corpus fails with exactly two extra divergences: `("list_deep_marker_is_text", 4, None, Some(List))` and `("list_deep_marker_after_blank_is_code", 4, Some(Code), Some(List))`. `quote_lazy_setext_after_lazy` produces the same per-line roles at HEAD and does not pin anything, because the differential test only records the outermost role that starts on each line and the block range is unchanged.
- Expected: all three shapes fail at HEAD under the differential oracle.
- Actual: two of three do. The setext-lazy shape is still covered by the spec-conformance lane (CommonMark example 93 failed at HEAD, see below), so this is a documentation accuracy issue only, not a coverage hole.

## A/B comparison of block output

Method: a scratch copy of the `windows` workspace with an `ab_dump` example that prints every block (`kind`, byte range) and every decoration piece for carets `None`, block start, midpoint and block end. Two binaries were built from the same tree, one with the three `src` files at HEAD and one with the working-tree files, and both were run over 1,380 documents: `test-fixtures/stress-test.md`, all 57 entries of the differential corpus, and all 1,322 spec examples. Outputs: `.swarm/scratch/KU-win-010/{out-head,out-new}.txt`; classifier: `classify_changes.py`.

**9 of 1,380 documents changed; the fixture is byte-identical.**

| Document | HEAD | Working tree | Correctness |
|---|---|---|---|
| CM 93 / GFM 63 (`> foo\nbar\n===`) | paragraph + `HiddenBlock SetextUnderline 10..14` | paragraph, `===` visible text `2..14` | Correct. Spec 93 renders `<p>foo\nbar\n===</p>`; pulldown emits `Text("===") 10..13`. A setext underline cannot be a lazy continuation. |
| CM 312 / GFM 292 (`- a\n - b\n  - c\n   - d\n    - e`) | 5 blocks; `- e` is a 5th item; marker `26..28` hidden | 4 blocks; item `d` spans `15..30`; `- e` is text | Correct. Spec 312 renders `<li>d\n- e</li>`; the marker is not syntax. |
| CM 313 / GFM 293 (`1. a\n\n  2. b\n\n    3. c`) | block 2 `OrderedList 14..23`, `3. ` hidden as list marker | block 2 `IndentedCode 14..23`, `3. ` visible text | Correct. Spec 313 renders `<pre><code>3. c</code></pre>`. |
| differential `quote_lazy_setext` (`> foo\n===`) | `SetextUnderline 6..10` hidden | text `2..10` | Correct. Same lazy-underline rule; pulldown emits `Text("===") 6..9`. |
| differential `list_lazy_setext` (`- a\n===`) | `SetextUnderline 4..8` hidden | text `2..8` | Correct. pulldown emits `Text("===") 4..7`. |
| differential `quote_lazy_setext_after_lazy` (new entry, spec 93 shape) | `SetextUnderline 10..14` hidden | text `2..14` | Correct. |

No other document changed (no block kind, range or decoration difference). Classifying the changes: 3 are spec examples x 2 corpora and 3 are differential-corpus twins of the same shapes. All 9 are un-hiding of bytes the independent pulldown oracle calls visible text; none hides more than before. No changed shape is incorrect per CommonMark.

Cross-check of the decoration mirror fix: with the new `block_index.rs` but the HEAD `decoration.rs`, the spec lane still fails on CM 312 / GFM 292 (`hidden piece 26..28 covers '-' which pulldown emits as visible text`). So the `container_prefix_claims` change is required, not cosmetic.

## Gate verification

| Check | Result |
|---|---|
| `cargo build --release` | pass (`Finished release profile`) |
| `cargo test --workspace` | pass: kern-bench 54 + 7, kern-core lib 123, block_decoration 23, block_differential 1, decoration 7, fixture_block_index 1, fixture_line_perf 1, incremental_blocks 12, inline_spans 3, randomized_buffer 3, reference_links 15, spec_conformance 2 passed / 1 ignored. Identical to the report. |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo fmt --all -- --check` | pass |
| Spec lane stats (`--nocapture`) | exactly the report's numbers: 1,322 examples, 2,032 blocks, 8,128 caret runs, 2,859 hidden inline bytes, 5,989 hidden block bytes, 165 definition spans, 44 widgets |
| Spec lane at HEAD | fails with exactly 6 violations: CM/GFM examples 93, 312, 313 (`hidden piece ... which pulldown-cmark emits as visible text`) - the report's claim reproduced |
| Golden subset | 47 entries (29 CM + 18 GFM), `>= 40` asserted; regenerating in a scratch copy with the documented command produces a byte-identical file |
| Differential oracle | passes; at HEAD fails only on the two list entries (F-RR-003) |
| Public API | no `pub` item touched: `git diff` of `src/` contains no changed line with `pub`; the hunks are in `Scanner::process`, the private `container_prefix_claims`, and `mod tests` |
| Test inventory | no test removed or weakened: diff of test code is addition-only. `#[test]` counts at HEAD vs now: `cache.rs` 6 -> 7 (the new accessor test), new `spec_conformance.rs` 3; every other file unchanged. No assertion was deleted. |
| Invariants | inline, decoration, reference, cache and incremental test binaries all pass (see the workspace run above) |
| Harness | `windows/crates/kern-bench` has no changes (`git status` clean there); the bench/report schema is untouched |
| Cargo.lock | only `+ "serde_json"` in kern-core's dependency list; `serde_json 1.0.157` was already locked via kern-bench at HEAD |
| Mutation gate | `cargo mutants --list --config mutants.toml` validates: 580 mutants = cache 18 + decoration 344 + inline 218, matching the report. The recorded 94.4% run was not re-executed (in-place mutation would modify the tree); the `mutants.sh` script is executable and its config/counts are consistent |

## Notes

- The setext-lazy fix also changed two pre-existing differential entries (`quote_lazy_setext`, `list_lazy_setext`) that no test pins; they are now correct per the pulldown oracle (previously `===` was hidden as an underline). This is an improvement, not a regression, but it is invisible to the differential test.
- The one missed mutant (`decoration.rs:806` field deletion in `subtract_widgets`) is recorded honestly in the report rather than suppressed.
- All changed shapes are un-hiding changes; no document lost a line or gained a spurious hidden range.

## Verdict

**pass-with-findings.** No regression: the fixture is byte-identical, all 1,322 spec examples and 57 differential entries produce correct output after the fix, all pre-existing tests are present and pass, the public API is untouched, and the only changed behavior is exactly the three shapes the spec lane exposed (plus their corpus twins), all correct per CommonMark/pulldown. The findings are S4: two out-of-scope bookkeeping/lockfile edits and one overstated sentence in the build report.
