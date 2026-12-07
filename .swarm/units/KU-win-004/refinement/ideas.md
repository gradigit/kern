# KU-win-004 refinement: block index + incremental reparser

Advisory brainstorm for the next pass on `windows/crates/kern-core/src/block_index.rs`.
Nothing here is a verdict on the completed unit: the build report shows all ACs green and a
~100x incremental/full ratio (0.271 ms vs 27.113 ms p50). This document is about what the
current evidence cannot see yet, and what to build on top of it.

## 0. Verdict in one paragraph

The design (line scanner + container-stack convergence + suffix splice) is the right shape,
and the "incremental == full after every edit" invariant is the right core property. The two
gaps are that the invariant is **self-referential** (`full_parse` is the same scanner, so a
shared misparse passes) and that the measured workload is the **easy case** (one edit in a
mid-document paragraph of a blank-line-rich fixture). The model also still hides the leaf
kind and per-line prefix information that the WYSIWYG layer will need. Priorities:
(1) add an external oracle and a spec corpus, (2) make the dirty-range bounds structural
instead of "walk back to a blank line", (3) split the block model into leaf + container path
before the inline parser is built on it.

---

## 1. Correctness

### 1.1 The oracle problem (highest value)

`incremental_blocks.rs:22-77` compares the incremental index to `BlockIndex::new`, and
`fixture_block_index.rs:36-52` compares to `index.full_parse()`: both are the same
`full_scan` (`block_index.rs:735-742`). A scanner bug (tab handling, table heuristic, HTML
type 7, list indentation) is reproduced identically on both sides and the test stays green.

This does not make the invariant test useless -- it catches splicing/convergence bugs, which
is exactly what it was built for -- but it cannot catch scanner bugs. Add an oracle that is
not this scanner.

### 1.2 Official spec corpus (cheap, already in the repo)

`test-fixtures/spec/commonmark-0.31.2.json` and `gfm-0.29.0.gfm.13.json` already exist (the
macOS suite consumes them; see `KernTests/NativeMarkdownSpecConformanceTests.swift` and
`docs/plans/markdown-spec-failure-tracker.md`). No new fixture is needed.

Proposal: a **block-structure lane** in `kern-core/tests/`:

- For each example, parse with `parse_with_offsets` (`parser.rs:28-32`) and build a
  line -> (open block tags at that line, leaf kind) label map.
- Build the same label map from `BlockIndex`: line -> outermost block kind, container path
  kinds, and leaf kind (once the leaf kind is stored -- see 3.1).
- Compare only the block-level projection: quote depth, list/item depth, whether the line is
  inside fenced/indented code, table, HTML block, heading, paragraph, or is blank. Ignore
  inline content entirely.
- Group failures by spec `section` and print a per-section pass rate, mirroring the macOS
  tracker. Keep an explicit allowlist file keyed by example number + reason for known
  divergences (tabs are one column here, multi-line refdefs are not grouped, the table
  continuation heuristic, lone `\r` as content -- see 1.7).
- Do not gate on "all pass" at first. Gate on "no new failures": freeze the baseline in the
  allowlist and fail when a non-listed example regresses. That is how the macOS tracker got
  from 491/652 to 652/652.

Why this is worth it: it turns a self-consistent scanner into a measured one, and it will
surface exactly the block edge cases the WYSIWYG layer will hit (tabs in list indentation,
HTML block types, setext promotion, list interruption rules).

### 1.3 Differential test against pulldown-cmark's block structure

pulldown-cmark is already a dependency and gives source ranges
(`parse_with_offsets`). A direct range comparison is fragile (it includes trailing
newlines, container prefixes, and no event for link reference definitions), so compare
**per-line labels** rather than ranges:

- Walk the offset event stream, maintain a stack of open block tags, and for each
  non-blank line compute the stack at the line's start offset (and the leaf at its end).
- Project both sides to a shared vocabulary: `Quote(depth)`, `List(depth)`, `Item`,
  `Code(fenced|indented)`, `Table`, `Html`, `Heading(level)`, `Paragraph`, `Rule`.
- Assert on the projection, with an allowlist for known convention differences.

This is a better oracle than the spec corpus for *arbitrary documents* (it can run on the
3.8 MB fixture and on generated docs), while the spec corpus tells you which behavior is
actually wrong versus merely different.

### 1.4 Property-based testing (proptest) with structured generators

The current generator (`incremental_blocks.rs:214-255`) draws random characters from a
29-char alphabet. That is good at hitting panics and splicing bugs, but it almost never
generates a well-formed fence, table, nested list, or HTML block -- the constructs where
the scanner has the most branches. Two changes:

1. **Grammar-based document generator.** Recursive, depth-limited Markdown:
   `doc := block*`, `block := paragraph | heading | fence | list(item+) | quote(block+) |
   table | html | refdef | thematic | indented code | blank`, with random
   container nesting, CRLF, tabs, unicode, and fence lengths. Then apply random edits to
   it (insert/delete/replace, biased to block starts/ends and to lines containing markers).
2. **Shrinking.** proptest shrinks to a minimal failing document + edit sequence
   automatically. The hand-rolled SplitMix64 loop cannot: when seed 0xDEADBEEF fails at
   step 437, you get a 4 KB document and no reduction. If adding proptest is blocked by
   the offline registry or dependency policy, a ~100-line delta-debugger (drop edits,
   halve fragments, shrink the initial document) is enough to get most of the value.

Properties beyond `incremental == full`:

- **Partition:** ordered, non-overlapping, in range, and every non-blank line belongs to
  exactly one block (currently checked only in the integration test, not in the module).
- **No-op edit:** `apply_edit(i..i, "")` leaves blocks, containers, ids and `next_id`
  unchanged. This catches id churn and accidental reparses.
- **Id contract:** ids are unique; a block untouched by the edit keeps its id; an edit
  after a block does not change its id; an edit before a block shifts its range but keeps
  its id (see 3.2 for the stronger contract).
- **Termination/budget:** lines scanned per edit <= document lines (trivially true today)
  and, once 2.3 lands, <= checkpoint distance + converged tail.
- **Clamped edits:** inverted and out-of-range `Range<usize>` behave like
  `TextBuffer::remove` (`buffer.rs:92-102`).

### 1.5 Fuzzing (cargo-fuzz) for panics

A small fuzz target over `BlockIndex`: decode arbitrary bytes into an initial document +
edit script (`arbitrary`), apply, and assert `incremental == full` plus the partition and
id invariants. Fuzzing is how you find the panic that a random generator misses -- e.g. a
byte-column `content_indent` landing inside a multi-byte character after a container
continuation line (`block_index.rs:458`, `611`), or `text.get(pos..)` returning `None`
paths that later index without the `unwrap_or("")` guard.

cargo-fuzz needs nightly; if the workspace must stay on stable tooling, run it as an
optional local/CI lane rather than a required gate, or use proptest at high case counts.
Either way, keep the regression corpus (`fuzz/corpus/`, or proptest's
`proptest-regressions/`) checked in so found failures stay fixed.

### 1.6 Mutation testing as a test-quality check

`cargo-mutants` scoped to `block_index.rs` answers "do the tests actually kill scanner
mutations?" Surviving mutants are untested branches (fence length comparisons, 3-space
skip limits, task marker variants, setext vs thematic-break ordering). This is the most
direct measurement of the self-referential test problem that costs little to run once.

### 1.7 Known divergences to encode, not hide

From the build report's limitations plus the code:

- Tabs are one column in container indentation (`count_spaces`, `block_index.rs:769-775`);
  CommonMark uses 4-column tab stops. Spec sections "Tabs", "List items".
- A lone `\r` is ordinary content (`buffer.rs` line semantics) while CommonMark treats it
  as a line ending.
- Multi-line reference definitions are not grouped (`is_reference_definition`,
  `block_index.rs:921-932` only looks at one line).
- Table continuation is heuristic (`block_index.rs:549-556`).
- `html_start`/`html_ends` lowercase the whole line per call (`block_index.rs:934-986`) --
  allocation, but also a place where the type-7 "complete tag on its own line" rule is
  approximate.
- `Container::content_indent` is a **byte** column while block ranges are **char**
  offsets. That unit mix is a latent bug source; at minimum rename to
  `content_indent_bytes` (see 3.5).

Each of these should be a named allowlist entry in 1.2/1.3 with a link to the failure
tracker, not a comment in a source file.

---

## 2. Performance

### 2.1 What is measured today

`incremental_reparse_ms` (`bench.rs:165-176`, `252-273`) is one single-character insertion
in the middle of the paragraph nearest the document midpoint, on a fixture full of blank
lines. That is the best case: backward expansion stops at the previous blank line almost
immediately, and forward convergence stops at the next paragraph end. It says little
about:

- an edit inside a **tight list** with thousands of items and no blank lines,
- an edit inside a **long fenced code block** or **HTML block** (forward tail to the
  terminator),
- an edit inside a **table** (whole table),
- an edit that **deletes a blank line** and merges two large blocks,
- a **document with no blank lines**,
- a **typing session** (the real workload: many small edits at a moving caret).

### 2.2 Worst-case benchmark matrix (do this first)

Add metrics (bench.rs is in scope; the harness internals are not):

| Metric | Setup |
|---|---|
| `incremental_reparse_typing_ms` | replay a 64-keystroke script (sentence, Enter, list item, backspace) on a kept index; mean per keystroke |
| `incremental_reparse_tight_list_ms` | edit in the middle of a generated 10k-item tight list |
| `incremental_reparse_fence_ms` | edit inside a 10k-line fenced block |
| `incremental_reparse_table_ms` | edit inside a large GFM table |
| `incremental_reparse_merge_ms` | delete the blank line between two large paragraphs |
| `incremental_reparse_no_blank_ms` | generated document with no blank lines |

Also report **lines rescanned per edit** (a counter on the scanner, printed in the report or
as a diagnostic) -- milliseconds hide the shape of the work and are noisy at n=3.

### 2.3 Narrowing backward expansion: resume checkpoints

Current rule (`is_safe_boundary`, `block_index.rs:138-148`; expansion at `170-185`): walk
back to a block start with an **empty container stack right after a blank line**. For a
tight list, a quote-heavy document, or anything with no blank lines, that is the document
start, so every keystroke rescans the whole document.

Why the conservative rule exists is real: the recorded metadata is the container stack
*after* the block's first line prefix, with `leaf = None` assumed and container fields
already updated by that line. Resuming directly from a block start is unsound when the
first line pushed/truncated containers, updated a container's `content_indent`, or when a
paragraph was open at that line (lazy continuation can then swallow the block).

Two options, in increasing order of correctness:

1. **Cheap bit set per block** recorded during the scan: `leaf_open_at_start`,
   `prefix_pushed`, `prefix_truncated`, `prefix_fields_updated`. Expand backward only while
   any is true. This immediately stops at item starts in a tight list (marker matches the
   existing container, paragraph closed by `new_item`), and at paragraph starts inside a
   quote. It is a heuristic unless all four conditions are provably sufficient; validate
   with the 1.2/1.3 oracles.
2. **Periodic resume checkpoints (recommended).** Every N blocks (N = 32 or 64), store the
   full `ScanState` *before* processing that block's first line (pre-prefix containers,
   leaf, and the paragraph scratch fields). On edit, resume from the nearest checkpoint at
   or before `from_idx` instead of walking back to a blank line. This is sound by
   construction: the checkpoint state is a function of the text before it, which is
   unchanged. Cost: one small struct per N blocks (for 10k blocks and depth 2: ~10 KB),
   captured with a container clone only at checkpoint lines. On splice, keep suffix
   checkpoints (the converged suffix state is unchanged) and drop the dirty ones. It
   bounds backward work to N blocks and handles every document shape, including no blank
   lines. It also removes the per-candidate `char_to_line` + `line()` lookups in the
   current backward walk.

The checkpoint design is worth doing regardless of 2.4: it turns "worst case = whole
document" into "worst case = N blocks + forward tail".

### 2.4 Narrowing forward tails: candidate-end fast path

For an edit inside an open leaf the scanner cannot stop until the leaf closes, so it
reprocesses to the fence terminator, table end, HTML terminator, or paragraph end. For a
3.8 MB single paragraph that is the entire document per keystroke.

Idea: each block already knows its end. When the edit is strictly inside a block and the
replacement contains no line break, the old end is a *candidate*. Verify cheaply, then
let the scanner jump:

- **Paragraph:** after processing the edited line, if it is still non-blank and does not
  start a new block (and is not a setext underline / table delimiter interacting with the
  previous line), the paragraph cannot end earlier than before, and lines after it are
  unchanged, so the old end still holds. Jump to the old end line.
- **Fence:** if the inserted text contains no line that could close the fence (check
  `fence_close` on inserted lines only) and the old closing line is unchanged, jump to it.
- **HTML:** same with `html_ends` on inserted lines.
- **Table:** the edited row's continuation is the only thing that can change; if it still
  continues, jump to the old end.

Implementation: `process` returns a control value (`Continue` / `JumpTo(line)`), or
`scan_until` gets an optional `reuse: Option<usize>` hint. Keep the fast path opt-in and
differential-tested against the slow path with random edits -- if the oracle disagrees,
fall back to the full scan rather than trusting the hint.

This is the highest-leverage performance idea for large single blocks, but it is also the
riskiest; do 2.2 and 2.3 first.

### 2.5 Allocation and copy removal (low risk, helps every tail)

- `TextBuffer::line` returns `String` (`buffer.rs:128-131`), so the scanner allocates once
  per line (`block_index.rs:416`). Add a borrowed accessor (`line_str`/`with_line`/
  chunk iterator; `Cow<str>` when the rope slice is split) and use it in `process` and
  `is_safe_boundary`.
- `Builder` clones the container stack on every block start (`block_index.rs:399`). Intern
  stacks in a shared arena (parent-linked nodes, `u32` id per block; push = new node,
  truncate = ancestor). Blocks then store one `u32` instead of a `Vec<Container>`, and the
  convergence check iterates the path. This also removes `Vec` clones in the suffix splice
  (`block_index.rs:230-238`) and makes `block_containers()` return an iterator.
- `html_start`/`html_ends` allocate a lowercase copy of each line; compare ASCII
  case-insensitively instead.
- The suffix splice collects drained vectors (`block_index.rs:230-232`); `split_off` +
  `extend` avoids the double allocation. Minor.
- Test-side: `char_to_byte` is O(document) per edit (`incremental_blocks.rs:13-18`), which
  makes the randomized test O(edits * document). Use the rope (or a maintained byte
  offset) so edit counts can grow without the test becoming the bottleneck.

### 2.6 Measure typing, not one edit

The product budget is keystroke-to-present <= 8 ms P99 (`wiki/windows-rewrite.md:43`).
One mean sample of one edit cannot support that. Minimum viable version: a typing-script
metric whose sample is the per-keystroke mean, plus a unit test that asserts the maximum
lines rescanned over the script stays under a budget. If the harness later grows
distribution samples, the script can report per-keystroke p95/p99 -- but do not destabilize
the v2 harness schema for it now.

---

## 3. Model

### 3.1 Outermost vs leaf-first `BlockKind`

Today `BlockKind` names the **outermost** construct (`public_kind`,
`block_index.rs:744-754`): a heading inside a list is `UnorderedList`, and the leaf kind
that the scanner knew is thrown away. `Block` (`block_index.rs:80-85`) stores only
`{ id, kind, range }`; containers live in a parallel vector. Downstream consumers will need
all three layers:

- leaf kind: paragraph vs heading vs code vs table -- decides inline parsing and styling;
- container path: quote depth, list kind/level, item boundaries -- decides indentation and
  markers;
- content ranges: which parts of the block are actual content vs `> `/`- ` prefixes --
  needed by the inline parser and decorations.

Recommendation: keep `BlockKind` as the compatibility convenience, but store the full
information:

```rust
pub struct Block {
    pub id: BlockId,
    pub leaf: LeafKind,          // Paragraph, AtxHeading(u8), FencedCode{..}, Table, ...
    pub path: ContainerPathId,   // interned stack
    pub range: Range<CharIdx>,
    pub content_hash: u64,
}
```

with `fn kind(&self) -> BlockKind` deriving the outermost kind. This also makes the
differential oracle in 1.3 a direct projection comparison instead of a custom mapping.

Related model questions:
- `ContainerKind::List { ordered, task }` puts the task marker in the container, but a
  task marker belongs to an item's first line, not to the list. Move it to the leaf/item.
- Add the marker geometry the decorator will need: `marker_range`, padding, ordered start
  number, bullet char, fence info string range. These are per-line, not per-container --
  see 3.5.

### 3.2 Stable ids for the layout cache

The documented contract (`block_index.rs:75-79`) is "stable when the block survives
unchanged", but the implementation reuses ids positionally whenever the replaced region
reparses to the same number of blocks with the same kinds (`block_index.rs:240-250`) --
content may have changed completely. A layout cache keyed by id would then serve a stale
layout.

Proposal:
- Define the contract precisely: ids are unique within an index; a block whose source text
  and kind are unchanged keeps its id; ids are never reused for different content within
  one index generation.
- Add `content_hash: u64` to `Block` (cheap to fold while scanning each line, e.g. FNV-1a
  over the line bytes). Reuse an id only when the hash also matches.
- Cache key becomes `(id, content_hash, width, font, dpi, theme)`; the hash makes a stale
  hit impossible even if the id policy is imperfect.
- Add `version: u64` to `BlockIndex`, bumped per edit, and have async parser/layout workers
  return `(version, block_id, hash)` so stale results are discarded (the architecture in
  `wiki/windows-rewrite.md:40` assumes version-tagged results).

Tests: unique ids, no-op edit keeps every id, edit after a block keeps its id, edit before
shifts ranges but keeps ids, and a changed block never keeps an id *and* a stale hash.

### 3.3 Source maps for inline spans and UTF-16

The inline parser will work block by block on the block's content. Two mappings are
needed: content offset -> document char offset (for source-mapped spans, selection,
decorations), and char offset -> UTF-16 code unit (for DirectWrite).

- **Content segments.** A block's content is not one contiguous range: each line has a
  container prefix (`> `, list padding, indentation) that is not content. Expose
  `content_segments(block) -> impl Iterator<Item = Range<usize>>` (one per line, in document
  char offsets) plus the concatenated content text. The inline parser records spans as
  `(segment_index, offset)` or directly as document ranges via the segment map.
- **UTF-16.** `TextBuffer` already provides `char_to_utf16` / `utf16_to_char` in
  O(log n) (`buffer.rs:166-177`). Recommendation: keep char offsets canonical in the
  index and convert lazily at the layout boundary; do not cache UTF-16 offsets in `Block`.
  Any cached UTF-16 data must be shifted on edit by a *separate* delta (inserted UTF-16
  length minus removed), because the char delta is not the UTF-16 delta when surrogates
  are involved. Deriving lazily makes that class of bug impossible. If a cache is needed
  for visible blocks, version it with `(id, content_hash)`.
- **Offset newtypes.** `Range<usize>` currently means chars in the index, bytes in
  `Container::content_indent`, and will mean UTF-16 at the DirectWrite boundary. Introduce
  `CharIdx`/`ByteIdx`/`Utf16Idx` (or at least `CharRange`) now, while the surface is small.
  Most of the conversion bugs in text editors are unit mixups, and this code already mixes
  units (`block_index.rs:69` vs `75-85`).

### 3.4 Reference-definition invalidation

Reference definitions are document-global: `[foo]: /url` changes the meaning of `[foo]`
anywhere, including before the definition and in shortcut form. Today they are just blocks
(`block_index.rs:921-932`, `668-675`); the report lists this as a later unit.

Proposal for the inline unit:
- Maintain a `DefinitionMap` (normalized label -> definition block id, destination and
  title ranges) incrementally from the reparsed region.
- While inline-parsing a block, record `labels_used` (full, collapsed, and shortcut) and a
  `defs_epoch` snapshot.
- When a definition is added, removed, or changed, invalidate a block if any label it used
  intersects the changed set. A per-label epoch makes the check O(labels per block) with
  no reverse index; a reverse index `label -> blocks` is the fallback if the label count
  grows.
- Multi-line reference definitions should be grouped first: the definition table is the
  natural owner of the continuation-line rule, and grouping them in `BlockIndex` is a
  prerequisite anyway.
- Also note: definitions can appear inside blockquotes and list items? In CommonMark,
  link reference definitions can be inside containers (a `[foo]: /url` line inside a
  blockquote defines `foo`). The definition map must key on the label only, not on the
  block's path.

### 3.5 Per-line vs per-block state

The renderer needs per-line prefix lengths and marker ranges to hide/style markers and to
place the caret; the index currently stores only per-block container stacks at block
starts. Two options:

1. Store a compact per-line record while scanning: `prefix_end`, optional marker range,
   fence/table flags. At ~8-16 bytes per line that is ~1 MB for a 64K-line document --
   acceptable, and it makes decoration and inline-source-mapping trivially cheap.
2. Recompute lazily for visible lines by re-running the prefix matcher on demand, cached by
   `(block id, hash)`.

Recommendation: start with (2) for visible blocks only (the viewport is small), and keep
the door open for (1) if the WYSIWYG decoration unit needs every line. Either way, the
data should live behind an API (`line_prefix_range`, `line_markers`) so the storage choice
can change later.

Also add `BlockIndex::block_at(char_idx) -> Option<usize>` (binary search over sorted
ranges) -- every consumer (caret, viewport, decorations) needs it, and it is O(log n)
today with no API.

---

## 4. Next units

### 4.1 Candidates and ranking

Impact/effort/risk are relative within this program (5 = highest).

| # | Unit | Scope | Impact | Effort | Risk | Depends on |
|---|---|---|---:|---:|---:|---|
| U1 | **Inline parser + spans** | inline constructs per block (emphasis, strong, code spans, links/images, autolinks, strikethrough, escapes, entities, task markers, math later), source-mapped spans, definition table + invalidation, per-block cache | 5 | 4 | 4 | block model v2 (3.1, 3.3), refdef table (3.4) |
| U2 | **Viewport layout cache + height summary** | per-block DirectWrite layouts keyed by (hash, width, font, DPI, theme), height summary tree for O(log n) scroll mapping, invalidation | 4 | 3 | 3 | U1 for accurate heights; block ranges alone for a first cut |
| U3 | **UTF-16 mapping for DirectWrite** | block/span UTF-16 conversion helpers, offset newtypes, round-trip tests against `TextBuffer` | 3 | 1 | 1 | none (small, foldable) |
| U4 | **WYSIWYG decoration model** | hide/style markers, list/quote/table/code chrome, task checkboxes, selection/caret mapping, IME range mapping | 5 | 5 | 4 | U1, U2, U3 |
| U5 | **Block conformance hardening** | 1.2-1.6 above (spec corpus, pulldown differential, proptest, fuzz, mutation) | 4 | 2 | 1 | none (parallel) |

Ranking by impact/effort: **U5 > U3 > U1 > U2 > U4**. Ranking by absolute product impact:
**U1 > U4 > U2 > U5 > U3**.

### 4.2 Recommended next two

1. **U1, Inline parser + spans**, with a small prerequisite slice of the block model
   (3.1 leaf kind, 3.3 content segments, 3.4 definition table). This is the next thing the
   product needs, and every later unit (layout, decorations) consumes its output. Its main
   risk is not parsing emphasis -- it is the source-map and definition-invalidation model,
   so build those first and test them independently of the inline grammar.
2. **U2, Viewport layout cache + height summary**, with **U3 folded in** as its first
   slice (UTF-16 conversion + offset newtypes are small and belong at the layout boundary).
   A first cut can lay out block-level content only (line heights, code blocks, tables at
   a fixed row height) before inline spans exist; the cache key and invalidation model are
   the hard part, not the shaping.

Run **U5 in parallel as a side lane, not a unit slot**: it is independent, low-risk, and
its results (spec allowlist, differential labels) should land before U1 hardens its block
model. **U4** comes after U2; its scope is large enough that it should be split (marker
hiding + inline styling first, tables/code chrome second, selection/IME third).

### 4.3 What KU-win-004 itself should absorb before closing

If the unit is reopened for a small follow-up, the cheapest high-value items are:

1. proptest (or a shrinking harness) + the no-op/id-contract properties (1.4),
2. the spec-corpus block lane with a frozen allowlist (1.2),
3. borrowed line access + interned container stacks (2.5),
4. the worst-case metrics table (2.2),
5. the offset newtypes / `content_indent_bytes` rename (3.3, 1.7).

Items 1-3 are small, 4 is measurement-only, and 5 prevents a class of bugs that will be much
more expensive to fix once inline spans and DirectWrite are in the picture.
