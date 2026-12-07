# KU-win-005 refinement: block model v2 + inline spans

Advisory brainstorm for the next pass on `windows/crates/kern-core/src/inline.rs` (and the
block-model pieces it leans on). Nothing here is a verdict on the completed unit: the build
report shows all ACs green, span invariants hold on the fixture, and the inline benchmark is
0.248 ms p50 for 200 blocks. This document is about what the current model cannot express yet,
two defects found by reading the folding code, and what to build on top.

## 0. Verdict in one paragraph

The flat, ordered, non-overlapping span partition is a good **rendering invariant** but the
wrong **renderer API**. It is a projection of the inline tree: it loses pairing between the
pieces of one construct, it does not separate a construct's delimiters from its content, and it
carries no payload (link destination, code content, image src, escaped char). The two
concrete consequences are that a decoration layer has to re-parse delimiter text to know what
to hide, and that cross-block reference links are not links at all today. Recommended shape:
keep the partition as a derived view, add a per-block **node arena** plus **piece roles**
(`Open` / `Close` / `Content` / `Leaf`) and a payload, make cached results **block-relative**,
and add a document-scoped **reference-definition map** with per-label invalidation. Next two
units: (1) definition table + inline context/cache, (2) decoration model v1.

---

## 1. Span model for a WYSIWYG decoration layer

### 1.1 What the current model gets right

- **Non-overlapping is the right renderer invariant.** A decoration pass is one forward walk
  with no z-order, no interval union, and no per-byte attribution ambiguity
  (`inline.rs:9-25`).
- **Absolute document byte offsets** make `&document[span.range]` directly sliceable and give
  selection/decoration code a single coordinate space (`inline.rs:22-25`, `81-89`).
- **Splitting a parent around a child** keeps every kind visible in the partition
  (`own_regions`, `inline.rs:300-322`).
- **Escapes as leaves** with a raw-region skip list is a pragmatic answer to pulldown not
  emitting escape events (`inline.rs:146-159`, `324-363`).

### 1.2 Where the partition is lossy

**(a) Pairing is implicit.** `**a *b* c**` yields `Strong 0..4`, `Emphasis 4..7`,
`Strong 7..11` (test at `inline.rs:436-459`). Nothing says the two Strong spans are one
construct. A renderer that hides "the first and last delimiter of each span" hides `a ` and
` c` too, because `0..4` is a *region* of Strong (`**a `), not the construct. The same node can
also appear as several spans (`***x***` → `Em 0..1`, `Strong 1..6`, `Em 6..7`), so a span is
not a unit that maps to open/close.

**(b) Delimiters are not distinguished from content.** Every span currently mixes markers and
text: `*em*` includes both `*`; `` `code` `` includes the backticks; `[x](u "t")` includes the
destination and title; `<https://x>` includes the angle brackets; `\*` covers both bytes. The
decoration layer needs to hide `*`, `**`, `` ` ``, `[`, `](...)`, `<`, `>`, `\` while keeping
the content, and needs the code span's CommonMark space-stripping rule applied to content.

**(c) No payload.** A `Link` span cannot tell the UI where it points, an `Image` span has no
src/alt/title, a `Code` span has no content range, an `Escape` has no escaped char. Click,
hover, widget rendering and editing-in-place all need this.

**(d) Cross-block reference links are never links.** `parse_inlines` parses one block in
isolation (`inline.rs:81-89`). For

```markdown
[foo]

[foo]: /url
```

the `[foo]` block is parsed with no definition in scope, so pulldown emits plain text and the
result is an empty span list. The same applies to `[foo][bar]`, `[foo][]` and reference images.
This is the biggest correctness hole in the unit, and it is a document-scope problem, not an
inline-grammar problem.

**(e) Text gaps are unmodelled.** Plain text has no span by design, but neither do entity
references, inline HTML, soft/hard breaks. `&amp;` is worse than a gap: pulldown emits a Text
event whose source range is `&amp;` while its content is `&`, so a renderer that assumes
"source slice == rendered text" for gaps is wrong. Same for `\*` (covered by the escape span)
and code spans.

**(f) Widgets are not modelled.** `Image` is one opaque span even when its alt contains inline
content; math (`$...$`, `$$...$$`) is not parsed at all because the option set is explicit GFM
(`parser.rs:18-20`). A widget needs a source range to replace plus payload, and an opaque flag
so child decorations do not leak through.

**(g) Caching is blocked by absolute offsets.** `content_hash` is position-independent
(`block_index.rs:96-101`), but spans are document-absolute, so a cache keyed by hash cannot
reuse a result after a block moves. Cache values must be block-relative.

### 1.3 Recommended shape: flat pieces + node arena

Keep a flat ordered list for the renderer, but make each entry a *piece of a node*:

```rust
pub struct InlineNode {
    pub kind: InlineKind,
    pub full: Range<u32>,        // block-relative UTF-8 bytes
    pub parent: Option<u32>,
    pub payload: Payload,       // Link, Image, Code, Escape, Entity, Math, ...
    pub opaque: bool,           // image/math: do not emit child pieces
}

pub struct InlinePiece {
    pub node: u32,
    pub role: PieceRole,        // Open, Close, Content, Leaf
    pub range: Range<u32>,      // block-relative; ordered, non-overlapping
}

pub struct InlineResult {
    pub nodes: Vec<InlineNode>,
    pub pieces: Vec<InlinePiece>,   // the decoration command list
    pub text: Vec<Range<u32>>,      // gaps not owned by any construct (optional)
}
```

Invariants: pieces are sorted, non-overlapping, inside the block; every `Open` starts at its
node's `full.start`, every `Close` ends at `full.end`; a node's pieces are mutually disjoint;
child pieces lie inside the parent's content region (never inside a parent marker); every
`Open` has exactly one matching `Close` for the same node (except leaves).

Renderer:

```text
for piece in pieces:
  Open    -> hide/style marker, push style(kind)
  Close   -> hide marker, pop style
  Content -> emit styled source text
  Leaf    -> emit leaf (code/escape/entity/autolink/widget)
text gaps -> emit unstyled source text
```

Why this and not a pure tree: the renderer and layout consumer want one linear pass with good
locality; why not the current pure flat list: pairing, marker ownership and payloads have to
live somewhere, and re-deriving them at render time is a second parser.

### 1.4 Deriving markers and content

1. Walk the pulldown event stream with a stack, building nodes (`Start` pushes a node, `End`
   pops) and recording leaf ranges (`Text`, `Code`, `InlineHtml`, `SoftBreak`, `HardBreak`).
2. `own = full - child.full` (same as today's `own_regions`).
3. Subtract the recorded text/leaf ranges from `own`: what remains is delimiter bytes.
4. Allocate delimiters from the outside in. For a chain of nodes sharing the same opener
   offset (`***x***`), the outermost node takes its delimiter length first (`Emphasis` 1,
   `Strong` 2, `Strikethrough` 2), then the next. At the closer, allocate from the back.
5. Classify: bytes contiguous with `full.start` are `Open`, bytes contiguous with `full.end`
   are `Close`, the rest (outside child holes) is `Content`.
6. Leaf kinds get one `Leaf` piece; their payload carries the content range
   (code: inside the backtick run; escape: the escaped char; autolink: inside `<...>`).
7. Links need a small tail parse: `[label](dest "title")`, `[label][ref]`, `[label][]`,
   `[label]`. `Open = "["`, `Content = label`, `Close = rest`. Payload:
   `dest/title` strings plus best-effort source ranges, and `Option<DefId>` for references.
8. Images and math are `opaque`: emit only the `Leaf` piece and skip descendants.

### 1.5 Construct table

| Kind | Open marker | Close marker | Content | Payload |
|---|---|---|---|---|
| Emphasis / Strong / Strikethrough | `*`, `**`, `~~` run | matching run | source text | — |
| Code | backtick run | matching run | inner, space rule | `content: Range`, normalized text |
| Link (inline) | `[` | `](dest "title")` | label | dest, title, ranges |
| Link (reference / collapsed / shortcut) | `[` | `][ref]` / `][]` / `]` | label | resolved dest, `DefId`, ref label range |
| Image | `![` | `](...)` / ref tail | alt (opaque) | src, title, alt range |
| Autolink | `<` | `>` | URL/email | URL |
| Escape | `\` (one byte) | — | escaped char | `char` |
| Entity | — | — | decoded text | `value` |
| Inline HTML | — | — | raw | — |
| Soft / hard break | — | — | newline / `\` / spaces | `hard: bool` |
| Math (Kern extension) | `$` / `$$` | matching | body | `display: bool` |

`InlineKind` should become `#[non_exhaustive]` now, while the enum is small.

### 1.6 Source maps and offset hygiene

There are three units in play: block ranges are **chars**, inline spans are **bytes**, and
DirectWrite is **UTF-16**. `TextBuffer` exposes `char_to_byte` and `char_to_utf16`
(`buffer.rs:166-185`) but **not `byte_to_char`**, which is exactly what a span consumer needs
to map a byte span back to a char range for selection. Add `byte_to_char` (ropey has it) and
`byte_to_utf16`.

Recommendations:

- Introduce `CharIdx` / `ByteIdx` / `Utf16Idx` newtypes before this spreads further.
- `Block` should expose both `char_range` (today's `range`) and a derived `byte_range`, so
  inline and block APIs stop mixing units implicitly.
- Build a per-block `RenderMap`: sorted segments `(rendered_start, source_start, len,
  Visible | Hidden | Widget(source_range))`. Hidden markers are omitted; widgets collapse a
  source range to an atom. This gives caret/selection/hit-testing both directions for free,
  and it is derived from `InlineResult`, not from a second parse.
- Keep UTF-16 conversion at the layout boundary and derive lazily; do not cache UTF-16 offsets
  in blocks (a surrogate-pair delta differs from the char delta after edits).

---

## 2. Incremental inline parsing

### 2.1 Granularity: block only

Do **not** try to reuse spans inside an edited block. CommonMark emphasis matching uses a
delimiter stack over the whole block: inserting one `*` early can pair with a `*` late.
Reuse is safe only at block granularity, which `BlockIndex::apply_edit` already provides.
For a pathological 1 MB paragraph, a full inline reparse of that block is still ~3 ms by
extrapolation from the measured 0.25 ms / 200 blocks; acceptable for now, revisit only if a
real document hits it.

### 2.2 Cache key and storage

- Key: `(content_hash, parser_version, defs_fingerprint)`. The hash is already on `Block`
  (`block_index.rs:96-101`); identical blocks (repeated list items) then share one entry.
- Value: `Arc<InlineResult>` with **block-relative** offsets, plus `used_labels` (for
  definition invalidation) and the defs epoch snapshot.
- Store: a separate `InlineCache` (`HashMap<u64, Entry>` + LRU) rather than a field on
  `BlockIndex`, so the index stays a pure block model and the cache can be viewport-sized.
- Invalidation: an edit changes hashes; entries whose hash disappears are evicted lazily.
  Suffix blocks keep their hash, so they keep their cache entry even when their ranges shift.
- Memory: 84K spans over the fixture is ~2 MB at 24 bytes/span; a viewport-sized cache is
  negligible. `InlineSpan` can shrink to `u32` offsets later.

### 2.3 Reference definitions: the cross-block dependency

This is the one piece of document state an inline parse depends on.

- Build a `DefinitionMap` from `ReferenceDefinition` blocks. pulldown can do the parsing:
  after parsing a definition block, `OffsetIter::reference_definitions()` returns `RefDefs`,
  with `get(label)` / `iter()` and `LinkDef { dest, title, span }`
  (pulldown-cmark 0.13.6 `parse.rs:2043-2068`, `1883-1887`).
- Resolve forward/backward references while parsing a block with
  `Parser::new_with_broken_link_callback` (the callback receives `BrokenLink { span,
  link_type, reference }`), returning the destination/title from the map. Without this,
  `[foo]` in block 1 cannot know about `[foo]: /url` in block 9.
- Normalization must match CommonMark: Unicode case fold plus whitespace collapse. Reusing
  pulldown's `RefDefs` normalization is safer than a hand-rolled one. Decide duplicate-label
  precedence explicitly and test it.
- Definitions inside blockquotes/list items are still document-global; key on label only.
- Prerequisite: the block index only groups **single-line** definitions
  (`is_reference_definition`, `block_index.rs:1059-1070`); multi-line definitions need
  grouping first, and the definition block's own source ranges feed `LinkDef.span`.
- Invalidation: record the labels a block used (full, collapsed, shortcut, image) and a
  per-label epoch. On a definition add/remove/change, bump that label's epoch; a cache hit is
  valid only if every used label's epoch matches. Start with a global epoch if that is
  simpler; definitions change rarely, but typing inside one should not clear the whole cache.

### 2.4 Reuse outside the edited block

Already structurally available: the block index keeps the suffix and gives stable hashes.
The cache turns that into "only dirty blocks reparse inline". Add `BlockIndex::block_at(char
offset)` (binary search over sorted ranges) so a viewport can select its blocks without
scanning. Parse viewport blocks + a margin; parse the rest in the background.

### 2.5 Versioning for async workers

The architecture assumes version-tagged parser results (`wiki/windows-rewrite.md:40`).
Add `version: u64` to `BlockIndex` (bumped per edit) and carry
`(version, block_hash, defs_epoch)` through the cache/worker boundary; discard stale results
instead of applying them.

---

## 3. Correctness

### 3.1 Two defects to fix first (by inspection; add repro tests)

**(a) Autolink leaves its frame on the stack and can produce overlapping spans.**
`start_kind` maps autolink/email links to `InlineKind::Autolink` (`inline.rs:203-217`) but
`end_kind(TagEnd::Link)` returns `InlineKind::Link` (`219-228`), and `pop_frame` searches for
a frame of that kind (`275-279`). The Autolink frame is never popped. Later constructs become
its children; `innermost_frame` (`282-297`) stops at a frame that does not contain the escape
range and never descends into the real enclosing construct, so an escape inside a later
emphasis is not registered as its child and the two spans overlap.

Repro: `<https://x> *a \* b*` should yield a split emphasis plus the escape, but currently
the emphasis span covers `\*` while the escape span also covers it. Fix: push every `Start`
and pop exactly one frame on every `End` (stack top), rather than searching by kind; or treat
autolinks as leaves with an explicit pairing marker.

**(b) Reference links across blocks.** See 2.3. `[foo]\n\n[foo]: /url` currently produces no
spans for the first block.

### 3.2 Official spec corpus (inline lane)

`test-fixtures/spec/commonmark-0.31.2.json` and `gfm-0.29.0.gfm.13.json` already exist.
Build an inline lane in `kern-core/tests/`:

- Filter examples whose expected output has only inline structure inside a paragraph
  (skip block-level examples).
- Parse the example source as one block, build `InlineResult`, then render it back to HTML
  (hide markers, wrap `Content` in tags by kind, emit leaf text) and compare against the
  expected HTML with the usual normalization.
- Keep a per-example allowlist for known divergences; gate on "no new failures", not all-pass.
- This lane is somewhat self-referential (spans come from pulldown), but it validates the
  folding, marker allocation and payload ranges, which is exactly the new code.

### 3.3 Differential against pulldown offsets: what it can and cannot catch

Since `parse_inlines` is built on pulldown, comparing spans back to pulldown events is
circular for grammar bugs. It is still useful for the folding layer:

- Every construct's `full` equals the Start/End event range.
- The pieces of a node partition its `full` minus descendants.
- Text events not covered by an escape/code/entity leaf stay uncovered.
- Source slices of `Text` events either equal the event text or are explained by a leaf
  (entity/escape).

Non-circular oracles: the spec corpus expected HTML, the macOS golden corpus
(`test-fixtures/native-editor-golden/`), and later MD4C through FFI.

### 3.4 Property-based testing and fuzzing

- Generator: arbitrary Unicode strings (combining marks, emoji, CRLF, tabs) plus structured
  inline grammar (`*`, `_`, `**`, backtick runs, brackets, parens, angles, backslashes,
  entities, `$`), embedded in block-index slices.
- Properties: sorted, non-overlapping, in block, on char boundaries, sliceable; every
  `Open` has one `Close`; pieces inside their node; markers disjoint from content; render
  map round-trips (`source -> rendered -> source` for visible positions).
- `cargo-fuzz` target over `parse_inlines_in_block` + `BlockIndex::apply_edit` for panics.
- Shrinking matters: a hand-rolled seeded loop cannot reduce a failure. proptest or a small
  delta debugger is enough.

### 3.5 Concrete regression list

| Input | Expected |
|---|---|
| `<https://x> *a \* b*` | no overlap; emphasis split around escape |
| `[foo]\n\n[foo]: /url` | first block has a Link span, payload dest `/url` |
| `[foo][bar]` with `[bar]: /u` | Link, close marker `][bar]` |
| `![alt][img]` with `[img]: /p.png` | Image leaf, src payload |
| `***x***` | pieces: Em open, Strong open/content/close, Em close |
| `**a *b* c**` | Strong open/content, Em open/content/close, Strong content/close |
| `&amp;` | Entity leaf, payload `&`, source range `&amp;` |
| `<span>hi</span>` | Inline HTML leaf (or documented gap) |
| `` ` a ` `` | Code payload content `a` (space rule) |
| `a\\*b` | Escape for `\\`, then `*` is ordinary |
| `a\` at EOL | hard break, not escape |
| `> *em*` | span offsets still absolute and inside the block |
| `| a *b* | c |` table | spans inside cells, ordered |
| CRLF block | byte offsets correct, no `\r` marker leakage |

### 3.6 Mutation testing

`cargo-mutants` scoped to `inline.rs`: surviving mutants in `own_regions`, delimiter
allocation, escape raw-list merging, and `pop_frame` are untested branches. Run it once
before the model grows.

---

## 4. Performance

### 4.1 What is measured

`inline_parse_ms` = 0.248 ms p50 for the first 200 blocks (~0.0012 ms/block,
~34 ms extrapolated for all 27K blocks). That is fine for background work and for a
viewport (100 blocks ≈ 0.12 ms), but it reparses every repetition with no cache and no
allocation accounting.

### 4.2 Allocation inventory and fixes

Per block today: block slice `String` (`buffer.slice`), pulldown's internal tree/allocs, one
`Frame` plus one `children: Vec` **per construct**, `roots`, `stack`, `raw`, `escape_spans`,
`spans`, and a final sort. On the fixture that is tens of thousands of tiny `Vec`
allocations.

- **Replace the frame/children graph with a stack sweep.** Walk events with a stack of
  `(kind, full, cursor)`; on a child start, emit `cursor..child.start` for the parent and set
  `cursor = child.start`; on end, emit `cursor..full.end` and update the parent's cursor to
  `max(cursor, end)`. This emits the exact partition in one pass with no per-frame `Vec`,
  and no final sort except merging escape leaves (already ordered by a merge pass).
- **Reuse scratch buffers** across blocks: an `InlineParser { pieces, nodes, stack, raw, ... }`
  with `clear()`; return `Arc<[InlinePiece]>` (or borrow) instead of a fresh `Vec`.
- **Avoid the block slice copy** where possible: `RopeSlice::as_str()` when contiguous,
  otherwise one `to_string`; or keep a per-block text cache alongside the inline cache.
- **Shrink the hot types**: `u32` block-relative offsets; `SmallVec` for link payload ranges;
  `Arc<str>` for destinations.
- Batch visible blocks through one parser instance; avoid re-allocating pulldown per block if
  a reusable `Parser` is possible (it is not borrowed across blocks in 0.13, so measure before
  chasing this).

### 4.3 Viewport-only parse

- `BlockIndex::block_at(offset)` (missing) → viewport block range.
- Convert viewport UTF-16 from DirectWrite to chars (`TextBuffer::utf16_to_char`), then to
  block indices.
- Parse visible + margin; prefetch on scroll; discard results whose version/hash is stale.
- Cache hit path should be an `Arc` clone + epoch check, no parsing.

### 4.4 Metrics to add

| Metric | Sample |
|---|---|
| `inline_parse_full_fixture_ms` | all 27K blocks, no cache |
| `inline_parse_viewport_ms` | 100 blocks around the midpoint |
| `inline_cache_hit_ms` | same viewport, warm cache |
| `inline_parse_large_block_ms` | generated 1 MB paragraph |
| allocations/block | dhat or a counting allocator in the bench |

Keep p50/p95 and the existing variance gate; do not compare against pre-KU-win-005 baselines
(metric set changed).

---

## 5. Next units

Impact/effort/risk are relative within this program (5 = highest). "Value" is impact per
unit of effort.

| Rank | Unit | Scope | Impact | Effort | Risk | Value | Depends on |
|---:|---|---|---:|---:|---:|---|---|
| 1 | **Reference-definition table + inline context + cache** | `DefinitionMap`, broken-link callback, used-label invalidation, hash cache, block-relative results | 4 | 2 | 1 | high | multi-line refdef grouping |
| 2 | **Decoration model v1** | node arena + piece roles + payloads, marker allocation, render map, content segments | 5 | 3 | 3 | med-high | 1 for links |
| 3 | **Viewport layout cache + height summary + UTF-16 mapping** | per-block layouts keyed by `(hash, width, font, dpi, theme)`, height summary tree, `block_at`, UTF-16 at the boundary | 5 | 4 | 4 | med | 2 for inline runs |
| 4 | **Inline conformance + fuzz lane** | spec corpus projection, proptest, cargo-fuzz, mutation | 3 | 2 | 1 | high (parallel) | none |
| 5 | **Content segments + per-line prefix map** | `content_segments(block)`, line prefix/marker ranges, document↔content source map | 4 | 2 | 2 | high | none |
| 6 | **Kern inline extensions** | math `$...$`, wikilinks, later | 3 | 3 | 2 | med | 2 |

### 5.1 Recommended next two

1. **Reference-definition table + inline context + cache (rank 1).** It is small, it fixes
   the only known cross-block correctness hole, and it is the prerequisite for both link
   decoration and any hash-based cache. Fold the multi-line definition grouping into it.
2. **Decoration model v1 (rank 2).** It defines the API that layout, decoration and selection
   all consume; without it, layout can only draw plain block text. Do it after (or with) rank
   1 so reference links are decorated correctly from day one.

If the program has two parallel lanes, start **rank 3 (viewport layout + UTF-16)** in the
second lane at block-level content only (headings, paragraphs, code, tables at fixed row
height); it is independent of inline details until rank 2 lands, and UTF-16 mapping is a
small first slice. **Rank 4** should run as a side lane, not a unit slot.

### 5.2 What KU-win-005 should absorb before closing

Cheapest high-value items, in order:

1. Autolink stack fix + repro test (3.1a) — a real overlapping-span bug.
2. Document the reference-link limitation in the module docs, or pass a definition map now
   if the API can take it (3.1b, 2.3).
3. `TextBuffer::byte_to_char` + a `Block::byte_range` (1.6) — every span consumer needs it.
4. Block-relative span/result variant for the future cache (2.2).
5. Entity / inline HTML / break leaves, or an explicit "these are gaps" doc note (1.2e).
6. Inline spec-corpus lane with a frozen allowlist (3.2).
7. `#[non_exhaustive]` on `InlineKind` (1.5).

Items 1-3 are small; 4 is an API decision best made before the cache exists; 6 is the
regression net for everything in this document.
