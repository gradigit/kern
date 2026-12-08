# KU-win-007 brainstorm: bounded inline span cache

Advisory notes for the KU-win-007 review and for the units after it. Nothing here
changes the accepted implementation by itself; the cache review disposition is
still PENDING (see `reconciliation.md`).

Current state: `InlineCache` keys spans by `(block_id, content_hash, start,
definitions fingerprint, parser version)`, holds `Arc<[InlineSpan]>`, clears
when full, and counts hits/misses. Bench: a warmed hit path is ~50-80x cheaper
than a fresh inline parse. That is a good v1. The notes below are about what I
would change next, not what is wrong.

---

## 1. Cache design

### What already holds

- **Per-block keying is right.** A per-viewport cache would throw away exactly
  the entries scrolling needs, and spans are absolute document offsets, so two
  identical blocks at different positions must never share an entry.
- **Values as `Arc<[InlineSpan]>` are right.** Eviction cannot invalidate a
  span list the UI is still rendering; the cache is a lookup accelerator, not
  the owner of the data.
- **Single-owner `&mut self` is right for now.** The architecture keeps buffer,
  caret, viewport and layout cache on the UI thread; no lock belongs there.

### Key completeness

The span output is a function of: the block's source bytes, the absolute start
offset, the resolution of every reference label, and the parser algorithm +
option set. The current key covers all of those (content hash, start,
definitions fingerprint, parser version) with the documented 2^-64 hash
collision caveat.

Two refinements:

- **Drop `block_id`.** It is not an input to the output, and block ids are
  documented to be reassigned when a reparse region changes shape
  (`block_index.rs`: "a reparsed region keeps them when it produces the same
  number of blocks with the same kinds"). An unchanged block that gets a new id
  is a false miss - the cache pays for information it does not need. Keep it
  only as a debug assertion or a side field if it helps diagnostics.
- **Add the block length (`range.end - range.start`, or byte length).** Equal
  hash, same start, different length is a collision class a length field
  eliminates for free. Then the key literally is `(start, len, content,
  definitions, parser)` and the completeness argument is one sentence.

### Eviction: clear-on-full vs LRU vs pinning

Clear-on-full is fine while the working set fits: viewport-sized caches (tens
to a few hundred blocks) under the 4096 default never evict. It degenerates
when the working set exceeds capacity - a full-document sweep of N blocks with
capacity C < N clears repeatedly and keeps only the tail. Exact LRU is not a
magic fix either: on a cyclic sequential sweep LRU is the classic worst case
(every access evicts exactly the entry needed next cycle).

The property we actually want is **"never evict what the viewport is showing"**,
which pinning gives directly and LRU only approximates:

- Keep clear-on-full as the worker/sweep policy (cheap, predictable, no state).
- Add a generation/pin API for the UI cache: each entry stores `last_used`;
  every parse bumps a generation. On overflow, drop the oldest unpinned
  entries (e.g. keep the newest 75%) instead of clearing everything. O(n) on
  eviction is fine - eviction is rare and the hit rate is what matters.
- A `parse_visible(index, block_range)` batch call plus a `pin` flag keeps the
  viewport hot without a second cache.

### Memory accounting

`max_entries` bounds count, not bytes. `InlineSpan` is 24 bytes (1-byte kind +
16-byte `Range<usize>` + padding), so a pathological block - say 64 KiB of `\*`
escapes, ~32k spans - is ~768 KiB for one entry; 4096 of those is ~3 GiB. Add a
byte budget alongside the entry cap:

- Track `bytes` on insert/evict: key size + `Arc` header (two `usize`) +
  `spans.len() * size_of::<InlineSpan>()` + a fixed per-slot estimate for the
  `HashMap` overhead.
- Expose `bytes()` and enforce `max_bytes` (default on the order of 64 MiB,
  configurable). This matters even more once the cached value grows to
  `InlineParse` (section 2).

### Stats for the bench

- Keep `hits`/`misses`, add `evictions`, `entries`, `bytes`, and a `hit_rate()`.
  A `Stats` snapshot struct is nicer than four accessors.
- The current `inline_cache_hit_ms` times only the all-hit path with capacity
  sized to the working set - the best case. Add:
  - a second full sweep of an unchanged document through the cache (the actual
    re-render scenario),
  - one edit + sweep (N-1 hits, 1 miss) to show invalidation cost,
  - a capacity-pressure case (capacity << working set) so an eviction policy
    change has a benchmark that can see it.
- Absolute numbers are load-affected (already noted in the report); keep
  comparing ratios and hit rates.

### Thread model

- Per-thread caches, no sharing, for now. The UI thread owns its cache; parser
  workers consume immutable snapshots and are version-checked, so a shared
  cache would buy them little.
- If workers ever do share one, shard by `content_hash` with one `Mutex` per
  shard, or use thread-local caches keyed by document version. Never a single
  global lock on the hit path.
- `Arc` values make cross-thread handoff free: a layout thread can keep spans
  while the cache evicts them. `InlineCache` itself is `Send`, and `&mut`
  access keeps it effectively single-owner (`Sync` is not needed).

### Micro

- `Arc::from(Vec<InlineSpan>)` copies into a new allocation; `Arc<Vec<_>>`
  avoids the copy (mutability is still gated by `Arc::get_mut`). Worth it when
  the value type changes anyway.
- Return `(Arc<InlineParse>, CacheOutcome)` from a `get_or_parse` helper so
  tests and the bench assert hit/miss per call instead of diffing cumulative
  counters.

---

## 2. Decoration model v1

Goal: given a block's cached parse, the block model and definitions, produce the
per-block render plan - visible text, style runs, link targets, widget
placeholders, caret-aware marker hiding.

### Two gaps the span model has to close first

1. **Ancestors are lost.** Flat spans split a parent around its children
   (`**a *b* c**` -> Strong, Emphasis, Strong), and when a child fully covers
   its parent `own_regions` emits nothing for the parent. Concretely,
   `***x***` produces a single Strong span today: the emphasis is *gone*.
   Decoration needs cumulative styles (bold + italic), so the tree must survive
   into the cache. `fold_events` already builds the frame tree before
   flattening it - expose it instead of reconstructing it.
2. **Payload is lost.** Link/image destination and title are resolved and then
   discarded. Decoration needs them for click targets and image widgets, and
   reference links need the `DefinitionMap`; re-deriving them in the decoration
   layer duplicates parser logic and will diverge.

A third, smaller gap: **syntax vs content is not represented.** Hiding markers
requires knowing which part of a construct is delimiter/destination and which
part renders as text.

### Recommended data model

```rust
pub struct InlineParse {
    pub spans: Vec<InlineSpan>,  // existing flat view: tiling oracle, simple consumers
    pub nodes: Vec<InlineNode>,  // arena in document order by full.start
    pub links: Vec<LinkData>,    // interned destination/title
}

pub struct InlineNode {
    pub kind: InlineKind,
    pub full: Range<usize>,        // absolute bytes, as today
    pub parent: Option<u32>,
    pub content: Vec<Range<usize>>, // merged ranges that actually render as text
}

pub struct LinkData { pub destination: String, pub title: Option<String> }
```

- `content` comes from Text / Code / SoftBreak / HardBreak / InlineHtml events
  assigned to the innermost open frame during folding. Syntax (`markers`) is
  then `full - content - children_full`, computed per node.
- Cache value becomes `Arc<InlineParse>`; `parse` returns it, with a `spans()`
  accessor for current call sites. `INLINE_PARSER_VERSION` -> 2.
- Keep the flat `spans` derived from the same tree so the tiling oracle and
  existing tests keep working unchanged.

If this is too much for one unit, split: first "inline metadata" (tree +
payload + content ranges, parser/cache only), then "decoration v1" consuming it.

### Decoration API sketch

```rust
pub struct DecorationInput<'a> {
    pub index: &'a BlockIndex,
    pub block: usize,
    pub parse: &'a InlineParse,
    pub caret: Option<usize>,          // absolute byte offset
    pub selection: Option<Range<usize>>,
}

pub struct BlockDecorations {
    pub pieces: Vec<DecorationPiece>,
    pub links: Vec<LinkTarget>,
}

pub enum DecorationPiece {
    Text   { range: Range<usize>, style: StyleSet },
    Hidden { range: Range<usize> },
    Widget { range: Range<usize>, widget: WidgetKind },
}

pub struct StyleSet(u16); // EMPHASIS | STRONG | STRIKE | CODE | LINK | AUTOLINK | MARKER

pub enum WidgetKind {
    Image { source: String, alt: String, title: Option<String> },
    // Math, Mermaid, ... once the parser emits them
}
```

Rules:

- **Partition invariant**: pieces exactly tile the block's absolute byte range,
  in order, non-empty, no gaps or overlaps. The renderer becomes a walk and the
  tests get one strong property. Container markers (`> `, bullets) are plain
  `Text` in v1; block-level hiding is a separate concern.
- **Caret reveal**: a node's syntax is `Hidden` unless the caret or selection
  intersects its `full` range, in which case it is `Text` with `MARKER` (dim).
  Pin the boundary rule with tests - I would start with the closed interval
  `[start, end]` so the delimiters stay editable at the edges, and revisit with
  real UI.
- **Styles compose by ancestry**: a content range's style is the union over its
  node and every ancestor. `**a *b* c**` gives `b` = Strong|Emphasis.
- **Image**: whole span is a `Widget` (alt as content payload) unless the caret
  is inside, then reveal markers + alt as text for editing.
- **Code**: markers are the leading/trailing backtick runs; content is the rest;
  escapes inside are already raw.
- **Escape**: hide the backslash, keep the escaped character as unstyled literal
  text.
- **Autolink**: hide `<`/`>`, style the URL.
- **No decoration cache in v1.** Decoration is a linear walk over already-cached
  nodes and changes with the caret. Cache the parse, not the decoration.

### Acceptance tests for decoration v1

- Partition property over fixture blocks, seeded generated markdown, and every
  spec example paragraph: with/without caret, and cached vs freshly parsed
  input producing identical decorations.
- `***x***` keeps Strong|Emphasis on `x` (regression for the ancestor gap).
- `**a *b* c**`: `b` has both styles, `a`/`c` strong only.
- `*em*` without caret -> Hidden, Text(Emphasis), Hidden; with caret inside ->
  markers Text(Marker), content still Emphasis; boundary cases per the rule.
- Link payload: inline `[x](u "t")`, full/collapsed/shortcut references,
  undefined reference (no link decoration, matching no span), image reference.
- `![alt](src "t")` -> one widget with source/title/alt; caret inside reveals.
- `\*` -> Hidden("\\") + Text("*") unstyled; no Escape inside code.
- Multi-backtick code spans, autolink URL and email, nested link containing
  emphasis and autolink (the KU-win-005 regression cases).
- Multibyte/emoji: every range on a char boundary, hidden ranges never split a
  char, CRLF block source.
- Empty block or no spans -> exactly one Text piece over the whole range.

### Scope note

Block-level markers (heading `#`, `>`, list bullets, task checkboxes, table
alignment) are not inline spans; they need the `Block`/container model.
Recommend a follow-up unit rather than stretching v1.

---

## 3. Viewport layout + UTF-16

**Is it the next parallel lane?** Yes. It depends on `BlockIndex` +
`TextBuffer`, not on decoration internals; the only shared contract is "per
visible block, get something cheap and stable from the cache". It can ship with
estimated heights and swap in decoration-derived measurements later.

### What it needs from the cache

- `parse` O(1) on hit, and an `Arc` that stays valid after eviction (already
  true).
- A batch `parse_visible(index, block_range)` to avoid rebuilding keys in a
  loop (minor).
- Pinning/generation (section 1) so a background sweep never evicts the
  viewport.
- Identity for the layout cache: key layouts by `(content_hash, width, dpi,
  style generation, parser version)`, not block id - ids are reassigned on
  reparse.

### What the lane builds

- `HeightModel`: per-block height either estimated (line count x line height,
  code/table adjustments) or measured through a `TextMeasurer` trait. Fake
  monospace measurer in tests; DirectWrite implementation later in a
  `cfg(windows)` crate.
- `HeightTree`: Fenwick/segment tree over heights, O(log n) update and
  "block at y" query, shifted incrementally on edits.
- `Viewport`: scroll offset -> visible block range -> `(block, top_y, height)`,
  clamped at document end.
- `OffsetMap` per visible block: byte <-> char <-> UTF-16. `TextBuffer` already
  has `byte_to_char`, `char_to_utf16`, `utf16_to_char`; the viewport layer
  composes and caches them. Keep UTF-16 at the UI boundary only - kern-core
  stays char/byte addressed, DirectWrite gets UTF-16 offsets into the shaped
  line.
- Caret/selection mapping between document char offsets and UTF-16 for IME and
  selection messages.

### Acceptance

- `HeightTree` matches naive prefix sums under seeded random insert / remove /
  update (i.e. document edits).
- For random scroll offsets and heights: every returned block intersects the
  viewport and no intersecting block is omitted; empty document, one huge
  block, scroll past the end clamps.
- `OffsetMap` round trips on ASCII/CJK/emoji/CRLF; span byte offset -> UTF-16
  equals `char_to_utf16(byte_to_char(b))`; a UTF-16 index inside a surrogate
  pair behaves as documented.
- After an edit only the dirty block is remeasured (count measurer calls).
- Integer (not `f32`) heights or prefix sums recomputed, so no drift.

### Risk

DirectWrite cannot be validated on this machine. Keep the trait boundary clean,
keep `windows-rs` types out of `kern-core`, and make the fake measurer
deterministic.

---

## 4. Conformance: spec corpus, mutation, fuzzing

Current safety net: `tests/inline_spans.rs` (structural invariants + an
independent tiling oracle over fixture slices and seeded generated markdown),
`tests/reference_links.rs`, and unit tests including the recovered fuzz seed.
Good base. Gaps:

### Spec corpus lane

- Reuse the macOS spec corpus (`test-fixtures/spec`, CommonMark + GFM). For
  each example, split with `BlockIndex` (or take single-paragraph examples for
  an inline-focused lane), run `parse_inlines`, assert structural invariants
  and the tiling oracle.
- Extra assertions per example: Escape spans are exactly `\` + ASCII
  punctuation outside raw regions; every Code span sits inside a pulldown Code
  event; spans never leave the block range.
- **Golden span snapshots**: one case per construct plus the four autolink
  regressions, so a pulldown-cmark upgrade that changes output fails a test
  unless `INLINE_PARSER_VERSION` is bumped deliberately.
- A whole-document differential (`sum of per-block spans` vs one document
  parse) is useful as a diagnostic, but block parsing intentionally differs
  from document parsing (paragraph continuation, references) - keep it
  non-gating.

### Mutation testing

- `cargo-mutants` over `inline.rs` (`fold_events`, `own_regions`,
  `escape_ranges`, `is_escapable`) and `cache.rs` (key fields, eviction).
  Gate: no surviving mutant in changed files, or each survivor reviewed and
  justified.
- Mutating key fields must be caught by the invalidation tests; a survivor
  there means those tests are weaker than they look. The multibyte byte-offset
  test is what should kill `start_byte` mutations.

### Fuzzing

- Extend the seeded generator beyond the current alphabet: arbitrary Unicode
  (combining marks, RTL, ZWJ), CRLF, longer documents, block-splitting inputs.
- Cache fuzz (the 300-edit test): add invalidation-count assertions (one block
  edit -> exactly one new miss), boundedness under capacity pressure, and
  cached-vs-uncached equality after every step (already there).
- Decoration fuzz once it lands: partition invariant always, cached decoration
  == freshly parsed decoration.
- No-panic fuzz: random block indices (including out of range), empty index,
  capacity 1.
- Prefer in-tree seeded fuzz (SplitMix64, deterministic, no new deps) for CI;
  `cargo-fuzz` optional for deep runs. Keep every found seed as a named
  regression test, as done for `0xFEED_5EED`.

---

## 5. Next units ranked

| Rank | Unit | Impact | Effort | Risk | Note |
|---|---|---|---|---|---|
| 1 | Decoration model v1 (+ inline tree/payload metadata) | High | M-L | Medium | The core WYSIWYG deliverable; forces the parser/cache value change |
| 2 | Viewport layout + UTF-16 mapping | High | M | Low-Med | Parallel lane; only needs cache lookups and TextBuffer conversions |
| 3 | Inline conformance + fuzz lane (spec corpus, golden spans, mutants) | Medium | S-M | Low | Rides along with 1; protects the parser change |
| 4 | Cache v2 hardening (byte budget, pinning, key cleanup, bench scenarios) | Medium | S | Low | Fold into 1 or 3, or land standalone |
| 5 | Block-level decoration (heading/quote/list markers, task boxes, tables) | Medium | M | Medium | Needs 1 |
| 6 | DirectWrite/Direct2D renderer with real measurement | High | L | High (unverifiable here) | After 1 + 2, on Windows |
| 7 | Background parse pipeline with versioned worker results | Medium | M | Medium | Later; the cache already tolerates stale-by-version use |

**Recommendation for the next two:** run **Decoration model v1 (#1)** and
**Viewport layout + UTF-16 (#2)** in parallel - they touch different code and
the viewport can start with estimated heights. Let the conformance lane (#3)
ride along with #1, because #1 changes the parser output and bumps the parser
version; that is exactly when the golden-span and mutation gates are worth
their cost. If only one can run, take #1: it is the unit that turns cached spans
into something the editor can actually draw.
