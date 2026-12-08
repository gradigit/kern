# KU-win-010 refinement ideas - spec conformance lane + mutation gate

Advisory brainstorm for the conformance/mutation unit. Nothing here is
committed scope. Each section states the gap, the measured facts, the options
and a recommendation; tags mean **Recommend** (do this), **Option** (viable,
decide later), **Reject** (do not do this), **Open** (needs evidence or a
product decision).

What KU-win-010 landed: `tests/spec_conformance.rs` over both pinned corpora
(1322 examples, 2032 blocks, 8128 caret runs, 0.47 s debug), 47 curated golden
examples, `windows/mutants.toml` scoped to `inline.rs`/`cache.rs`/
`decoration.rs` (580 mutants) and `windows/scripts/mutants.sh`. One bounded
mutation run was recorded: `cache.rs`, 17/18 viable caught, the surviving
`Claim` field mutant named in the build report.

## 0. What must not regress

1. **Corpus counts are pinned** (`652 + 670`): a corpus swap must be deliberate.
2. **Every block tiles exactly** for every sampled caret, and hidden bytes are
   never pulldown text.
3. **Definitions never become visible**, for any caret.
4. **Golden regeneration stays manual** (`#[ignore]`), never in an ordinary run.
5. **Mutation runs are bounded, restorable and documented**: in-place runs must
   not lose uncommitted work, and a survivor is either a test gap or a written
   equivalence argument - never silently excluded.
6. **The lane stays cheap enough to run inside mutation testing**: the spec test
   runs once per mutant when it is in the fast test set, so a 10x slowdown is
   paid 344 times in a decoration run.

## 1. Mutation strategy

### 1.1 Cost model (measured, not guessed)

Mutation scope: **580 mutants** - `decoration.rs` 344, `inline.rs` 218,
`cache.rs` 18. The recorded baseline takes **~14 s of tests per mutant** (plus
incremental build). Full scope serially is therefore **~2.3-2.5 h**.

Where the 14 s goes (from the baseline log of the recorded run):

| Test binary | Time | Exercised by a mutant in... |
|---|---:|---|
| `kern-core` lib | 0.07 s | all three files |
| `block_decoration` | 1.42 s | decoration, inline |
| `block_differential` | 0.01 s | block index only |
| `decoration` | 4.31 s | decoration, inline |
| `fixture_block_index` | 4.83 s | block index only |
| `fixture_line_perf` | 0.03 s | block index only |
| `incremental_blocks` | 2.29 s | block index only |
| `inline_spans` | 0.28 s | inline |
| `randomized_buffer` | 0.15 s | buffer only |
| `reference_links` | 0.35 s | inline, definitions |
| `spec_conformance` | 0.46 s | decoration, inline, block index |

The two biggest binaries (`fixture_block_index`, `incremental_blocks`) plus
`block_differential` do not observe the three scoped files at all. That is the
main lever below.

### 1.2 Per-file test selection: 2-20x cheaper per mutant

**Recommend.** Map the file argument to the test binaries that can observe it
and pass them through `--cargo-test-arg`:

| File | `cargo test` targets | Per-mutant tests | Whole file (serial) |
|---|---|---:|---:|
| `cache.rs` | `--lib` | ~0.1 s | < 1 min |
| `decoration.rs` | `--lib --test block_decoration --test decoration --test spec_conformance` | ~6.3 s | ~40 min |
| `inline.rs` | `--lib --test block_decoration --test decoration --test inline_spans --test reference_links --test spec_conformance` | ~6.9 s | ~27 min |

The `inline.rs` set is deliberately wider: reference resolution and inline
spans are also inline behavior. `fixture_block_index`, `incremental_blocks`,
`randomized_buffer` and `block_differential` stay out of every per-mutant run.

**Two-phase policy (Recommend).** A narrowed test set can turn a real catch
into a false survivor. Re-run every survivor once with the full suite before
recording it as missed. That keeps the fast pass honest without paying the full
suite for catches.

**Verify once**: that `--cargo-test-arg` accepts repeated occurrences
(`--cargo-test-arg --test --cargo-test-arg decoration`). If not, fall back to a
wrapper test script that forwards its arguments.

### 1.3 Parallelism: in-place is serial by construction

`--in-place` is incompatible with `--jobs`, so one tree tests one mutant at a
time. Two ways out:

- **Worktree sharding (Recommend).** `git worktree add` one tree per shard under
  `.swarm/scratch/KU-win-010/mutants/wt-N`, run shard `k/N` in each with
  `--in-place`, then remove the worktrees. Each shard sees the real
  `test-fixtures/` and cannot corrupt another shard's source. With the fast sets
  above, 8 shards of `decoration.rs` are ~5-6 min wall instead of ~40 min.
- **Copy mode + `--jobs` (Option).** Five tests read repo-level fixtures by
  relative path (`test-fixtures/native-editor-benchmark.md`), which a copied
  build tree does not contain. Resolve fixtures through an env var
  (`KERN_REPO_ROOT`) with an ancestor-search fallback, export it from the
  script, then `MUTANTS_IN_PLACE=0` + `--jobs` works. This is also the cleanest
  long-term fix for running the suite outside the checkout.

**Reject**: concurrent in-place runs in one tree.

### 1.4 Sharding policy

- Shard by file first (already), then `--shard k/N`.
- Use `--sharding round-robin` rather than the default `slice`: mutants in one
  function have similar cost, and slice shards can be badly unbalanced.
- For a quick high-value pass, shard by function instead of index:
  `--re 'in (overlay|make_disjoint|segments|subtract|emit_claim)'`. `segments`
  alone has 32 mutants and is the trickiest partition logic in the file.
- **Stable output directories per (file, shard)** (`out/<file>-<k>_<N>/`) plus
  `--iterate` on reruns: after the first pass only survivors and new mutants
  are tested. Today every run rotates the same `out/`, so `--iterate` can never
  work across invocations.

Highest mutant counts per function (from `--list`): `escape_ranges` 34,
`segments` 32, `table_claims` 29, `block_claims` 28, `container_prefix_claims`
25, `overlay` 21, `atx_heading_claims` 20, `code_content` 18.

### 1.5 In-diff runs (PR gate)

**Recommend** a script mode:

```bash
git diff -U0 -- windows/crates/kern-core windows/mutants.toml > /tmp/opencode/pr.diff
./scripts/mutants.sh --in-diff /tmp/opencode/pr.diff
```

`--in-diff` mutates only changed lines, so a typical PR is a handful of mutants
and can afford the full test suite. Gate policy: zero missed, or every survivor
explained in the PR. Nightly owns the full per-file runs. Keep the diff file
outside the tree (it would otherwise show up as a dirty file in the preflight).

### 1.6 Score tracking over time

**Recommend** a written baseline plus a summary line, not a dashboard:

- Committed `windows/mutants-baseline.txt`: one line per accepted survivor,
  `mutant name | reason | condition under which it stops being equivalent`.
  `mutants.sh --gate` fails when `missed.txt` contains an entry not in the
  baseline. This is the ratchet: scores cannot silently drop, and a survivor
  cannot be forgotten.
- One history line per run (append to a TSV under `.swarm/scratch` or a
  committed `windows/mutants-history.tsv`):
  `date rev file shard caught missed timeout unviable score`.
  Parse `outcomes.json`/`missed.txt`, not the human log.
- Track `unviable` and `timeout` separately: a jump in either is a toolchain or
  timeout problem, not a score change.
- Do not compare scores across different test selections without recording
  which selection was used; the fast set and full suite are different
  measurements.

### 1.7 Which modules deserve full runs

| Module | Run | Why |
|---|---|---|
| `decoration.rs` | **Full** | Output authority; 344 mutants; every renderer depends on it. |
| `inline.rs` | **Full**, tree-building half first | 218 mutants; the tree is the input to decoration. Prioritize `fold_parse`/`fold_frames`/`build_parse`/`own_regions`/`escape_ranges`/`code_content`/`link_target`/`merge_ranges`. |
| `cache.rs` | **Full**, cheap | 18 mutants, ~1 min with `--lib`. |
| `block_index.rs` | Next unit | Not in this unit's scope, but the most central module: incremental convergence, container matching, definitions. Highest-value mutation target after decoration. |
| `definitions.rs` | Later | Label normalization/resolution; reference-links tests observe it. |
| `kern-bench` | **Reject** | No assertions; `test_package = ["kern-core"]` already excludes it. |

### 1.8 Killing the remaining misses

**The recorded miss**:
`decoration.rs:806:17: delete field range from struct Claim expression in subtract_widgets`.

Why it survives: the only claims that overlap an image widget today are
`TablePipe` claims (e.g. a `|` in an image alt/destination inside a table row),
and `emit_claim` keeps the widget's own kind for `TablePipe`. Replacing the
subtracted range with the original claim range is therefore unobservable
through the public API.

- **Recommend**: a direct unit test in `decoration.rs`'s existing `mod tests`
  (the helper is private but the test module is a child): a claim `0..10` and a
  widget `3..5` must produce claims `[0..3, 5..10]`; a claim fully inside the
  widget must produce none; a claim ending inside must be clipped. This kills
  the mutant and pins the contract for future widget kinds.
- **Option**: declare it equivalent in the baseline with the argument above
  and the condition that would break it (any non-pipe claim overlapping a
  widget). Weaker: the equivalence is accidental, not an invariant.

**Predicted survivor clusters** (from the function list, worth targeted tests
before the next full run):

| Where | Boundary worth pinning |
|---|---|
| `merge_ranges` | adjacent ranges (`<=` vs `<`), containment, unsorted input |
| `subtract` | blocker before/after the range, blocker crossing the end, cursor clamp |
| `make_disjoint` | end-before-start at equal position, priority ties, empty input |
| `segments` | child-vs-content precedence, escape with empty content, clip at both ends |
| `overlay` | claim index increments, claim starting before the piece, claim spanning pieces |
| `definition_line_range` | only-whitespace tail, CR, span at line end |
| `table_claims` | open/close backtick run lengths, escaped pipe parity |
| `emit_claim` | dim branch losing underlying style, code-span pipe |
| `push_*` | merge policy (adjacent same-kind pieces) |

One focused test per cluster beats one per mutant: cargo-mutants counts the
mutant, not the test. For `inline.rs`, exact-tree assertions (`nodes`, `content`,
`links`) catch the structural mutants the span fuzz misses.

## 2. Conformance expansion

### 2.1 Caret sampling

Today: `None`, block start, block end and the block midpoint - 4 per block.
That never guarantees a caret inside every inline construct.

- **Recommend**: add every inline node's start and end (deduped per block).
  849 nodes across the corpora, so the lane grows by ~1-1.7k caret runs
  (~0.1 s) and every construct is revealed at least once.
- **Option (cheap, strong)**: exhaustive char-boundary carets. The whole corpus
  is only 30,787 bytes (max example 176 bytes), so ~32k caret runs is ~2 s
  extrapolated from the measured 0.47 s / 8128 runs - affordable as an opt-in
  mode (`KERN_SPEC_EXHAUSTIVE=1` or an `#[ignore]` test) and maybe in the
  default lane if 2 s stays acceptable inside mutation runs.
- Keep the default lane at the sampled set: it runs once per mutant.

### 2.2 Oracle strengthening (differential against pulldown text events)

- **Recommend**: port the second direction from `tests/decoration.rs`
  (`assert_against_pulldown_mask`): a `Text` byte inside an inline node must be
  pulldown text. The spec lane currently only asserts hidden => not text, and
  the build report itself lists the one-directional oracle as a limitation.
  Widget bytes stay exempt. This is the check that catches a construct being
  over-hidden without being under-hidden.
- **Recommend (medium)**: run the `block_differential` projection over the spec
  corpus. First pass as a report (histogram of role-pair divergences per
  section), then freeze an allowlist keyed by `(corpus, section, expected,
  actual)`. The self-comparison of the incremental invariant cannot see a
  scanner bug that is stable under reparse; the spec corpus is the external
  oracle that can.
- **Option**: a structural inline differential (pulldown tag stack projected
  to kind+range vs `InlineParse.nodes`). Harder because kern's nodes carry
  `content` and resolved reference targets; keep it `Open`.

### 2.3 Section-level breakdown

**Recommend**: aggregate `Stats` per `(corpus, section)` and print it with
`--nocapture`. Example numbers shift between corpus versions and markdown
edits; a section name is stable and locates a regression immediately. Also
assert that every section of both corpora was seen, so a corpus file change
cannot silently drop one.

### 2.4 Golden breadth

Current: 47 entries covering 33 `(corpus, section)` pairs. Missing CommonMark
sections: Precedence, Images, Paragraphs, Blank lines, Inlines, Textual content.
Missing GFM sections include 17, among them Disallowed Raw HTML (extension).

- **Recommend**: make breadth a property, not curation. Assert:
  1. every CommonMark section is represented at least once across both
     corpora (Images counts via the GFM entry);
  2. every GFM-only extension section (Tables, Strikethrough, Autolinks
     extension, Disallowed Raw HTML) has a GFM entry.
  That is ~6 new entries now, and the assertion keeps future corpus updates
  honest. The strict per-corpus-per-section variant (~65-70 entries) is an
  **Option**.
- **Recommend**: role/kind coverage. Every `BlockMarkerRole` variant
  (including checked and unchecked `TaskBox`), every `InlineKind`, and every
  `WidgetKind` must appear in at least one golden entry; the test lists what is
  missing. This is the mechanistic version of "spec examples for
  decoration-specific behavior" and prevents a new role from shipping with
  property-only coverage.
- **Recommend**: reveal goldens. Properties check reveal invariants but do not
  pin exact output under reveal. Extend the schema with an optional
  `"caret": n` (same example may appear several times with different carets,
  include the caret in the duplicate key) and curate one caret per role/kind.
  Optionally a separate `spec_reveal_golden.jsonl` to keep the no-caret file
  readable.
- **Open**: `marker_of` and widget `node` are arena indices and renumber on any
  parse change (KU-win-009 ideas 4.3 already recommends not serializing them).
  Either add an index-free projection (kind, range, styles, role name,
  destination/alt) as the primary comparison and keep indices as a secondary
  assertion, or document that a renumbering diff must be reviewed as noise-free
  regeneration.

### 2.5 Decoration-specific spec examples

- **Recommend**: auto-derive the per-role/kind golden candidates: for each role
  and kind, the first corpus example that produces it. Store the selector in
  the golden record (e.g. `"reason": "task_box_checked"`) so the file is
  explainable without rerunning the selection.
- Favor examples where the construct sits inside a container (quote/list), so
  prefix claims and leaf claims interact - the shapes where KU-win-009 found
  its bugs.

### 2.6 Edge documents beyond the corpora

The corpora are LF and mostly ASCII. **Recommend** appending a small fixed
document list to the same property loop: CRLF, lone `\r`, no trailing newline,
BOM, astral characters (surrogate pairs), a definition-only document, a
document that is only a container prefix, tabs at every indent, and an empty
document. These cost milliseconds and cover exactly the byte/char/line classes
that the spec corpus never exercises.

### 2.7 Performance budget

Measured: 0.47 s debug for 1322 examples / 2032 blocks / 8128 caret runs.

- **Recommend**: default lane <= 1 s (node carets fit), exhaustive mode <= 5 s
  (nightly). Record both numbers in the report.
- **Reject**: a timing assertion in the test - CI noise makes it flaky. If it
  must be enforced, add a `spec_decorate_ms` metric to `kern-bench` with a
  baseline, not a `assert!(elapsed < ...)`.
- Keep in mind that every 0.5 s added here costs ~3 min per full decoration
  mutation run (344 mutants).

### 2.8 Failure reporting

- `catch_unwind` currently discards the payload and the default hook prints a
  backtrace to stderr: capture the payload message into the failure line and
  temporarily install a no-op hook during the run, then restore it.
- `reveal_error` indexes `parse.nodes[*marker_of]`: use `get` and report a
  clean failure instead of panicking when a marker index is wrong (a panic is
  caught, but it loses the example's other diagnostics).
- Pin each corpus count separately instead of `652 + 670`: a swap (650/672)
  passes the sum.

### 2.9 Shared test support

`pulldown_visible_ranges`/`document_text_mask` are now duplicated in
`tests/decoration.rs` and `tests/spec_conformance.rs`. **Recommend** moving
them (and the fixture-path resolver) to `tests/support/mod.rs` so the two
oracles cannot drift - KU-win-009 ideas 4.2 already proposed this.

## 3. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework.

| Unit | Impact | Effort | Risk | Impact/(Effort+Risk) | Rank |
|---|---:|---:|---:|---:|---:|
| Viewport display map + UTF-16 | 5 | 3 | 3 | 0.83 | 1 |
| Inline cache stores `InlineParse` (+ wire into decoration) | 3 | 1 | 1 | 1.50 | 2 |
| Decoration cache | 3 | 3 | 3 | 0.50 | 3 |
| Windows shell prototype | 4 | 5 | 4 | 0.44 | 4 |

Rank 1 is strategic, not raw-ratio: the display map is the only contract the
parallel layout lane cannot start without. The `InlineParse` cache has the best
raw ratio and is a prerequisite for measuring anything about decoration cost.
The decoration cache is a guess until measured. The shell prototype has the
worst ratio and cannot be run or validated on this Linux host - it depends on
the display map and needs a Windows machine before it is more than code that
compiles.

### Recommended next 2

1. **Viewport display map + UTF-16.** Pure `kern_core::display`:
   source<->display with `Before`/`After` affinity, hidden runs as zero units,
   widgets as one placeholder, line ranges in UTF-16, round-trip property over
   every piece boundary plus astral characters. It freezes the entry kinds be-
   fore the cache and widget units add more. Design sketch: KU-win-009 ideas 3.
   If the parallel lane already owns it, this lane should not duplicate it.
2. **Inline cache stores `InlineParse` and decoration consumes it.** Change the
   cached value to `{ tree: Arc<InlineParse>, spans: Arc<[InlineSpan]> }` under
   the existing key (no API break for span callers), then add a
   `decorate_block` entry point that takes the cached parse. Today
   `decorate_block` calls `parse_inline_tree` directly and ignores
   `InlineCache` entirely, so the cache is bench-only and decoration re-parses
   on every caret. This is the cheapest unit that makes the decoration cache
   measurable and removes duplicate parsing from the conformance lane.

Runner-up: **decoration cache only after `decorate_block_ms` exists**. If the
bench shows a viewport decorate+reveal well under ~1 ms, skip it (KU-win-008/009
rule) and go to the shell.

## 4. Quick wins in the current test/script code

Ordered by payoff/effort within each file.

| # | Where | Change | Why |
|---|---|---|---|
| 1 | `scripts/mutants.sh` | Preflight `git status --porcelain -- windows`: refuse (or warn loudly) on a dirty tree in in-place mode | In-place mutates the source; a user edit is one interrupted run away from being lost |
| 2 | `scripts/mutants.sh` | Stable output dir per `file` + shard, and `--iterate` on rerun | Only survivors are retested; today every run starts from zero |
| 3 | `scripts/mutants.sh` | Per-file test selection (section 1.2) | ~2x on decoration/inline, ~100x on cache |
| 4 | `scripts/mutants.sh` | Summary line parsed from `outcomes.json` (caught/missed/timeout/unviable/score) | Turns the log into the score-tracking record |
| 5 | `scripts/mutants.sh` | `--in-diff` mode and `--timeout 60` | PR gate; the suite takes 14 s, 120 s hides hangs too long |
| 6 | `scripts/mutants.sh` | Record `git rev-parse HEAD` + dirty flag in the output dir | A mutation score without a revision is not comparable |
| 7 | `scripts/mutants.sh` | `--sharding round-robin` and an optional function regex argument | Balanced shards; a 20-minute high-value pass |
| 8 | `scripts/mutants.sh` | Worktree sharding mode (section 1.3) | Wall clock from ~40 min to ~5-6 min on decoration |
| 9 | `mutants.toml` | Comment the cargo-mutants v27.1.0 quirk: the two `Claim` field mutants (`decoration.rs:775`, `:806`) appear in **every** `--re`-filtered run | Otherwise every cache/inline shard triage wastes time on them |
| 10 | `spec_conformance.rs` | `parse.nodes.get(*marker_of)` in `reveal_error` | A bad index should be a clean failure, not a panic |
| 11 | `spec_conformance.rs` | Capture the panic payload and silence the panic hook during the run | One-line diagnostics instead of backtrace noise |
| 12 | `spec_conformance.rs` | Node-boundary carets (section 2.1) | Every construct revealed at least once, ~0.1 s |
| 13 | `spec_conformance.rs` | Inverse text oracle (section 2.2) | Closes the documented one-directional limitation |
| 14 | `spec_conformance.rs` | Per-section stats + "every section seen" assertion | Stable failure location |
| 15 | `spec_conformance.rs` | Role/kind/widget coverage counters + assertions | Proves the corpus exercises every decoration feature |
| 16 | `spec_conformance.rs` | Golden per-section coverage assertion (section 2.4) | Breadth becomes a property, not curation |
| 17 | `spec_conformance.rs` | Edge documents in the property loop (section 2.6) | CRLF/CR/BOM/astral are invisible to the corpora |
| 18 | `spec_conformance.rs` | Pin each corpus count separately | A corpus swap can hide in the sum |
| 19 | `decoration.rs` tests | Unit tests for `subtract_widgets`, `make_disjoint`, `subtract`, `merge_ranges`, `segments` (section 1.8) | Kills the recorded miss and the predicted survivor clusters |
| 20 | `tests/support/mod.rs` | Move the pulldown mask oracle + fixture resolver there | The two test files cannot drift |
| 21 | Five fixture tests | Resolve `test-fixtures/` via `KERN_REPO_ROOT` env with ancestor fallback | Enables copy mode + `--jobs`; also makes the suite runnable outside the checkout |

## 5. Rejected ideas, collected

- Golden every one of the 1322 examples: thousands of lines of diff noise for
  no additional invariant the property lane does not already assert.
- A timing assertion as a test gate: flaky; use a bench baseline instead.
- Excluding a survivor without a written reason: it hides a test gap forever.
- Mutating `block_index.rs` inside this unit: out of scope; propose it as a
  follow-up.
- Running the full suite for every mutant when a fast set plus a survivor
  recheck is equivalent: 2x time for the same triage.
- Trusting `--re` to isolate one file: the two `Claim` field mutants leak into
  every filtered run.
- Parallel in-place runs in one working tree: they overwrite each other's
  mutated source.
- Comparing mutation scores across runs with different test selections.
