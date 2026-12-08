# KU-win-009 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 (S3/major)** Leaf markers after 1-3 leading spaces or a tab are never claimed: indented ATX `#` (opening and closing), setext underline, fence opening line (both fences lost). Fix: strip indentation exactly as the block scanner does before matching in `atx_heading_claims` / setext / `fence_claims`. Add tests for `  # h`, `title\n  ===`, `  ```\ncode\n  ``` `.
- **F-AR-003 (S2)** A `ReferenceDefinition` block is hidden wholesale even when the line is not a definition (`[TODO]: fix this later` disappears). Fix: hide only the actual definition spans (`DefinitionMap::spans()`), and make `is_reference_definition` respect the CommonMark rule that nothing non-whitespace may follow the destination/title. Add the `[TODO]` repro as a test.
- **F-TR-002 (major perf)** `block_claims` scans every earlier definition per block with rope conversions: 4.8 s for 2,000 definitions / 4,000 blocks. Fix: use the position-sorted `DefinitionMap::spans()` with binary search over the block's byte range; no per-definition rope work.
- **F-TR-003 (major)** `make_disjoint` re-sorts/merges `taken` per claim: 38 ms for a 1,000-row table. Fix: sort claims once and sweep, or use an ordered interval structure; add a scaling test.
- **F-AR-004 (S3)** Tab columns: `\t[a]: /u` is hidden while pulldown renders indented code; `\t# h` is a heading the decoration misses. Fix tab-aware indentation consistently with the block scanner, or refuse to hide definitions whose line starts with a tab. Add tests.
- **F-TR (task box)** Ordered task items miss a `TaskBox`, and the box has no state. Fix the scanner contract and use `TaskBox { checked: bool }`. Add tests for ordered/unordered, checked/unchecked.
- **F-AR-005 (S4)** Multi-line definition hiding swallows continuation-line `> ` markers that then never reveal. Fix follows from hiding only definition spans; add a test.
- **F-TR (minor)** Duplicated container matching and the unreachable `TablePipe` role: clean up or document with a reason.
- **F-AR-006 (S4)** Strengthen the property test with the unexercised counterexamples (multi-line code span across a quote marker, lazy continuation, fence in list).

## Deferred
- **F-AR-002 / F-TR (table code-span lexer)** Table pipe styling after escaped/unclosed backticks: cosmetic, defer to a table model unit.
- **F-TR (test gaps)** Under-hiding assertion, CRLF/container-definition shapes: add if cheap, else document.
- Decoration cache, display map, conformance/mutation gate: next units per the brainstorm.

## Rejected
- None.
