# KU-win-008 refinement ideas - decoration model v1

Advisory brainstorm for the decoration lane. Nothing here is committed scope.
Each section states the gap, the options, and a recommendation; tags mean
**Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

The v1 contract is treated as fixed: one ordered, exactly-tiling piece list per
block; `Hidden` is the only source removed from display; the caret only flips
marker pieces; ranges are UTF-8 byte offsets into the document.

## 0. Where v1 stands and what v2 must not break

v1 (`windows/crates/kern-core/src/decoration.rs`) is an inline-only walker: it
turns an `InlineParse` plus a block range into `Text` / `Hidden` / `Widget`
pieces. Everything outside an inline construct is plain `Text` - container
markers, heading hashes, bullets, task boxes, table alignment rows and reference
definitions included (documented limitation in `build/report.md`).

Invariants worth keeping in every later version:

1. **One list, exact tiling.** The renderer zips pieces; a second parallel
   "block decoration" list would force it to merge two partitions and would
   make the text property untestable as stated.
2. **Hidden is exactly the source removed from display.** Concatenating the
   non-hidden pieces reproduces the source minus hidden ranges. This is the
   property that makes every hiding decision auditable.
3. **Caret moves flip marker pieces only.** Piece ranges must not move when the
   caret moves; only `Hidden` <-> `Text { MARKER }` may change.
4. **Byte offsets are canonical in the core.** Char offsets stay in
   `BlockIndex`; UTF-16 stays at the renderer boundary.
5. **Pure core.** No windows, fonts, bitmaps, files or async handles in
   `kern-core`.

## 1. Block-level hiding

### 1.1 The gap

`decorate(parse, block_range, caret)` (`decoration.rs:151`) has no access to the
`Block`, the block source text, the container path or the definition map. Block
syntax therefore decorates as `Text { EMPTY }`. Reference definitions are the
worst case: a `[ref]: /url` block is fully displayed today, and definitions can
also live inside paragraph blocks (`definitions.rs:60-75`), so a whole-block
rule would not be enough even if the block kind were passed in.

### 1.2 Entry point

**Recommend** a new top-level entry point and keep `decorate` as the inline
primitive:

```rust
pub fn decorate_block(
    index: &BlockIndex,
    block_index: usize,
    reveal: Reveal,
) -> Vec<DecorationPiece>;

pub enum Reveal {
    None,
    Caret(usize),                 // absolute byte offset
    Selection(Range<usize>),      // later; both endpoints reveal
}
```

`decorate_block` converts the block's char range to bytes once (today every
caller repeats this: `tests/decoration.rs:29-34`), gets the definitions and the
inline tree, then overlays block markers. `decorate` stays public for tests and
for callers that already hold a parse.

Add `BlockIndex::block_byte_range(block_index) -> Option<Range<usize>>` so the
char/byte conversion lives in one place.

### 1.2.1 Marker identity

Four shapes were considered:

- **A. Sentinel `marker_of`** (`usize::MAX - role`). **Reject.** It is
  type-unsafe, breaks the "marker_of indexes `InlineParse::nodes`" invariant,
  and any code that indexes with it (the renderer may) can panic.
- **B. New piece variant** `HiddenBlock { role: BlockMarkerRole, line: u32 }`.
  **Recommend for v2.** Additive: existing `Hidden { marker_of }` and every
  current test stay untouched, and block markers get the metadata they need
  (role for theming/diagnostics, line for line-scoped reveal).
- **C. Unified `MarkerRef::{Inline(usize), Block { role, line }}`** inside
  `Hidden`. Cleaner long-term, but it rewrites every match now. **Option** once
  a third marker origin (widget chrome?) appears.
- **D. Parallel block-decoration list.** **Reject** - violates invariant 0.1.

`line` belongs in the identity: it prevents merging a multi-line marker run
into one piece, which would make line-scoped reveal impossible to apply without
splitting pieces (and would break invariant 0.3).

### 1.3 Where marker ranges come from

Three sources, in increasing order of coupling:

- **A. Re-scan the block slice in `decoration.rs`.** Self-contained and easy to
  iterate on, but duplicates the container-matching logic in
  `block_index.rs` (`Scanner::process`, `block_index.rs:548`), including lazy
  continuation and tab handling. Divergence would be a correctness bug.
- **B. Record marker ranges during the block scan.** Single source of truth,
  incremental reparse updates them for free, but `Block` grows a
  `Vec<MarkerRange>` (memory on a 3.8 MB fixture) or needs a side table keyed by
  block id, and block equality/tests churn.
- **C. Extract a shared line-prefix matcher** from `Scanner` (a pure
  `match_line_prefix(line, containers) -> (content_start, matched)`) and use it
  from both the scanner and the decoration pass. **Recommend.** No duplicated
  edge-case logic, no per-block memory, and the second scan only runs for
  visible blocks.

Definitions are not a scan problem: `pulldown-cmark`'s `LinkDef` already carries
the full `span` (`parse.rs:1886`), and `DefinitionMap` currently keeps only
`span.start` for ordering/attribution (`definitions.rs:142-155`). **Recommend**
adding `span: Range<usize>` (and, if cheap, `dest_span`/`title_span`) to
`Definition`; the map is rebuilt only on edit, and this is the exact range a
definition-hiding piece needs.

Table delimiter rows: a `BlockKind::Table` block's second line is the delimiter
by construction (the scanner already required header cell count == delimiter
cell count, `block_index.rs:427-431`). Fence lines are the first/last lines of a
`FencedCode` block. Heading markers are on the heading's first line (ATX) or the
underline line (setext). No parser changes needed.

### 1.4 Roles and dispositions

**Recommend** a role enum plus an explicit disposition, rather than hardcoding
"hide" in the walker:

```rust
pub enum BlockMarkerRole {
    Quote,
    ListBullet { ordered: bool },
    TaskCheckbox { checked: bool },
    HeadingHash,        // opening run
    HeadingClose,       // optional closing run
    SetextUnderline,
    Fence,              // opening or closing run
    CodeInfo,           // info string / language
    TableDelimiterRow,
    TablePipe,
    ReferenceDefinition,
    CarriageReturn,
}

pub enum MarkerDisposition {
    Hide,               // zero width
    Dim,                // Text { MARKER }
    Widget(WidgetKind)  // replaces the source
}
```

| Role | Typical disposition | Reveal |
|---|---|---|
| `Quote` `>` + space | Hide (renderer draws the bar from `container_path`) | caret line |
| List bullet | Hide or `Widget(ListBullet)` | caret line |
| Ordered number | Dim / keep - it is meaningful | caret line |
| Task checkbox | `Widget(TaskCheckbox { checked })` | caret in range |
| ATX `#` run, closing run | Hide | caret line |
| Setext underline | Hide | caret in span |
| Fence runs | Hide (code content keeps a code-block style) | caret line |
| Code info string | Dim or `Widget(CodeLanguage)` | caret line |
| Table delimiter row | Hide | caret line |
| Table pipes | Keep, or Dim | caret line |
| Reference definition | Hide | caret in span |
| Thematic break | Hide + `Widget(ThematicBreak)` (otherwise the line vanishes) | caret line |
| `\r` | Hide always | never |

Disposition as data matters because "hide the bullet" and "draw a bullet glyph"
are product/theme choices, while tiling is a model invariant. The caret reveal
always overrides to `Text { MARKER }` (same rule as inline markers).

Two concrete findings that shape this:

- `Event::TaskListMarker(bool)` is currently ignored by the inline fold
  (`inline.rs:337-408`, the `_ => {}` arm), so the checkbox bytes are plain
  visible text and the checked state never reaches the model. Either add an
  `InlineKind::TaskMarker` in the fold (range + checked) or re-detect in the
  block pass. The fold event already carries both, so using it is cheaper and
  avoids a second source of truth.
- `Event::HardBreak` ranges include the marker bytes: two trailing spaces or
  the backslash plus the newline (verified in `pulldown-cmark` 0.13.6
  `firstpass.rs:817-880`). `inline.rs:399-401` pushes the whole range as
  content, so the two spaces / backslash are displayed today. **Recommend**
  `InlineKind::HardBreak` / `SoftBreak` nodes with content = the newline only
  and the prefix as marker. This also gives layout an explicit break kind
  (section 4).
- `\r` is part of block ranges (block ranges run to the next line start) and is
  currently text. Hide it as `CarriageReturn` so the renderer never lays out a
  CR glyph.

### 1.5 Composition with inline pieces

**Recommend** an overlay, not a second walker:

1. Inline decoration produces an exact tiling of the block.
2. Block claims (`range`, `role`, `line`, priority) are computed and made
   disjoint by priority (definition span > container prefix > table row).
3. Each inline piece is split at claim boundaries; claimed subranges become
   `HiddenBlock` (or revealed marker text), the rest keep their inline kind.
4. Widgets are never split by a claim: if a claim intersects a widget range
   (should not happen today), the widget wins and the claim is trimmed, with a
   debug assertion.

Tiling is preserved by construction (only splitting and relabeling). Merging
rules: `HiddenBlock` merges only with the same role on the same line; never
across lines, never with inline `Hidden`.

### 1.6 Caret reveal rules

- Inline markers: keep the current closed interval `start <= caret <= end`
  (`decoration.rs:216-218`). It reveals both neighbors at a shared boundary;
  that is the current pinned behavior and should not change silently.
- Line markers (quote, bullet, heading, fence, table row): reveal only when the
  caret is on **that line**, not anywhere in the block. A 100-line blockquote
  must not reveal 100 `>` markers.
- Multi-line spans (definitions, setext underline): reveal when the caret is
  inside the span.
- Widgets: reveal source when the caret is inside the widget range (current
  image behavior, `decoration.rs:220-225`).
- **Open:** caret at the newline between two lines. Pick an affinity and pin it
  with a test; do not leave it to `<=` accidents.
- **Option:** selection reveal (`Reveal::Selection`). A selection touching a
  marker should reveal it, otherwise deleting a hidden marker is impossible.

### 1.7 Unit discipline

There are three offset spaces in play: `Block.range` is **char** offsets
(`block_index.rs:92-110`), decoration is **byte** offsets, and the rope offers
**UTF-16**. Every unit so far has been bitten by this (`cache.rs:21-35`
documents the byte-start key bug). **Recommend**:

```rust
impl BlockIndex {
    pub fn block_byte_range(&self, block_index: usize) -> Option<Range<usize>>;
}
impl TextBuffer {
    pub fn byte_to_utf16(&self, byte: usize) -> usize; // wraps byte_to_char + char_to_utf16
    pub fn utf16_to_byte(&self, utf16: usize) -> usize;
}
```

and a doc comment on every new API stating its unit.

### 1.8 Block styles

`StyleSet` is a u16 with 7 of 16 bits used (`decoration.rs:47-98`). Do **not**
encode heading levels in it: a block is one leaf, so block-level style (heading
level, quote depth, code block) is uniform over the block and belongs on the
`Block`/`DecoratedBlock`, not on every piece. Reserve bits only for properties
that actually vary per piece inside one block: `CODE_BLOCK` content,
`TABLE_CELL`, maybe `TABLE_PIPE`. The renderer gets heading level from
`BlockKind::AtxHeading(level)`.

## 2. Widget payloads

Guiding rule: **the decoration model carries the source identity, the resolved
semantic target and the raw payload; the renderer resolves bytes, layout and
paint.** Corollary: if it replaces source visually, it is a `Widget`; if it
refines how the remaining text is laid out, it is metadata/`BlockStructure`.

### 2.1 Image (already v1)

Current payload `Image { destination, title, alt }` is the right shape. Two
improvements:

- `image_widget` finds the `LinkInfo` by scanning all links for a range match
  (`decoration.rs:305-321`): O(links) per image and fragile. **Recommend**
  storing `link: Option<usize>` on the image `InlineNode` (or a range -> link
  index map built once).
- The payload drops `def_epoch` even though `LinkTarget::Reference` carries it.
  If a definition changes destination, the widget payload changes anyway, but a
  renderer asset cache keyed by destination alone cannot tell a re-resolution
  from a rename. **Option:** include `def_epoch: Option<u64>` (or a reference
  label) for invalidation.

The renderer resolves destination -> path/URL -> bytes -> bitmap, handles
relative paths against the document, and caches by `(destination, epoch)`. None
of that belongs in `kern-core`.

### 2.2 Math

`pulldown-cmark` 0.13.6 already supports `Options::ENABLE_MATH` with
`Event::InlineMath` / `Event::DisplayMath` (verified in the vendored crate). So
math does not need a custom parser - but it does need care:

- If math is enabled and `inline.rs` keeps ignoring those events, math stays
  plain text and its range is not added to the `raw` list, so backslashes inside
  TeX would be mis-read as Markdown escapes. **Any** enable-math change must
  handle the events in the fold in the same commit.
- Payload: `Math { tex: Arc<str>, display: bool }`. Renderer resolves TeX to
  layout/bitmap; no math engine in core.
- **Open:** display math can span block boundaries while the inline parse is
  per block. Decide whether display math is limited to one block, or pre-joined
  at the block level. Do not enable math until this is decided and the spec
  goldens are re-recorded.

### 2.3 Mermaid

A fenced code block with info string `mermaid` is block-level. Payload:
`Mermaid { source: Arc<str> }` (or a source range). The renderer runs the
diagram pipeline and caches by source hash; decoration only says "this block is
a mermaid atom when the caret is outside". The info string is available in
`Tag::CodeBlock(CodeBlockKind::Fenced(info))` during the existing fold, so no
extra parse is needed.

### 2.4 Code block chrome

Not an atom: a code block should stay selectable/editable text. **Recommend**
hiding only the fence runs, exposing `language: Option<Arc<str>>` as block
metadata, and adding `StyleSet::CODE_BLOCK` for the content. The copy button,
line numbers, background and theme belong to the renderer. If a language badge
is wanted, it can be a small `Widget(CodeLanguage { language })` over the info
string range.

### 2.5 Tables

A table is not a widget if cells stay editable. **Recommend** `TableInfo` as
block structure, not a widget:

```rust
pub struct TableInfo {
    pub alignments: Vec<Alignment>, // pulldown Tag::Table already carries them
    pub rows: Vec<TableRow>,        // source ranges
    pub cells: Vec<Vec<Range<usize>>>,
}
```

Hide the delimiter row; expose alignment and cell ranges so layout can measure
columns. Column widths are computed by the renderer from measured cell content,
never by decoration. A whole-table widget is fine only for a read-only preview
mode.

### 2.6 Thematic break / HTML

A thematic break must not be hidden with nothing: hide the source and emit a
`Widget(ThematicBreak)` (or a block-level `HorizontalRule` structure) so the
renderer can draw the rule. HTML blocks are content today; keep them visible
(or `Widget(Html)` later) rather than pretending they are Markdown syntax.

### 2.7 Payload representation

- Small, immutable strings (`destination`, `alt`, `language`) can be `Arc<str>`
  so cached skeletons and renderer caches share them.
- Large raw payloads (mermaid source, TeX) are a trade-off: a `Range<usize>`
  avoids copying but ties the payload to the document lifetime; `Arc<str>` is
  self-contained and survives edits. **Recommend** `Arc<str>` for anything the
  renderer keeps asynchronously, `Range` only for cheap re-slicing.
- Expose `WidgetKind::cache_key() -> u64` (variant tag + payload hash) so the
  renderer asset cache and any decoration cache agree on identity.

### 2.8 What must never be in the model

Decoded bitmaps, SVG/TeX layout, font metrics, column widths, colors/theme,
resolved file paths, async handles, or render results. Those are renderer
caches keyed by the widget's semantic payload.

## 3. Decoration cache

### 3.1 Prerequisite: there is no tree cache yet

`InlineCache` stores `Arc<[InlineSpan]>`, not `InlineParse` (`cache.rs:13-19`,
`67`). A caller that wants decorations must call `parse_inline_tree`, which is
uncached - so "decorate per frame" currently pays a full inline parse per
block. The tree cache is a bigger win than the decoration cache:

- **Option A:** change `InlineCache` to store `Arc<InlineParse>` and add a
  spans accessor derived from it. Requires touching `kern-bench` call sites.
- **Option B:** add a separate `ParseCache` next to it with the same key.
- **Recommend** A when `kern-bench` is in scope; it avoids two caches that can
  disagree. Until then, do not build a decoration cache on top of an uncached
  parse.

### 3.2 Cache the skeleton, not the final output

```rust
pub struct DecorationSkeleton {
    pub pieces: Vec<SkeletonPiece>, // caret-independent
}
pub struct SkeletonPiece {
    pub range: Range<usize>,        // block-relative if rebased
    pub kind: SkeletonKind,        // Text { styles } | Hidden | Widget | HiddenBlock
    pub reveal: Option<RevealId>,   // inline node / block marker line / definition
}

pub fn apply_reveal(
    skeleton: &DecorationSkeleton,
    reveal: &RevealSet,
) -> Vec<DecorationPiece>;
```

Rationale: caret changes are cheap flips; the final `Vec` churns every frame
and allocates widget strings. A shared `Arc<[SkeletonPiece]>` plus a small
`RevealSet` (sorted node ids + block lines) lets the renderer apply reveal
without cloning the world.

### 3.3 Key design

For the skeleton, mirror `InlineCache`:

```text
(block_id, content_hash, start_byte, definitions_fingerprint, DECORATION_VERSION)
```

- `content_hash` already covers container markers (raw block slice,
  `block_index.rs:99-107`), so the block marker ranges need no extra key input.
- `definitions_fingerprint` covers cross-block link resolution and definition
  spans.
- `DECORATION_VERSION` is separate from `INLINE_PARSER_VERSION`.
- **Recommend** storing pieces block-relative and rebasing on read. Then
  `start_byte` leaves the key and the documented suffix-miss limitation of
  `InlineCache` (`cache.rs:45-53`) disappears for decorations: a length-changing
  edit only shifts the block offset, it does not change the skeleton.
- **Option (refinement):** per-block definition dependency = hash of the epochs
  of labels this block actually references (`InlineParse::links`), so editing an
  unrelated definition does not invalidate every block. Global fingerprint is
  the conservative v2 default.

### 3.4 Caret bucket? No - use the exact reveal set

The exact equivalence class for caret-dependent output is the **reveal set**:
the ancestor chain of the innermost inline node containing the caret, plus the
block-marker lines containing it. Two carets with the same set produce
byte-identical output. A numeric caret bucket, or a line bucket, is wrong for
inline constructs: a line bucket would reveal every construct on the paragraph
line. If final pieces are ever cached, key by `(skeleton_key, RevealSet)`, not
by a bucket. But prefer applying reveal per frame (O(pieces), no allocation
beyond the output).

### 3.5 Recompute per frame?

Decision rule, not a guess: add bench metrics first - `decorate_ms` per block,
`reveal_ms`, and a cached/uncached sweep over the fixture. Decoration is a
linear walk over an already-cached parse; for a viewport of a few hundred
blocks it may well be below the noise floor. If decorate+reveal for a viewport
is well under ~1 ms, **skip the decoration cache** and spend the effort on the
tree cache. If it is not, the skeleton cache above is the design.

### 3.6 Memory

Same policy as `InlineCache`: bounded map, clear-on-full. Widget payloads are
`Arc<str>` so skeleton entries share strings with renderer caches. Bounded
entries, not bounded bytes - document that.

## 4. Viewport layout + UTF-16 mapping (what the decoration model must expose)

Key insight: DirectWrite lays out the **display string**, not the source. After
hiding markers, source UTF-16 offsets and display UTF-16 offsets diverge. The
contract the layout lane needs is a mapping between source bytes and display
UTF-16 units, not merely "UTF-16 ranges".

### 4.1 Interface sketch

```rust
pub struct DecoratedBlock {
    pub block_id: u64,
    pub revision: u64,             // discard stale worker results
    pub source: Range<usize>,      // absolute bytes
    pub pieces: Arc<[DecorationPiece]>,
    pub display: DisplayMap,
}

pub enum DisplayEntry {
    Text { source: Range<usize>, display: Range<usize> }, // display = UTF-16 units
    Widget { source: Range<usize>, object: usize },
    Hidden { source: Range<usize> },                      // zero display units
}

pub enum Affinity { Before, After }

impl DisplayMap {
    pub fn source_to_display(&self, source: usize, affinity: Affinity) -> usize;
    pub fn display_to_source(&self, display: usize) -> usize;
    pub fn display_len_utf16(&self) -> usize;
}
```

### 4.2 What must be exposed, and why

1. **Display map (above).** Layout builds the display string by concatenating
   `Text` entries and inserting object placeholders for `Widget`s. Hidden
   entries contribute zero units. The affinity parameter matters when the
   source offset is inside a hidden marker (caret on `**`): map to the content
   boundary before or after, and reveal will later turn the marker into text.
2. **Line segmentation.** Optional but useful for height summaries and viewport
   clipping; `TextBuffer::line_range` already excludes `\r`
   (`buffer.rs:143-164`). If `\r` is hidden (section 1.4), layout never sees it.
3. **Break kind.** `SoftBreak` vs `HardBreak` (and the hidden trailing spaces /
   backslash) must be distinguishable; DirectWrite needs to know whether the
   newline is a mandatory break. Today both are plain content
   (`inline.rs:399-401`).
4. **Style bits per piece**, not fonts or colors. The renderer maps
   `StyleSet` to DirectWrite fonts/effects; heading level, quote depth and code
   language come from the block.
5. **Widget atomicity.** `is_atom()`, object index, and the semantic payload.
   Intrinsic size is resolved by the renderer (image size, math layout, mermaid
   SVG); decoration must not guess it. If a widget changes size asynchronously,
   the block's height summary must be invalidated - expose the widget cache key
   so the layout lane can key its size cache.
6. **Staleness.** `(block_id, revision)` on every `DecoratedBlock`; workers
   return results that the UI discards if the revision moved. The architecture
   already requires version-tagged worker results (`wiki/windows-rewrite.md`).
7. **Send + Sync owned data.** No `&BlockIndex` in the result, no interior
   mutability; `Arc` snapshots so layout threads can hold them.

### 4.3 Units at the boundary

`TextBuffer` already has `char_to_utf16` / `utf16_to_char`
(`buffer.rs:180-191`). Add `byte_to_utf16` / `utf16_to_byte` wrappers (or do the
composition in the adapter) and keep the core rule: bytes inside, UTF-16 only
in `DisplayMap` and the UI adapter. A per-block `DisplayMap` is built in one
linear pass over the pieces - no rope scans per piece.

### 4.4 Viewport laziness

Decoration must stay per block: `decorate_viewport(index, block_range, reveal)`
or simply the renderer iterating `decorate_block` over visible blocks plus a
margin. Never decorate the whole document. The skeleton cache makes repeated
scroll passes cheap; blocks outside the cache bound are simply re-decorated.

## 5. Conformance

### 5.1 The spec corpus already exists in the repo

`test-fixtures/spec/commonmark-0.31.2.json` (652 examples) and
`test-fixtures/spec/gfm-0.29.0.gfm.13.json` (670 examples). The integration
tests already locate `test-fixtures` from the crate ancestors
(`tests/decoration.rs:19-26`), so no new paths or fixtures are needed. Add
`serde_json` as a dev-dependency of `kern-core` (it is already in the
workspace lock through `kern-bench`).

### 5.2 Golden decoration snapshots

Snapshot the decoration, not the HTML: for each example, for each block, at
sampled carets (None, block start/end, each node start/end, a few random
boundaries), serialize a compact, semantic record:

```text
commonmark-0.31.2 #42 (Emphasis) caret=None
block 0 Paragraph 0..9
  Text EMPTY    "a "
  Hidden        "*"
  Text EMPHASIS "b"
  Hidden        "*"
```

Rules that keep the goldens reviewable:

- Serialize **block-relative** ranges or just the source substring plus kind;
  never absolute offsets or node indices (they renumber on any parse change).
- Widgets as JSON payloads, not debug strings with `Arc` addresses.
- One file per spec/section, or JSONL; `UPDATE_GOLDENS=1` regenerates.
- **Recommend** goldens over a deterministic curated subset (one example per
  section plus every example whose decoration contains a `Hidden` or `Widget`,
  hash-sampled if needed) and property assertions over all 1322 examples. Full
  goldens for all 1322 will be huge and reviewed by nobody.
- The decoration dump already prototyped in `.swarm/scratch/KU-win-008/` is a
  good starting serializer; promote a stable version into the test harness.

### 5.3 Invariants over the full corpus

Extend the current tiling/text property with:

- **Ownership:** every `Hidden` byte lies inside exactly one owner (an inline
  node's marker region or a block claim); no hidden byte outside known syntax.
- **Widget iff caret outside:** widget ranges equal image/math/mermaid node
  ranges when the caret is outside, and are absent (source revealed) when
  inside.
- **Reveal closure:** caret inside a node reveals it and every ancestor; caret
  on a line reveals exactly that line's block markers.
- **Determinism / idempotence:** decorating twice yields identical pieces;
  merge rules are canonical.
- **UTF-16 round trip:** for every piece boundary, `source -> display ->
  source` is the identity (with affinity pinned for hidden positions).
- **Differential:** every `pulldown-cmark` `Text`/`Code` event range is covered
  by `Text` pieces or a widget, never by `Hidden` (hidden bytes must be syntax
  the parser itself identified).
- **Edge documents:** CRLF, no trailing newline, empty block, one-byte block,
  astral-plane characters.

### 5.4 Mutation testing

`cargo-mutants` on `decoration.rs` (and the tree-building parts of `inline.rs`)
is cheap insurance: the caret `<=` vs `<`, `union` vs `of_kind`, the merge
conditions, and the own-region subtraction are exactly the kind of code that
tests can silently under-specify. Scope by file and timeout; document surviving
equivalent mutants in the unit report. Run it per-PR if fast enough, otherwise
nightly.

### 5.5 Shrinking and replay

The seeded fuzzers print a seed but have no shrinker. Add a replay helper
(seed -> input) and either a simple char/line shrinker or `proptest` as a
dev-dependency. Every fixed fuzz failure becomes a named regression test, the
way `inline.rs:921` (seed `0xFEED_5EED`) already does.

## 6. Next units ranked

Scores are 1-5 (impact = product/architecture value, effort = cost, risk =
chance of subtle bugs or rework).

| Rank | Unit | Impact | Effort | Risk | Notes |
|---|---|---:|---:|---:|---|
| 1 | **Block-level decoration v2** | 5 | 3 | 3 | Largest WYSIWYG gap; needs definition spans, `decorate_block`, shared prefix matcher, line-scoped reveal. |
| 2 | **Decoration conformance corpus + mutation gate** | 3 | 2 | 1 | Spec JSON already in repo; cheapest way to lock semantics before a renderer depends on them. |
| 3 | Tree cache (`Arc<InlineParse>`) + decoration bench metrics | 4 | 2 | 2 | Prerequisite for any per-frame budget claim; measure before caching decorations. |
| 4 | Viewport display-map adapter (UTF-16, lines, atoms, staleness) | 5 | 3 | 3 | High impact but belongs with the parallel layout lane; sections 4.1-4.3 are the contract. |
| 5 | Table structure + code metadata (`TableInfo`, `CodeBlockInfo`) | 3 | 3 | 2 | Needs table cell ranges and alignment; enables real table layout. |
| 6 | Rich widgets (math via `ENABLE_MATH`, mermaid, checkbox) | 4 | 4 | 4 | Parser-extension and cross-block math decisions; renderer dependencies. |
| 7 | Break nodes + CR hiding | 2 | 1 | 1 | Small correctness fix with a layout payoff. |
| 8 | Thematic break / HTML policy | 2 | 1 | 1 | Small product decision, small code. |

### Recommended next 2

1. **KU-win-009 - Block-level decoration v2** (section 1). It is the largest
   remaining functional gap: until `#`, `>`, bullets, checkboxes, table
   delimiters and definitions hide/replace, the editor is not WYSIWYG no matter
   how good the inline model is. Fold in: `Definition.span`,
   `decorate_block`, `BlockIndex::block_byte_range`, `HiddenBlock` role enum,
   line-scoped reveal, and spec-corpus property tests.
2. **KU-win-010 - Decoration conformance corpus + mutation gate** (section 5).
   The model is about to grow block syntax, widgets and a display map; pinning
   the semantic snapshots and mutation coverage now is the cheapest point in
   the program's history to do it. It also produces the regression corpus that
   every later decoration change needs.

Runner-up: if the renderer lane needs the layout contract before the
conformance work, swap #2 for the **viewport display-map adapter** (section 4);
it is the only item the parallel layout lane cannot build around.
