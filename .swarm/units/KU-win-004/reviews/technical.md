# KU-win-004 technical review

Reviewer: technical reviewer (design + correctness). I did not rewrite the unit.

## What I ran

- Read `block_index.rs`, `lib.rs`, `incremental_blocks.rs`, `fixture_block_index.rs`, `bench.rs`, `buffer.rs`, `parser.rs`, the unit brief/plan/report, and `wiki/architecture.md`.
- `cargo test -p kern-core` and `cargo test -p kern-bench` (all pass: 43 core, 50 bench unit, 7 bench CLI contract).
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` (clean).
- `cargo run --release -p kern-bench -- --runs 3 --warmup 1 --json`: `incremental_reparse_ms` p50 **0.274 ms**, `parse_ms` p50 **29.262 ms** (**106.7x**), variance gate PASS, edit equivalence ok.
- Scratch fuzzing in a `/tmp/opencode` copy (repo untouched): 18 starting documents x 30 seeds x 400 mixed insert/delete/replace edits (about 216k edits), plus 3 seeds x 120 edits on a 120 kB fixture slice, asserting after every edit that the incremental index equals a fresh one (kinds, ranges, container stacks, buffer text, unique ids). No divergence found.
- A differential block-start check against pulldown-cmark (already a dependency) on a 54-document corpus.

## Findings

### F-TR-001: Safe-boundary rule forces a reparse of the whole container for any edit inside a list or blockquote

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/src/block_index.rs:138-148` (`is_safe_boundary` requires an empty container stack), `:170-185` (backward walk).
- **Expected:** an edit inside a long list/quote reparses near the edit, so cost tracks the dirty region.
- **Actual:** every block inside a list or blockquote has non-empty `containers`, so none is a safe boundary and the walk goes back to before the whole container (a blank line between items does not help). Measured on the 3.8 MB fixture: an edit in a depth-4 container took **9.88 ms** (avg of 20, release) vs **0.27 ms** for the benchmark paragraph edit (~36x), and it grows with container length. Worst case equals a full block scan (`BlockIndex::new` = **44.8 ms** on the fixture).
- **Fix:** accept a boundary when the block starts after a blank line and its container stack is unchanged across that line (no container opened/closed), or keep a per-container anchor; add a bench workload for an edit inside a list item.

### F-TR-002: `BlockKind` names only the outermost construct, so the leaf kind is lost inside containers

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `block_index.rs:36-56` (`BlockKind`), `:80-85` (`Block`), `:744-754` (`public_kind`).
- **Expected:** the block index exposes the leaf construct a renderer/inline parser needs (heading level, fence, table, HTML block, reference definition) plus the container path.
- **Actual:** a heading, fence, table or reference definition inside a list/quote is reported as `UnorderedList`/`BlockQuote`; `block_containers` only carries container kinds. The test oracle compares only this public tuple, so leaf-level divergence inside containers is invisible too.
- **Fix:** add a `leaf: BlockKind` field (keep `kind` as the outer convenience), and add nested tests (heading/fence/table inside list and quote).

### F-TR-003: Container metadata is not sufficient for a renderer

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:59-73` (`ContainerKind`/`Container`), `:117-119` (`block_containers`).
- **Expected:** enough structure to render or hide markers.
- **Actual:** no bullet character (`-`/`*`/`+`), ordered delimiter/start number, checkbox checked state, fence info string, table alignment, and no per-line container spans (only the stack at the block start). A renderer must re-scan each block.
- **Fix:** extend `Container` (marker char, start, checked), expose per-line spans, or explicitly document the index as boundary-only.

### F-TR-004: HTML block type 7 wrongly interrupts a paragraph (and type 7 detection is over-broad)

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `block_index.rs:934-967` (`html_start`), `:638-648` (HTML checked before paragraph continuation).
- **Expected:** CommonMark/pulldown-cmark: `para\n<span>` is one paragraph with inline HTML; type 7 cannot interrupt a paragraph, and a type 7 start must be a complete tag alone on the line.
- **Actual:** `HtmlBlock` starts on line 1. Also `<span>text>` is accepted (any line ending in `>`), and `<scriptx>` matches the `<script` prefix.
- **Fix:** pass paragraph-open state into `html_start` and only let types 1-6 interrupt; require a complete tag alone on the line for type 7; match type-1 tags with a following delimiter.

### F-TR-005: List-interruption rules are ignored (ordered start != 1, empty items)

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `block_index.rs:600-613` (container opening), `:865-911` (`parse_list_marker`), `:1077-1088` (`starts_new_block`).
- **Expected:** a list interrupts a paragraph only if the item is non-empty, and an ordered list only if it starts at 1.
- **Actual:** `para\n2. item` produces an `OrderedList` block and `para\n*` an `UnorderedList` block; pulldown-cmark keeps both as paragraph text.
- **Fix:** when the leaf is a paragraph, require non-empty item content and (ordered) start number 1; use the same predicate in `starts_new_block`.

### F-TR-006: A setext underline is treated as a lazy-continuation boundary

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:410-413` (`can_continue_lazily`), `:1084` (`setext_level` in `starts_new_block`), `:594-596`.
- **Expected:** a setext underline cannot be a lazy continuation line: `> foo\n===` and `- a\n===` keep `===` as paragraph text inside the container.
- **Actual:** the container closes and `===` becomes a separate top-level paragraph.
- **Fix:** remove `setext_level` from `starts_new_block` (keep thematic break, headings, fences, lists, `>`, HTML); setext handling already happens only after containers match.

### F-TR-007: Convergence compares the container stack recorded after the block's own line opened its containers

- **Severity:** Low
- **Confidence:** Medium
- **Evidence:** `block_index.rs:177-185` (resume stack), `:196-209` (stop predicate), `:391-402` (`Builder.containers = state.containers` after opening).
- **Expected:** convergence compares the scanner state at the line boundary (pre-line).
- **Actual:** it compares the new pre-line stack with the old post-open stack. Correctness relies on reprocessing a marker line with its container already open being equivalent to opening it fresh; that idempotence is not documented or directly tested. No counterexample found in fuzzing.
- **Fix:** document the argument and add targeted tests (insert a container opener before an existing block of the same kind), or store the pre-line stack too.

### F-TR-008: Id reuse can label changed content, and id stability is untested

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:75-85` (doc claim), `:240-250` (reuse heuristic); `incremental_blocks.rs:57-64` (only uniqueness is checked).
- **Expected:** an id is a layout-cache key that is stable while a block survives.
- **Actual:** ids are also reused when the reparsed window has the same count and public kinds, even though every block's range/content changed; `id` alone is not content identity. No test asserts stability.
- **Fix:** document "stable when unchanged, best-effort otherwise" and require consumers to validate range/content; add a test that editing one paragraph leaves the ids of unaffected blocks unchanged.

### F-TR-009: The splice is O(blocks after the edit), not O(dirty region)

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:227-259` (drain suffix, shift every range, re-extend).
- **Expected:** incremental work proportional to the reparse window.
- **Actual:** every edit moves and shifts the whole suffix (plus allocations), so an edit near the start is linear in document blocks even if the reparse is tiny. It is 0.27 ms at the midpoint on the fixture, but it grows with position.
- **Fix:** keep a lazy offset delta for the suffix or a chunked block list; measure an edit near the document start.

### F-TR-010: Index build cost is ~45 ms and is unmeasured

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:99-109` (`new`), `:415-421` (`buffer.line` allocates a `String` per line), `:934-935` (`to_ascii_lowercase` per line); `buffer.rs:128-131`.
- **Expected:** open-time cost is tracked next to `parse_ms`.
- **Actual:** `BlockIndex::new` takes **44.8 ms** release on the 3.8 MB fixture (27,096 blocks), about 1.5x the pulldown parse; the bench has no build metric.
- **Fix:** add `block_index_build_ms` and remove the per-line `String`/lowercase allocations (rope slice, byte-level case checks).

### F-TR-011: The bench measures one best-case edit and compares block-only work with a full parse

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-bench/src/bench.rs:162-176` (clone outside the timer), `:248-273` (edit selection).
- **Expected:** a metric that supports a general incremental-reparse claim.
- **Actual:** one top-level mid-paragraph edit whose block starts at a safe boundary and stops at the next block; no list/fence/table/worst-case edit. The ratio compares block-only reparse with a full Markdown parse (inline parsing included), so it is not like-for-like. Cloning outside the timer is fair for reset, but the ropey copy-on-write on first write is inside the timer (conservative, inflates incremental), and the container deep clone is paid outside the timer on every repetition.
- **Fix:** add an edit-in-list workload (or a distribution of edit types); scope the metric name/ratio to paragraph edits and block-level work. The report does scope the claim in prose, which is honest.

### F-TR-012: The invariant oracle is the same scanner, so scanner bugs cannot be caught

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/tests/incremental_blocks.rs:22-48`, `tests/fixture_block_index.rs:36-42`.
- **Expected:** a semantics oracle independent of the code under test.
- **Actual:** both tests compare against `BlockIndex::new`/`full_parse`, which use the same `Scanner` as `apply_edit`. They prove the incremental machinery, not the block grammar; my pulldown-cmark differential immediately found F-TR-004/005/006.
- **Fix:** add a block-start-line differential test against pulldown-cmark over a curated corpus; keep the incremental invariant test as-is.

### F-TR-013: Report says "600 edits x 3 seeds" but the committed tests are 2 seeds + 1 empty-document seed, insert/delete only

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `incremental_blocks.rs:231-255`, `:258-281`; `.swarm/units/KU-win-004/build/report.md:107-111`.
- **Expected:** the report matches the code.
- **Actual:** two seeds run from the Markdown seed document; the third starts from an empty document. The committed randomized edits never replace a range with non-empty text.
- **Fix:** correct the wording and add replacement edits (a scratch fuzz with replacements found no divergence).

### F-TR-014: Fixture test drops container stacks and costs 5.5-7.7 s in the default suite

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `fixture_block_index.rs:28-52`; measured 7.7 s here (report: 5.49 s).
- **Expected:** a scale test that checks the full public state.
- **Actual:** it normalizes to `(kind, range)` only, compares against the same scanner, and runs five full scans of 3.8 MB in debug on every `cargo test`.
- **Fix:** compare a fresh index including containers on a prefix, or mark it `#[ignore]` / gate it to a perf lane.

### F-TR-015: Tabs, escaped pipes in tables, and ordered task lists are mishandled

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:769-775` (tab = 1 column), `:1053-1062` (`split_cells`), `:904-905` (task only for unordered).
- **Expected:** CommonMark 4-column tab stops, GFM `\|` as an escaped pipe, task markers valid on ordered items.
- **Actual:** tab counts as one column (acknowledged); `| a \| b |\n| --- |` becomes a paragraph instead of a table; `1. [ ] a` is `OrderedList`, not `TaskList`.
- **Fix:** expand tabs to tab stops for indentation math, make cell splitting escape-aware, and set the task flag for ordered items (storing the checked bit).

### F-TR-016: API polish: no offset-to-block query, Send/Sync not asserted

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:111-124` (accessors).
- **Expected:** the index answers the obvious consumer question directly.
- **Actual:** there is no `block_at(offset)`; every consumer re-implements a binary search. `text_buffer()` is immutable-only (good), `apply_edit` clamps inverted/out-of-range edits and does not panic (verified), and `BlockIndex` is `Send + Sync` (verified in a scratch static assertion), but the crate does not assert it.
- **Fix:** add `block_at`/`block_index_at` and a `Send + Sync` assertion test.

## Strengths

- **The core invariant holds under heavy fuzzing.** Beyond the committed suite, ~216k mixed edits over 18 starting documents (empty, list/quote/table/fence/HTML/reference-def, no-blank-line, CRLF) plus a 120 kB fixture slice showed no incremental/full divergence in kinds, ranges, container stacks or buffer text. The convergence + suffix-splice logic is careful with the delta math.
- **The backward-expansion rationale is sound** for merges, lazy continuation and fence changes; the empty-container boundary is a conservative but correct rule.
- **API safety:** `text_buffer()` returns an immutable `&TextBuffer`, so callers cannot mutate behind the index; `apply_edit` clamps invalid ranges instead of panicking; no `unsafe`; `Send + Sync` holds.
- **Tooling and benchmark claims reproduce:** tests, clippy `-D warnings` and `fmt --check` are clean; the benchmark gives 0.274 ms vs 29.262 ms (106.7x), matching the report's 100-107x range and its honest scoping.
- **The report is candid** about reparse tails, tabs, multi-line reference definitions and the table heuristic; the macOS codec only re-imports the current paragraph (`wiki/architecture.md:28`), so this block-level design is a genuine generalization.

## Verdict

**Accept with follow-ups.** I found no blocking correctness defect in the incremental machinery: the invariant survived far more edits than the committed tests, and the splice/convergence logic is sound in the cases exercised. Before a renderer or inline layer depends on this index, address F-TR-001 (list/quote reparse cost), F-TR-002/F-TR-003 (leaf kind and container detail), F-TR-004/F-TR-005/F-TR-006 (CommonMark block rules), and F-TR-012 (an oracle independent of the scanner).
