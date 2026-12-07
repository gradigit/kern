# Adversarial review - KU-win-004 (block index + incremental Markdown reparser)

| | |
|---|---|
| Unit | KU-win-004 |
| Reviewer | adversarial subagent |
| Date | 2026-12-07 |
| Repo / commit | `~/Projects/kern` at `32450f7a30cc949388820853789b484b834f4f56` (worktree also has uncommitted unit files) |
| Reviewed code | `windows/crates/kern-core/src/block_index.rs`, sha256 `7fcda22b90d93d8ec9de43c8e35fafb1cc21acca2b31322ae41d07f14dbd6059` |
| Invariant test | `windows/crates/kern-core/tests/incremental_blocks.rs`, sha256 `424db906ac2726a16e53f2892f800be7f5bf5f4b6c0edf418ebdafd043157681` |
| Verdict | **fail** |

**Severity scale used here.** S1 = breaks the unit's core invariant `incremental == full`
with ordinary Markdown and a single edit. S2 = wrong result but limited to a
construct the unit declares unsupported. S3 = performance/robustness, not
correctness. S4 = test or coverage gap.

**Method.** Read the module and the tests, then drove the public API
(`BlockIndex::new` / `apply_edit` / `blocks` / `block_containers`) from a scratch
harness in `/tmp/opencode/kern-fuzz` (path dependency on the repo crate; no repo
files touched). The harness compares, after every edit, kinds, ranges, container
stacks, buffer text, id uniqueness and non-overlap against a fresh
`BlockIndex::new` (the same oracle as `incremental_blocks.rs`), over generated
Markdown documents and edits. To attribute failures, a scratch copy of
`kern-core` (`/tmp/opencode/kern-core-lab`) was built with one mechanism
disable-able at a time: forcing the backward expansion to the document start, or
forcing the scan to run to EOF. `cargo test -p kern-core` on the unmodified repo
still passes, so none of this is covered by the existing suite.

## Findings

### F-AR-001 - Convergence predicate is not a state equivalence (S1, confidence high)

**Location.** `block_index.rs:191-209` (stop closure, especially 205-207),
metadata produced at `381-402`, design claim at `18-26` and `288-292`.

**Mechanism.** After an edit the scanner stops as soon as the **new** line-boundary
container stack equals `containers[index]` for an old block starting at the
delta-adjusted offset. Two things are missing:

1. `ScanState` has both `containers` and `leaf` (`289-292`), but only
   `containers` is compared. The old block start can have an open paragraph
   (`leaf = Paragraph`) that the new boundary does not, and that changes how the
   following lines parse.
2. `containers[index]` is snapshotted by `start_block` (`391-402`) *after* the
   block's first line was processed. If that line pushed or updated a container
   (`575-615`), the recorded stack is the post-line stack, not the stack at the
   line boundary where convergence is checked.

The old parse is therefore not "deterministic from there on" as claimed at
`20-26`: the new parse can be in a different state with the same container
stack, and the old suffix is reused anyway.

**Repro A - open paragraph at the old block start (table promotion).**
`promote_paragraph_to_table` (`713-732`) calls `start_block` for the table's
header line while the paragraph leaf is still open.

```rust
let mut index = BlockIndex::new("- a\n|\n-|\n");
index.apply_edit(2..3, "\n");            // -> "- \n\n|\n-|\n"
let fresh = BlockIndex::new("- \n\n|\n-|\n");
```

* Expected (fresh): `[UnorderedList 0..3 [List]], [Table 4..9 []]`
* Actual (incremental): `[UnorderedList 0..3 [List]], [UnorderedList 4..9 [List]]`

The edit's blank line closes the paragraph, so the new boundary has the same
list container and no leaf; it converges and reuses the old table block. First
hit by random seed 6 (unrelated document, same signature at seed 1460).

**Repro B - open paragraph at the old block start (lazy paragraph then HTML).**

```rust
let mut index = BlockIndex::new("para\n- [x] done\n-x\n\t<div>a\rb\n");
index.apply_edit(18..18, "````\n");
// -> "para\n- [x] done\n-x````\n\n\t<div>a\rb\n"
```

* Expected (fresh) block 2: `HtmlBlock 24..34 []`
* Actual (incremental) block 2: `TaskList 24..34 [List { task: true }]`

In the old parse, the line `\t<div>...` started an HTML block (`638-648`) while a
lazily continued paragraph was open, and the block was recorded with the list
container. After the edit the blank line closes the paragraph; the new boundary
has the same list stack and no leaf, so it converges.

**Repro C - container pushed on the block-start line.**

```rust
let mut index = BlockIndex::new("#\n>\nb\n");
index.apply_edit(0..0, ">");             // -> ">#\n>\nb\n"
```

* Expected (fresh): `[BlockQuote 0..3 [Quote]], [Paragraph 5..7 []]`
* Actual (incremental): `[BlockQuote 0..3 [Quote]], [BlockQuote 3..7 [Quote]]`

Old block 1 started on `>` with containers `[Quote]` recorded after the quote was
pushed on that line; at the line boundary the old stack was empty. The new parse
already has `[Quote]` from line 0, so it matches the recorded post-line stack and
converges. It then reuses the old suffix, in which `>` started a paragraph after
the push, whereas a fresh parse treats `>` inside the open quote as a blank line
(`561-571`) and does not start a block there.

**Isolation.** With the safe-boundary shortcut disabled, 5000 seeds x 150 edits
gave 7 failing seeds, all of this shape. With convergence disabled instead, none
of these appear. With both disabled, 800 seeds x 100 edits pass.

**Fix.** Make convergence compare the full old line-boundary state. Record per
block, at the top of `process`, the containers *before* the line, the leaf, and
the paragraph bookkeeping, and require equality in the stop predicate. A cheap
conservative alternative is a `started_clean` flag (no leaf open and no container
pushed/updated while processing the block's first line) and to refuse
convergence at blocks that are not clean; also compare `leaf`, not just
`containers`.

### F-AR-002 - "Safe boundary" backward expansion is unsound (S1, confidence high)

**Location.** `is_safe_boundary` (`138-148`) and its rationale (`164-169`).

**Mechanism.** The code assumes a block start with an empty container stack right
after a blank line cannot be affected by edits at or after it, because "the blank
line ends paragraphs, tables, lists and quotes". That is false: a blank line
inside a list keeps the list container open (`451-455` matches a blank line
without closing the list), and a blank line does not end indented code
(`527-548` continues the block if the next line is indented). The index records
no state for the blank line, so the check cannot see either.

**Repro A - list re-engagement.**

```rust
let mut index = BlockIndex::new("-\n\n x\n");
index.apply_edit(3..3, " ");             // -> "-\n\n  x\n"
```

* Expected (fresh) block 1: `UnorderedList 3..7 [List(ci=2, mi=0)]`
* Actual (incremental) block 1: `Paragraph 3..7 []`

The index resumes at line 2 with an empty stack instead of the list still open
above the blank line. Found by seed 399 with convergence disabled (seed 649 is
the same mechanism).

**Repro B - indented code continuation.**

```rust
let mut index = BlockIndex::new("    code\n\ntext\n");
index.apply_edit(10..10, "    ");        // -> "    code\n\n    text\n"
```

* Expected (fresh): `[IndentedCode 0..19 []]` (one block across the blank line)
* Actual (incremental): `[IndentedCode 0..9 []], [IndentedCode 10..19 []]`

Here the preceding block's container stack *is* empty, so the list-oriented fix
alone is not enough: indented code can also re-absorb the edited line across the
blank line.

**Fix.** Only take the shortcut when the state at the blank line is known to be
top-level and non-continuing. At minimum require the previous block's container
stack to be empty **and** the previous block not to be `IndentedCode`; more
robustly, record the line-boundary state at block starts and treat a start as
safe only when the preceding blank line was at top level with no re-engageable
construct (list, indented code, HTML types 1-5). Otherwise expand one block
further back.

### F-AR-003 - Incremental reparse degenerates to a full reparse for lists without blank lines (S3, confidence high, matches the report's known limitation)

**Location.** Backward expansion (`170-185`) and forward scan to convergence
(`191-209`).

**Evidence (release, scratch binary).** Document `"- item\n"` repeated N times,
edit in the last item:

| N | chars / blocks | `apply_edit` | full rebuild | ratio |
|---|---|---|---|---|
| 10,000 | 70,000 / 10,000 | 6.53 ms | 6.15 ms | 1.06x |
| 100,000 | 700,000 / 100,000 | 64.06 ms | 62.89 ms | 1.02x |

Every block start has non-empty containers, so the expansion walks to block 0
and the scan runs to EOF: O(document) per keystroke, quadratic over a typing
session. This is disclosed in `build/report.md` ("worst case the whole
document"), but the ~100x benchmark figure is specific to the fixture's
blank-line-separated structure and should always be quoted next to this ~1x
case. Not a correctness defect.

## What held up

- The existing suite passes: `cargo test -p kern-core` (11 `incremental_blocks`,
  3 `randomized_buffer`, fixture test, unit tests). The failures above are not
  covered by it.
- The randomized invariant oracle is good: it compares kinds, ranges **and**
  container stacks, plus buffer text, unique ids and non-overlap
  (`incremental_blocks.rs:22-77`).
- The explicit scenarios (empty document, start/middle/end edits, multi-block
  edits, fence open/close, setext promotion/demotion, table start/end, list
  nesting, blockquote nesting, CRLF documents) all pass.
- CRLF, lone `\r`, unicode and NUL never produced a divergence distinct from
  F-AR-001/F-AR-002 in the fuzzing (the alphabet includes all of them).
- Inverted, out-of-range and `usize::MAX` edit ranges do not panic and agree
  with the clamped-shadow semantics (fixed cases plus 2000 random weird-range
  seeds).
- No-op edits at every position of 300 random documents preserve both structure
  and block ids; no duplicate block id was observed in any sequence.
- Suffix splicing with a valid convergence point held up: no overlap, range
  underflow or lost block appeared in runs where convergence was sound. With
  both shortcuts disabled, 800 seeds x 100 edits pass, which attributes every
  observed failure to one of the two mechanisms above rather than to the
  scanner or the splice.
- Coverage caveat (not a defect): `tests/fixture_block_index.rs:28-34`
  normalizes to `(kind, range)` only, dropping container stacks, so the
  fixture-scale check cannot see a container-only divergence; the container
  oracle exists only in the small randomized test. No container-only divergence
  was observed here.

## Verdict

**fail** - two independent S1 defects break the core invariant with one
ordinary edit on short documents: the convergence predicate in F-AR-001 and the
safe-boundary expansion in F-AR-002. The randomized invariant test is a sound
oracle but does not reach these cases; the five repros above should become
explicit regression tests, and the convergence check should be based on the full
line-boundary state rather than on a post-line container snapshot.
