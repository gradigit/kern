# KU-win-009 refinement ideas - block decoration v2

Advisory brainstorm for the decoration lane after block-level decoration v2.
Nothing here is committed scope. Each section states the gap, the options, and
a recommendation; tags mean **Recommend** (do this), **Option** (viable,
decide later), **Reject** (do not do this), **Open** (needs evidence or a
product decision).

v2 landed `HiddenBlock { role }`, `decorate_block(index, block_index, Reveal)`,
line-scoped block-marker reveal, never-revealed reference definitions, dimmed
table pipes, and the claim/overlay machinery in
`windows/crates/kern-core/src/decoration.rs`. The open questions in
`.swarm/units/KU-win-009/build/report.md` are the real backlog; this file
expands them and ranks what comes next.

## 0. What v2 must not regress

Invariants worth keeping in every later version:

1. **One list, exact tiling.** The renderer zips pieces; no parallel
   "block decoration" list that it would have to merge.
2. **Hidden is exactly the source removed from display.** Concatenating the
   non-hidden pieces reproduces the source minus hidden ranges, for both
   `Hidden` and `HiddenBlock`.
3. **Caret moves flip marker kinds, never piece ranges.** Images are the
   documented v1 exception. v2 extends this: one piece per claim, and
   `Definition` pieces may merge only because they are never revealed.
4. **Bytes in core.** `BlockIndex` keeps char offsets, decoration is UTF-8
   bytes, UTF-16 appears only in a display map or the UI adapter.
5. **Pure core.** No windows, fonts, bitmaps, files or async handles.
6. **Claims only split and relabel the inline partition.** Tiling is by
   construction, not by a repair pass.
7. **A hidden block marker is source syntax, never pulldown text.** The role
   grammar and the `Event` mask test already pin this; keep both.

## 1. Marker semantics refinements

### 1.1 TaskBox: hidden role vs widget with checked state

**Gap.** `BlockMarkerRole::TaskBox` hides `[ ]`/`[x]` plus one following
space, but carries no checked bit. A renderer that wants to draw a checkbox
must read the hidden source range, and a future display map hides exactly
those bytes. Two more holes:

- `parse_list_marker` sets `task = !ordered && is_task_marker(rest)`, so
  `1. [ ] item` gets no `TaskBox` and stays `OrderedList`. But the `BlockKind`
  docs already promise "a task item is `BlockKind::TaskList` regardless of
  whether its list is ordered" - the scanner contradicts its own contract.
  GFM does not restrict task items to bullets.
- `[X]` is accepted by `is_task_marker` but there is no normalized checked
  state anywhere.

**Options.**

| Option | Shape | Verdict |
|---|---|---|
| A | Keep `TaskBox` hidden; renderer slices source | **Reject**: semantic state lives in hidden bytes; every renderer re-implements parsing |
| B | `BlockMarkerRole::TaskBox { checked: bool }` | **Recommend** |
| C | `WidgetKind::TaskCheckbox { checked }` replacing source | **Option** later |
| D | Separate block-chrome metadata list | **Reject**: parallel model |

**Recommendation.** B. The role is already carried on the hidden piece and
matched by renderers; adding the payload is a local change. Reveal keeps
working because `emit_claim` flips any non-dim claim to `MARKER` text. The
checked bit is derived from the block source at claim time, so `content_hash`
covers it for free. Fix ordered tasks in the scanner at the same time
(`task = is_task_marker(rest)`, then `ContainerKind::List { task }` and
`public_kind` follow), and normalize `x`/`X` to one bool. Add tests for
`1. [ ]`, `1. [x]`, `> - [x]`, and `- [X]`.

Widget vs role is a real fork: a widget gives hit-testing and accessibility an
atom, but `subtract_widgets` currently removes claims inside widgets, so a
block-owned checkbox widget would need its own reveal machinery (the claim
would be dropped and the widget would never flip to source). **Open**: revisit
C when the renderer needs a click target; move the payload, do not duplicate
it.

### 1.2 Table pipes: dimmed vs hidden

**Current.** `Claim.dim = true` for `TablePipe`; `emit_claim` relabels plain
text as `MARKER` unless it is code, and never hides. Code-span pipes are
skipped; escaped `\|` is content.

**Options.**

- A. Always dim (current). **Recommend until `TableInfo` exists.**
- B. Hide pipes when the caret is outside the table (or outside the table's
  line), reveal on the caret's line. **Option** after `TableInfo`; the renderer
  can then draw cell borders from real cell ranges.
- C. Hide always and draw borders from `TableInfo`. **Reject now**: without
  cell structure there is no visual replacement, and hiding changes display
  width and selection behavior.
- D. Dim only leading/trailing pipes. **Reject**: arbitrary; inner pipes are
  the ones that clutter.

**Two concrete findings.**

1. The dim branch calls `push_text(range, StyleSet::MARKER)`, silently
   dropping any underlying style: a pipe inside `*em*` loses `EMPHASIS`.
   Decide explicitly: either union (`styles | MARKER`) so ancestry survives, or
   document that a cosmetic pipe is never content. **Recommend union** and a
   test.
2. Pipes inside link destinations or other inline constructs in a cell are
   still cell separators under GFM (only code spans protect a pipe), so the
   current backtick-only tracking matches the spec. Keep it, and pin it with a
   spec-corpus golden rather than a comment.

**Open.** The policy should be decided together with `TableInfo`: dim is
honest but visually noisy; hidden is prettier but needs cell borders and a
caret-inside-table rule.

### 1.3 Fence info string

**Gap.** `fence_claims` claims the whole opening line - fence run, info
string and line break - as `CodeFence`. Hiding it erases `rust`, `mermaid`,
`title="..."`: semantic content and the only signal a renderer has for code
language or a diagram atom.

**Options.**

- A. Keep the whole line hidden and expose language as block metadata
  (`CodeBlockInfo { language, info_range }`). **Option.**
- B. Split the roles: `CodeFence` for the run, `CodeInfo` for the info string;
  info is dimmed (like a table pipe) and revealed with the line.
  **Recommend.**
- C. Widget `CodeLanguage` over the info string. **Option** later; it is
  renderer chrome and needs the widget/reveal policy settled.

**Recommendation.** B plus a metadata accessor. Hide only the fence run (and
the closing run), keep the info string as `MARKER`-dim text by default, and
let a renderer badge it if it wants. A `mermaid` info string is exactly the
case where hiding the only signal is wrong; the rich-widget unit should be
able to turn it into an atom when the caret is outside.

**Open.** Where does `CodeBlockInfo` live: on `Block`, on a decoration
metadata struct, or derived from the pieces? It must not be parsed twice.

### 1.4 Selection reveal

**Gap.** `Reveal { caret: Option<usize> }` models a caret only. A selection
that spans a hidden marker reveals only the focus line (block markers) or
nothing (inline markers on another line). Deleting or cutting a hidden marker
through a selection is blind: it disappears without ever being visible. The
build report already lists `Reveal::Selection` as a follow-up.

**Options.**

- A. Add `selection: Option<Range<usize>>` to `Reveal` (keep `caret`;
  constructors `Reveal::caret`, `Reveal::selection`, `Reveal::caret_selection`).
  **Recommend**: compatible, and a selection always has a focus.
- B. Replace with `enum Reveal { None, Caret(usize), Selection(Range<usize>) }`.
  Cleaner but rewrites call sites and loses "caret plus selection".
- C. Compute a `RevealSet` outside and pass ids. **Option** for the display-map
  lane.

**Semantics to pin.**

- Inline: a marker reveals iff the caret is in the node's closed interval
  **or** the selection intersects the node's range (half-open).
- Block: a claim reveals iff the caret is on its line **or** the selection
  intersects the claim's line (any selected byte on that line). A multi-line
  selection reveals every touched line; definitions still never reveal.
- Collapsed selection == caret.
- Reveal-on-intersection, not on endpoints' ancestor chains: deletion safety
  is the point.
- No stickiness after the selection collapses.

**Tests.** Select across a quote marker on another line; select a range that
starts just after a marker (half-open => not revealed); select a definition
(stays hidden); select across an inline emphasis on another line.

### 1.5 Line-break ownership

**Concrete inconsistency.** Claims disagree on whether the trailing `\n` is
hidden: table delimiter rows, fence lines, thematic breaks, setext underlines
and definitions include it; heading hashes, quote/list markers, task boxes and
table pipes do not. That is defensible as "a line that is entirely syntax
hides its break; a marker on a content line does not", but today it is
accidental.

**Recommendation.** Write the rule down, encode it (a `Claim::owns_line_break`
flag, or by construction: full-line claims use `line.start..line.end`), and
test it. A fully hidden delimiter line must leave no blank display line; a
heading hash must leave the heading's newline for layout. This feeds directly
into display-map line segmentation.

**Also.** `\r` of CRLF is still plain text (v1 behavior). Hide it as a
`CarriageReturn` role in the break/CR unit so layout never sees a CR glyph.

## 2. Decoration cache

### 2.1 Cost today

`decorate_block` re-parses the block's inline tree and re-scans claims on
every call. `InlineCache` caches `Arc<[InlineSpan]>`, not `InlineParse`, so the
tree is uncached.

One independent cost worth fixing regardless of caching: `block_claims`
walks `index.definitions().spans()` from the start for every block and breaks
at `span.start >= block_range.end`. With D definitions and B blocks that is
O(B*D) before a block even sees its own spans. Spans are sorted by start, so
binary-search the first span with `start <= block_start` and walk back over
spans whose end overlaps (ends are not monotone; a short backward walk is
fine because definitions are short). Cheap, measurable, and makes the
per-block cost honest.

### 2.2 Layer the cache

- **L0 parse cache:** `Arc<InlineParse>` per block.
- **L1 skeleton:** caret-independent pieces with reveal ids,
  block-relative.
- **L2 final pieces per exact reveal set:** probably not; applying reveal
  over a skeleton is O(pieces).

### 2.3 Key

```text
skeleton_key = (
  content_hash,          // raw block slice, container markers included
  structure_hash,        // kind + leaf + container_path
  definitions_identity,  // NOT fingerprint() alone, see below
  DECORATION_VERSION,
)
```

- `content_hash` already covers everything the block's own bytes say.
- **`structure_hash` is not implied by `content_hash`.** A lazy continuation
  line has no marker bytes of its own; its container path depends on earlier
  lines. `Block::id` is reused across a reparse when block count and kinds
  match, so id is not a safe substitute. Hash the container path (kinds +
  indents) and the leaf; it is one FNV pass over a tiny vector.
- **`DefinitionMap::fingerprint()` is not enough.** It hashes label,
  destination and title - resolution identity - but not spans, and decoration
  hides span bytes. Moving or extending a definition without changing what it
  resolves to keeps the fingerprint but changes hidden ranges in *other*
  blocks. Add a `spans_fingerprint()` (hash of the sorted spans) or a
  `layout_epoch`, and key on both. This is exactly the stale-cache bug a
  cache would introduce if it trusted the existing fingerprint.
- If pieces stay block-relative, `start_byte` leaves the key entirely.
- Do not include the caret in the skeleton key. If L2 is ever built, key it
  by `(skeleton_key, RevealKey)`.

### 2.4 Block-relative pieces

Store `SkeletonPiece { range: 0..block_len, kind, reveal: RevealId }` and
rebase on read. Benefits: a length-changing edit no longer invalidates the
whole suffix (the documented `InlineCache` limitation disappears for
decorations), and the key needs no start offset.

This only works if the inputs are rebased too: definition spans clamped into
the block, claim line numbers as block-relative offsets, caret converted to a
block-relative line before reveal comparison. Widget `node` indices are
already block-local. Document absolute vs relative at every API.

### 2.5 Storing `InlineParse`

- A. Change `InlineCache`'s value to `Arc<InlineParse>` and derive spans.
  Breaks the `parse()` return type and `kern-bench` call sites.
- B. Entry `{ tree: Arc<InlineParse>, spans: Arc<[InlineSpan]> }` under one
  key. **Recommend**: one cache, no disagreement, API unchanged. The spans are
  already in the tree; the duplication is bounded and can be removed later.
- C. A separate `ParseCache` with the same key. **Reject**: two caches can
  disagree.

Memory: `InlineParse` is much larger than spans (nodes, content vectors, link
strings). Bound entries, clear on full, document "entries, not bytes", and
`Arc<str>` payload strings that outlive a frame. `InlineParse` is
`Send + Sync`; the cache itself takes `&mut self` like `InlineCache`.

### 2.6 Reveal set

The exact equivalence class is the **reveal set**: the ancestor chain of the
innermost inline node containing the caret (closed interval), plus the block
claims on the caret's line, plus selection-touched ids once selection reveal
exists. Two carets with the same set produce byte-identical output. Do not
bucket by line for inline constructs - a line bucket reveals every construct on
the paragraph line. A numeric caret bucket is wrong for the same reason.

### 2.7 Ownership and correctness harness

`DecorationCache` with `&mut self`, one per renderer worker; cached data
`Send + Sync`, cache not. Mirror `cache.rs`'s randomized test: random
in-block, multi-block, definition add/remove, multibyte-prefix edits, then
assert cached == uncached for every block and every sampled caret. Add the two
cases above explicitly (container path changes with identical block bytes;
definition span moves with identical fingerprint).

### 2.8 Measure first

Add bench metrics `decorate_block_ms`, `skeleton_ms`, `apply_reveal_ms` and
hit/miss over the fixture viewport. The KU-win-008 rule still stands: if a
viewport's decorate+reveal is well under ~1 ms, skip the decoration cache and
spend the effort on the tree cache. v2 added claim scanning, so re-measure
rather than assume.

## 3. Viewport display map + UTF-16

### 3.1 Contract sketch

```rust
pub struct DecoratedBlock {
    pub block_id: u64,
    pub revision: u64,
    pub source: Range<usize>,          // absolute bytes
    pub pieces: Arc<[DecorationPiece]>,
    pub display: DisplayMap,
    pub lines: Arc<[Range<usize>]>,    // display UTF-16 line ranges
    pub meta: BlockMeta,              // heading level, quote depth, code info, table info...
}

pub enum DisplayEntry {
    Text { source: Range<usize>, display: Range<usize> }, // display in UTF-16 units
    Widget { source: Range<usize>, object: usize, display: Range<usize> },
    Hidden { source: Range<usize> },                       // zero display units
}

pub enum Affinity { Before, After }

impl DisplayMap {
    pub fn source_to_display(&self, source: usize, affinity: Affinity) -> usize;
    pub fn display_to_source(&self, display: usize, affinity: Affinity) -> usize;
    pub fn display_len_utf16(&self) -> usize;
}
```

The exact field set is negotiable; the units and the affinity are not.

### 3.2 What decoration must guarantee for it

- **Exact tiling**, so entries concatenate totally with no repair pass.
- **Hidden is zero display units**; text contributes its source slice's
  UTF-16 length; a widget is an object entry (placeholder width is a decision,
  see 3.3).
- **Piece ranges stable across reveal changes**, so display can be recomputed
  from a skeleton by toggling entry kinds. This is why merge policy matters:
  only pieces with identical reveal behavior may merge (`Definition` merges
  because it never reveals; everything else does not). State it as an
  invariant, not a coincidence.
- **Widget atomicity**: `is_atom`, object index, semantic payload, and a
  stable `widget_cache_key()` (variant tag + payload hash) for the renderer's
  size/asset caches.
- **Break kind**: soft vs hard, and whether the break's marker bytes (two
  trailing spaces or a backslash) are hidden. Layout needs mandatory vs
  optional breaks.
- **Style bits per text piece**; block-level style (heading level, quote
  depth, code language) from `meta`, not repeated on every piece.
- **Owned, `Send + Sync` data**: no `&BlockIndex` in the result; `Arc`
  snapshots so workers can hold it.
- **Revision/staleness**: `BlockIndex` has no revision counter today. Add one
  bumped by `apply_edit` (or a document generation), so every result is a
  discardable `(block_id, revision, content_hash)` triple.

### 3.3 UTF-16 and affinity

- **Units.** Bytes in core, UTF-16 only in `DisplayMap`/UI. Per block,
  `source[range].encode_utf16().count()` is O(piece) and needs no rope.
  `TextBuffer::char_to_utf16` exists; add `byte_to_utf16`/`utf16_to_byte`
  wrappers only if a caller needs document-level conversion.
- **Affinity.** A hidden run has zero width: `source_to_display(x, Before)`
  maps to the run start, `After` to the run end. Same at widget boundaries.
  Pin it with tests; do not leave it to `<=` accidents.
- **CRLF.** `\r` is one UTF-16 unit today; if hidden later, zero. Line starts
  derive from `\n` positions in UTF-16.
- **Round trip.** For every visible offset,
  `display_to_source(source_to_display(x)) == x`; for hidden offsets the
  result is a boundary of the hidden run (affinity pinned). Test every piece
  boundary plus random offsets and astral characters.
- **Caret inside a hidden run.** The main legitimate case is a definition
  (never revealed); selection endpoints can also be hidden. A caret inside an
  inline marker is always revealed by the v1/v2 rules, so assert that no
  hidden inline run contains a caret position that would be revealed - a good
  property to keep the reveal logic honest.
- **Widget placeholder.** **Open**: zero display units vs one `U+FFFC`
  (BMP, one UTF-16 unit). **Recommend** one placeholder unit so display offsets
  are well-formed and layout gets an object run; intrinsic width stays the
  renderer's job.

### 3.4 Who builds it

- A. Pure `kern_core::display::DisplayMap::build(source: &str, pieces: &[DecorationPiece])`.
  **Recommend**: no Windows dependency, directly testable, one implementation
  shared by the layout lane and the UI.
- B. Layout-lane adapter builds it. **Reject**: duplicates the unit logic, and
  the byte/UTF-16 bug class already bit KU-win-007.

`DecoratedBlock` assembly (rebase, revision, metadata) can live in an adapter
crate if core should stay lean; the mapping function belongs in core.

### 3.5 Viewport laziness and staleness

`decorate_viewport(index, visible: Range<usize>, reveal)` or the renderer
iterating `decorate_block` over visible blocks plus a margin; never decorate
the whole document. The height summary maps scroll offset to block. Workers
tag results with `(block_id, revision)`; the UI discards stale ones. The
display map is per block and small; the cache bounds memory.

### 3.6 What must not be in it

Fonts, widths, DPI, wrapping, widget intrinsic sizes, colors/theme, resolved
paths, async handles. It is a unit mapping plus semantic metadata, not layout.

## 4. Conformance corpus + mutation gate

### 4.1 Corpus

The spec JSON already exists: `test-fixtures/spec/commonmark-0.31.2.json`
(652 examples) and `gfm-0.29.0.gfm.13.json` (670). Each example is a
standalone document; decorate it as its own `BlockIndex`. `serde_json` is
already in the workspace lock through `kern-bench`; add it as a kern-core
dev-dependency only if the windows workspace dependency policy allows.

### 4.2 Properties over all 1322

Move the helpers from `tests/block_decoration.rs` into a shared
`tests/support/mod.rs` and assert:

- tiling per block;
- role grammar (already);
- `HiddenBlock` never covers a pulldown `Text`/`Code`/`InlineHtml` byte
  (already for generated docs; extend to the spec corpus);
- definition spans are never revealed;
- **reveal closure**: for every caret, hidden block claims are exactly the
  non-definition claims on the caret's line; inline revealed nodes are exactly
  the ancestor chain;
- **determinism/idempotence**: two calls are identical; piece ranges are
  stable across all carets (image widget exception pinned);
- **visible-text reconstruction**: non-hidden pieces concatenated equal the
  source minus hidden ranges (a tiling consequence, but assert it against an
  independent mask);
- **UTF-16 round trip** once `DisplayMap` exists;
- edge documents: CRLF, no trailing newline, empty, astral.

### 4.3 Goldens

- Curated subset, not all 1322: one example per spec section, every example
  whose decoration contains `Hidden`/`HiddenBlock`/`Widget`, and a
  hash-sampled cap (~150-250 records total).
- JSONL, block-relative ranges, semantic names (`text`, `hidden`,
  `hidden_block`, `widget`), styles as sorted names, roles by name, widget
  payloads as JSON - never `{:?}` with `Arc` addresses.
- Do not serialize node indices or absolute offsets: they renumber/shift on
  any parse change. For an inline `Hidden` owner, omit it or store
  `{kind, range}`.
- One directory per spec version; `UPDATE_GOLDENS=1` regenerates; a golden
  diff must be explainable in review. Include the source markdown and block
  kind per record so each record is self-contained.

### 4.4 Mutation testing

- `cargo-mutants` scoped to `decoration.rs` and the tree-building half of
  `inline.rs`; exclude tests. Record the tool as optional maintainer tooling in
  the dependency/tooling policy.
- PR gate: `--in-diff` (changed lines only) if runtime is acceptable; full run
  nightly.
- High-value mutants: caret `<=` vs `<`; claim priority ordering; the `dim`
  branch; `subtract`/`merge_ranges` boundaries; `Definition` merging;
  `definition_line_range` whitespace; table backtick state; `subtract_widgets`;
  `overlay`'s claim index; child-vs-content precedence in `segments`.
- Surviving mutants are either a test gap (fix) or equivalent (document why
  in the unit report). Do not exclude without a reason.

### 4.5 Shrinking and replay

- The seeded generators print a seed at best. Add
  `document_from_seed(seed) -> String` as a pure function plus
  `KERN_FUZZ_SEED`/`--replay` support so any failure is reproducible.
- Add a minimal shrinker over the document string: greedy line deletion, then
  char-range deletion, while the property still fails; deterministic and
  capped. `proptest` is an option only if the windows workspace policy accepts
  the dependency - shrinking the *seed* is not enough because the generator is
  not injective.
- Every shrunk failure becomes a named regression test with the exact
  document inline (the convention already used in `inline.rs` for seed
  `0xFEED_5EED`).

### 4.6 CI split

PR: unit + spec properties + goldens + `--in-diff` mutants. Nightly: full
mutants, full fixture sweep, long fuzz with shrinking. Golden regeneration
stays manual.

## 5. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework.

| Rank | Unit | Impact | Effort | Risk | Notes |
|---|---|---:|---:|---:|---|
| 1 | **Decoration conformance corpus + mutation gate** | 4 | 2 | 1 | Spec JSON is already in the repo; builds the shared harness and goldens every later decoration change reuses. |
| 2 | **Viewport display-map adapter (UTF-16, lines, atoms, staleness)** | 5 | 3 | 3 | The parallel layout lane cannot proceed without the source<->display contract; section 3 is the sketch. |
| 3 | **Marker semantics polish** (TaskBox checked + ordered tasks, fence info/language, selection reveal, line-break rule) | 3 | 2 | 2 | Small user-visible gaps left by v2; one unit to avoid API churn. |
| 4 | **Tree cache (`Arc<InlineParse>`) + decoration bench metrics** | 3 | 2 | 2 | Prerequisite to decide the decoration cache; measure before building it. |
| 5 | **Table structure + code metadata** (`TableInfo`, `CodeBlockInfo`) | 3 | 3 | 2 | Enables real table layout and an honest pipe policy; needs parser-derived cells/alignment. |
| 6 | **Decoration skeleton cache** | 3 | 3 | 2 | Only if the bench says decoration is hot; design in section 2. |
| 7 | **Break nodes + CR hiding** | 2 | 1 | 1 | Small correctness fix with a layout payoff. |
| 8 | **Rich widgets (math via `ENABLE_MATH`, mermaid, checkbox)** | 4 | 4 | 4 | Parser options and cross-block math decisions; renderer dependencies. |
| 9 | **Thematic break / HTML policy** | 2 | 1 | 1 | Small product decision, small code. |

### Recommended next 2

1. **Decoration conformance corpus + mutation gate.** It is cheap, locks the
   v2 contract before a renderer depends on it, pays for itself on every later
   decoration change, and produces the shared test-support and golden
   infrastructure that the display map and widget units reuse.
2. **Viewport display-map adapter.** It is the only contract the parallel
   layout lane cannot build around; writing `DisplayMap` in core now forces
   the units, affinity, and reveal-stability decisions before the cache or
   widgets add more piece kinds.

Runner-up: **marker semantics polish**. If product wants the WYSIWYG feel
sooner, do it as one small unit before the display map freezes its entry
kinds; the TaskBox payload and code-info split are the two items the display
map would otherwise have to carry later.

### Rejected ideas, collected

- Sentinel `marker_of` values for block markers (v2 plan already rejected).
- A parallel block-decoration list beside the inline one.
- Caching final pieces by caret offset or by line bucket.
- Absolute ranges in a cache key (kills suffix hits).
- Hiding table pipes before `TableInfo` exists.
- A task-checkbox widget without block-widget reveal machinery.
- Trusting `DefinitionMap::fingerprint()` alone as a cache-key input.
