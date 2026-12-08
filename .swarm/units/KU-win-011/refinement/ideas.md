# KU-win-011 refinement ideas - inline cache + cached decoration

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `InlineCache` entries are `{ tree: Arc<InlineParse>, spans:
Arc<[InlineSpan]> }` under the unchanged key `(block_id, content_hash,
start_byte, definitions fingerprint, INLINE_PARSER_VERSION)`;
`InlineCache::parse_tree` returns the identical `Arc` on a hit and `parse`
still returns the pre-tree span view; `decorate_block_cached` reuses the
cached parse for the decoration walk. Measured on the 3.8 MB fixture:
cached decoration 0.613 ms vs 1.216 ms uncached (p50, 1.98x), span-view hit
0.036 ms.

## 0. What must not regress

1. `parse` and `parse_tree` share one entry: whichever runs first parses
   once, the other hits.
2. A hit returns the identical `Arc` allocation, not a copy.
3. `InlineCache::parse` stays byte-identical to `parse_inlines` and to
   `parse_tree(..).spans` for every block.
4. Invalidation is exactly: block source, start byte, definitions
   fingerprint, parser version. No stale hit and no miss for a block that
   did not change in any of those.
5. `decorate_block_cached == decorate_block` for every block and every
   `Reveal`, including the seeded interleaving.
6. The cache stays bounded and clear-on-full stays documented until a
   measured policy replaces it.
7. Bench hit sweeps still fail the run on any miss, and cached/uncached
   decoration measure the same `(block, reveal)` list.
8. Absolute document byte ranges remain the public coordinate system. Any
   relative-range scheme is an internal representation rebased at the
   boundary, never leaked to callers.

## 1. Cache refinements

### 1.1 The duplicated span list: move it into `InlineParse`

Today the span list exists twice per entry: `InlineParse::spans:
Vec<InlineSpan>` and `CacheEntry::spans: Arc<[InlineSpan]>`. `InlineSpan` is
24 bytes on 64-bit (kind + padding + `Range<usize>`), so the duplication is
small in absolute terms, but it is a second source of truth that can only
disagree through a construction bug - exactly the class the module docs say
the tree/span derivation exists to prevent.

| Option | Shape | Cost | Verdict |
|---|---|---|---|
| A. Keep both | status quo | 2 allocations; O(1) span hit | **Option**: fine, but leaves the duplication |
| B. Lazy `OnceLock<Arc<[InlineSpan]>>` in the entry | first `parse` hit pays O(n) conversion, then O(1) | API unchanged; no copy for decoration-only users | **Option** as a zero-churn stopgap |
| C. `InlineParse::spans: Arc<[InlineSpan]>` | one representation forever; `parse` = `Arc::clone(&tree.spans)` | one conversion at parse time; public field type changes | **Recommend** when the cache is next touched |
| D. Derive on every hit | `tree.spans.clone().into()` per call | O(n) per hit in a per-frame path | **Reject** |

C works because `Arc<[T]>` keeps `Clone`, `PartialEq`, `Eq`, `Default` and
`Deref`, so `&tree.spans[..]` and `tree.spans[i]` call sites compile
unchanged; only code that consumes a `Vec<InlineSpan>` by value needs
`.to_vec()` or an iterator. Grep for `spans.clone()` and `Vec<InlineSpan>`
before promising it is mechanical. With C, `CacheEntry` collapses to a single
`Arc<InlineParse>`.

### 1.2 Suffix hits: rebase the entry once, do not store relative ranges

The inline parse is a pure function of `(block source bytes, start_byte,
definition map, parser version)`. `content_hash` identifies the source bytes
(2^-64 collision aside) and the definitions fingerprint identifies the map.
So **`start_byte` is not part of the entry's identity - it is a coordinate
origin.** Today it is in the key, so after any length-changing edit every
later block misses even though only its origin moved. The existing test
`length_changing_edits_stay_correct_but_miss_the_suffix` pins that behavior
`(hits, misses) == (1, 5)`.

Options for recovering the suffix:

- **Store ranges block-relative at rest and add the base on access.**
  **Reject.** `parse_tree` returns `Arc<InlineParse>` with absolute ranges;
  producing an absolute view per hit means an O(n) rebase on *every* hit
  (worse than today's miss-then-reparse once), or changing the public type to
  a borrowed view that cannot be an `Arc` and forces every consumer to carry
  a base offset - the char/byte unit-mixing failure mode from KU-win-007,
  reintroduced deliberately.
- **Two maps: exact key map + content key map.** **Reject** for now: two
  structures to keep coherent for a bounded benefit.
- **Rebase the existing entry in place when the origin moved.**
  **Recommend**, behind a bench gate.

Design:

```rust
// Key: (block_id, content_hash, definitions, parser) - start_byte removed.
struct CacheEntry {
    start_byte: usize,       // origin the ranges are currently expressed in
    tree: Arc<InlineParse>,  // absolute ranges at `start_byte`
}

// On lookup:
//   entry.start_byte == requested  -> hit
//   otherwise                     -> relocation:
//       let delta = requested as isize - entry.start_byte as isize;
//       entry.tree = Arc::new(entry.tree.shifted_by(delta));
//       entry.start_byte = requested;
```

Why it is correct: the parse content is origin-independent; only the ranges
are shifted. `InlineParse::shifted_by` must shift `spans`, every
`nodes[i].range` and `nodes[i].content`, and every `links[i].range` by the
same delta; `LinkTarget` payloads and `def_epoch` are untouched. In debug
builds, re-derive the span view from the shifted nodes and assert it equals
the shifted spans - that keeps the "spans are derived" invariant honest
across the one operation that mutates ranges.

Why the key still needs `block_id`: without it, two identical blocks at
different starts would share one entry and rebase back and forth on every
query. Block ids are unique among live blocks (the scanner allocates from a
monotonic `next_id`), and `content_hash` covers the case where an id is
reused for different text.

Cost/benefit: a shift is a clone of the parse (nodes, spans, links) - the
same order as `Arc` materialization, roughly an order of magnitude cheaper
than re-parsing a block, but not free. Only blocks actually queried pay, so
a viewport-sized query after a middle edit pays for the visible suffix, not
the document. **Gate:** add the bench scenario first (1.5). Implement only
if the suffix reparse is a visible share of the 8 ms keystroke budget.

Test update: after the middle-block edit,
`(hits, misses, relocations) == (1, 4, 1)`, the relocated block equals an
uncached parse, and the multibyte-prefix test asserts a relocation rather
than a hit-by-luck.

Held `Arc`s stay valid: the entry update installs a new `Arc`, it never
mutates a shared one. A held parse is revision-pinned, same as today.

### 1.3 Eviction: entries today, bytes only if measured

Facts: 4096 entries by default, clear-on-full, one entry per block. Entry
size varies from a few hundred bytes (plain paragraph) to kilobytes (a
table row with many links); a pathological block can be much larger.

- **Recommend**: add an approximate `InlineParse::heap_size()` (inline size
  plus `spans`/`nodes`/`children`/`content`/`links` capacities and string
  capacities) and report max/mean entry bytes in the bench. Only move to a
  byte budget if `max * capacity` or `mean * capacity` is unacceptable
  (say > 64 MB).
- If a byte budget lands: keep the entry cap as a second bound, keep
  clear-on-full until a thrash scenario shows LRU pays, and prefer a
  **per-entry cap** (`max_entry_bytes`, do not cache pathological blocks)
  over an LRU - one giant entry clearing the viewport is the real failure
  mode, not average memory.
- **Reject**: a CLOCK/LRU implementation before a measured need. This is the
  KU-win-008/009 "measure before building the cache" rule.

### 1.4 Per-viewport pinning: design now, build later

There is no renderer yet, so there is no working set to pin. The cheap
design when there is one:

```rust
impl InlineCache {
    /// Replace the pinned set with the blocks of the current viewport.
    pub fn set_pinned(&mut self, index: &BlockIndex, blocks: Range<usize>);
}
```

`pinned: HashSet<CacheKey>`; on clear, `entries.retain(|key, _|
pinned.contains(key))`. Cost O(viewport) per frame and O(entries) on clear.
A two-tier cache (small hot LRU + cold bulk) is the alternative, but it is
more machinery for the same effect.

**Recommend**: do not build it in the next unit. Add `clears` and `entries`
to the stats now so the thrash scenario can justify it later.

### 1.5 Stats and bench scenarios

```rust
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub relocations: u64, // start_byte moved; parse reused after a shift
    pub clears: u64,     // clear-on-full events
    pub entries: usize,
    pub capacity: usize,
}
impl InlineCache { pub fn stats(&self) -> CacheStats; }
```

Keep the existing `hits()`/`misses()` accessors as thin views so call sites
do not churn. Unit-test the arithmetic: every lookup is exactly one of
hit/miss/relocation, out-of-range blocks touch nothing, and `clears` only
grows when entries were at capacity.

Bench scenarios to add (names negotiable, one metric each):

| Scenario | What it does | What it decides |
|---|---|---|
| `inline_cache_viewport_hits_ms` | warm a 50-block viewport, sweep it 100x with caret moves (reveal changes do not affect the parse) | hit-path cost per frame; must stay miss-free |
| `inline_cache_edit_revisit_ms` | edit inside block k, re-query the viewport | size of the suffix-miss cost; the gate for 1.2 |
| `inline_cache_thrash_ms` | 2*capacity blocks swept twice at capacities 64/512/4096 | whether clear-on-full hurts enough to justify LRU/pinning |
| `decoration_viewport_ms` | decorate + build display for one viewport, at one caret and after a caret move | whether the decoration skeleton cache (1.6) is worth anything |
| `display_map_ms` | display maps only, over the same viewport | cost of the next unit's build step |
| entry bytes (printed stat) | max/mean `heap_size()` over the fixture | whether 1.3 needs a byte budget |

### 1.6 Decoration skeleton cache: likely unnecessary

The piece list is uncached and caret-dependent, but only the marker pieces
on the caret's line change kind; piece ranges are stable by design. A
skeleton (`Reveal::NONE` pieces plus per-piece reveal owner/line) stored next
to the tree would turn a frame into a clone plus a line flip.

Gate it: `decoration_viewport_ms`. The report's 0.613 ms is for a 200-block
sweep, so a 50-block viewport is roughly 0.15 ms - already small against an
8 ms frame. **Recommend**: reject until a viewport measurement says
otherwise; the display map is the more valuable next consumer of the same
data.

## 2. Next strategic unit: viewport display map + UTF-16

This is the sketch from KU-win-009 ideas §3, turned into a contract with
invariants and tests. Scope: pure `kern_core::display`, no Windows
dependency, no fonts or widths.

### 2.1 API sketch

```rust
// kern-core/src/display.rs

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Affinity { Before, After }

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DisplayEntry {
    /// Absolute source byte range - exactly one decoration piece.
    pub source: Range<usize>,
    /// Absolute display range, in UTF-16 code units.
    pub display: Range<usize>,
    pub kind: DisplayKind,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum DisplayKind {
    Text { styles: StyleSet },
    /// Atomic object: exactly one UTF-16 placeholder unit.
    Widget { node: usize, widget: WidgetKind },
    /// Zero display units.
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineBreak { None, Lf, CrLf }

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DisplayLine {
    /// Whole line, line break included.
    pub source: Range<usize>,
    pub display: Range<usize>,
    /// What layout draws: no line break (and no CR of a CRLF).
    pub content_source: Range<usize>,
    pub content_display: Range<usize>,
    pub break_kind: LineBreak,
}

pub struct DisplayMap { /* block, base, entries, lines */ }

impl DisplayMap {
    /// `source` is the block slice; `start_byte` its document offset;
    /// `pieces` are absolute and must exactly tile
    /// `start_byte..start_byte + source.len()`; `display_base` is the
    /// absolute UTF-16 offset of the block start.
    pub fn build(
        source: &str,
        start_byte: usize,
        pieces: &[DecorationPiece],
        display_base: usize,
    ) -> Self;

    pub fn of_block(
        index: &BlockIndex,
        block_index: usize,
        pieces: &[DecorationPiece],
        display_base: usize,
    ) -> Option<Self>;

    pub fn block(&self) -> Range<usize>;          // source bytes
    pub fn display(&self) -> Range<usize>;        // absolute UTF-16
    pub fn entries(&self) -> &[DisplayEntry];
    pub fn lines(&self) -> &[DisplayLine];

    pub fn source_to_display(&self, source: usize) -> usize;
    pub fn display_to_source(&self, display: usize, affinity: Affinity) -> usize;
    pub fn entry_at_source(&self, source: usize) -> Option<usize>;
    pub fn line_of_source(&self, source: usize) -> Option<usize>;
    pub fn line_of_display(&self, display: usize) -> Option<usize>;
}
```

Conventions, stated once in the module docs:

- **Source is absolute UTF-8 bytes** - the same coordinate system as
  `InlineSpan`, `InlineParse` and `DecorationPiece`. This is deliberate:
  converting to block-local bytes is how unit bugs start.
- **Display is absolute UTF-16 code units**, block start included via
  `display_base`. A block-local map is `display_base = 0`; a viewport passes
  the accumulated UTF-16 length of the blocks before it. Never mix a local
  and a global display offset.
- **Units are decided once**: bytes in core, UTF-16 only in `DisplayMap`
  and the UI adapter. `TextBuffer` already has char<->UTF-16; add
  `byte_to_utf16`/`utf16_to_byte` one-liners (composed from
  `byte_to_char` + `char_to_utf16`) so Win32 callers never hand-compose the
  conversion.

### 2.2 Invariants

- **I1 - exact tiling.** Entries are ordered, non-empty in source, and tile
  the block source range; display ranges are contiguous from
  `display_base` and tile the block display range. One entry per decoration
  piece (`entries.len() == pieces.len()`) - coalescing is a layout concern.
- **I2 - widths.** `Text` contributes the UTF-16 length of its source slice;
  `Hidden` contributes 0; `Widget` contributes exactly 1 (`U+FFFC`
  placeholder, see 2.5).
- **I3 - lines tile the block.** Every line's source starts where the
  previous line's ended and the last ends at the block end; the same for
  display. `content_*` is nested in the line range, and the difference is the
  line break. Every source `\n` starts a new line, including hidden ones,
  except a `\n` inside a widget (2.5).
- **I4 - monotone.** `source_to_display` is non-decreasing, clamps to the
  block, and at every entry boundary equals the entry's display start
  (`= previous entry's display end`).
- **I5 - forward/inverse agreement.** For every valid source position `x`,
  `display_to_source(source_to_display(x), a)` is `x` when `x` is inside a
  text entry at a char boundary or at a widget boundary; for `x` inside a
  hidden run it is the run start (`Before`) or run end (`After`).
- **I6 - inverse totality.** For every display offset `d` in the block
  display range: `display_to_source(d, Before) <= display_to_source(d,
  After)`, and both map forward back to `d`.
- **I7 - surrogate clamp.** A display offset inside a surrogate pair maps to
  the pair's start (the same rule as `TextBuffer::utf16_to_char`).
- **I8 - origin independence.** Building the same block at a different
  `display_base` shifts every display offset by exactly that base; entries,
  lines and widths are otherwise identical.
- **I9 - reveal stability.** For any two `Reveal`s, the entry source ranges
  are identical (decoration piece ranges are stable across carets); only
  kinds and widths differ, by exactly the UTF-16 length of the toggled
  marker text.

### 2.3 Affinity, precisely

The forward map is single-valued and takes **no affinity**: the display
offset of a source position is the display width of the source prefix. This
is why `source_to_display` has one argument.

Affinity only disambiguates the inverse, where many source positions can
share one display offset:

- The preimage of `d` is `{ x : source_to_display(x) == d }`.
- Restrict it to *valid positions*: entry boundaries, plus char boundaries
  inside text entries. This is what keeps `display_to_source` from
  returning a byte inside an image's source or inside a hidden run.
- `Before` = the minimum of that set, `After` = the maximum.

Consequences to pin with tests:

- Hidden run `[a, b)` at display `d`: both `a` and `b` map to `d`;
  `Before -> a`, `After -> b`.
- Widget `[a, b)` at display `[d, d+1)`: the only valid preimage of `d` is
  `a` and of `d+1` is `b`, so both affinities agree at widget boundaries.
  A caret sitting *before* the widget in display is at source `a`; there is
  no source position "inside" it.
- Text: exact for every char boundary; affinity is irrelevant.
- At a block edge, clamp: `d = display_base` maps to block start,
  `d = display_end` maps to block end.

### 2.4 Line segmentation

Build lines during the entry walk, not by re-slicing the source:

1. Start a line at the block start.
2. For a `Text` or `Hidden` entry, split its source at every `\n`. The `\n`
   is the last byte of the line (a `\r` immediately before it belongs to the
   break too). The `\n`'s display width is 1 when text, 0 when hidden; a
   hidden break still terminates the line.
3. For a `Widget`, append the whole entry to the current line - never split
   (2.5).
4. Do not emit a phantom empty line after a final `\n`: a block ending at a
   line boundary has exactly as many lines as `\n`s (plus one when it does
   not end in `\n`).

Notes:

- `content_source`/`content_display` exclude the break (`\r\n` or `\n`), so
  layout never draws `\r`. The break's display width is
  `display.end - content_display.end` (1 for LF, 2 for CRLF, 0 if hidden).
- A fully hidden line is still a line (empty content). Whether layout
  collapses it is a layout policy; the map reports the structure.
- A lone `\r` not followed by `\n` is content, matching `TextBuffer`.
- `line_of_source`/`line_of_display` use the ropey rule - the last line whose
  start is `<= offset` - so an offset at a line start belongs to the new
  line and an empty line is visited.
- Empty block: no entries, no lines, `display()` is `base..base`.

### 2.5 Widget atomicity

A widget is one `DisplayEntry`, one display unit, and belongs to exactly one
`DisplayLine` - the line containing its source start. If the image source
contains a `\n` (link text may span lines), the line simply extends across
it: `DisplayLine::source` may contain several `\n`s. This is the deliberate
exception to "every `\n` splits", and the reason line count can be smaller
than source line count.

Invariants to assert:

- No line boundary falls strictly inside a widget source range.
- `source_to_display` is constant over `[a, b)` and jumps by 1 at `b`.
- `display_to_source` never returns a byte strictly inside `[a, b)`.
- Adjacent widgets stay distinguishable: with a 1-unit placeholder,
  widget one ends at `d+1` and widget two starts there; with 0 units they
  would collapse to the same display offset and caret placement between
  them would be impossible. Hence **Recommend 1 unit**, not 0.
- The entry keeps `node` and `WidgetKind`; add a stable
  `WidgetKind::cache_key()` (variant tag + payload hash) when the renderer's
  asset/size caches exist - **Option** now, cheap to add later.

### 2.6 Revision tags and viewport assembly

`BlockIndex` has no revision counter today. Add one:

```rust
impl BlockIndex {
    pub fn revision(&self) -> u64; // 0 after new, +1 per apply_edit
}
```

It is a field bumped at the top of `apply_edit`; definitions invalidation is
already tied to edits, so one counter covers both. It must **not** enter any
cache key - that would turn every edit into a full invalidation. It exists
for consumers to discard stale worker results.

```rust
pub struct DecoratedBlock {
    pub block_id: u64,
    pub revision: u64,     // index revision at decoration time
    pub content_hash: u64,
    pub source: Range<usize>,
    pub pieces: Vec<DecorationPiece>,
    pub display: DisplayMap,
}

pub fn decorate_viewport(
    cache: &mut InlineCache,
    index: &BlockIndex,
    blocks: Range<usize>,
    reveal: Reveal,
    display_base: usize,
) -> Vec<DecoratedBlock>;
```

The viewport walks blocks in order, accumulating the display base from each
`DisplayMap::display().end`. The document-wide source<->display prefix
summary (the display analog of the height summary) is **out of scope** - it
belongs to the layout lane; this unit only guarantees the per-block map and
the assembly rule.

### 2.7 Tests

Unit/property (in `display.rs` and `tests/display.rs`):

1. `entries_tile_source_and_display` - I1/I2 over hand-built pieces.
2. `text_width_is_utf16` - `é`, `中`, `🙂` (astral = 2 units).
3. `hidden_is_zero_width` - hidden inline marker and hidden block marker.
4. `widget_is_one_unit_and_atomic` - including a multiline image alt.
5. `affinity_inside_hidden_run` - `Before` = start, `After` = end.
6. `inverse_round_trip_every_display_offset` - for all `d`: I6.
7. `forward_round_trip_visible_positions` - I5.
8. `mid_surrogate_clamps` - I7.
9. `lines_cover_block` - CRLF, no trailing newline, empty block, fully
   hidden line, multiline definition, widget spanning a newline.
10. `line_of_source_matches_buffer_lines` - differential against
    `TextBuffer::char_to_line` on documents without a widget-embedded
    newline.
11. `base_only_shifts_display` - I8.
12. `reveal_changes_widths_not_boundaries` - I9 across several carets.
13. `differential_against_naive_unit_table` - the strongest oracle: expand
    entries into one `(source_char_start, source_char_end)` cell per UTF-16
    unit (widget = one cell over the whole source, hidden = none), then
    compare every source boundary and every display offset against the
    table. Naive O(n) build, exact answers, no shared code with the binary
    search.

Corpus-level (extend `tests/spec_conformance.rs`, reusing its harness):

14. For every block of every spec example and every sampled caret: build
    the display map, assert I1-I7 and the line invariants. The whole corpus
    is ~31 KB, so this is milliseconds.
15. `display_is_independent_of_document_position` - same block decorated at
    two offsets.

Performance:

16. `display_map_ms` in the bench over the viewport sample, with a baseline
    number recorded in the unit report. No timing assertion in tests.

### 2.8 Deliberately not in it

Fonts, widths, wrapping, line heights, DPI, widget intrinsic size, theme,
colors, resolved asset paths, async handles, document-wide display prefix
summary, `BlockMeta` (heading level, quote depth, code info, table info -
its own follow-up), and selection-based reveal.

## 3. Windows shell prototype

### 3.1 What can be written and validated on Linux

The thin-platform / thick-model split is what makes this possible:

- **`kern-view` (pure model)**: selection anchor/head with affinity, caret
  movement (left/right/up/down, word, line start/end, page), desired display
  column, viewport (top display offset, visible block range), reveal policy
  (caret -> `Reveal`), event/command enums, undo grouping hooks.
- **`kern-layout` (pure layout over a trait)**: `trait TextMetrics { fn
  advance(&self, text: &str, styles: StyleSet) -> f32; fn line_height(&self)
  -> f32; }` with a deterministic monospace mock; line breaking over
  `DisplayEntry`s (wrap at width, widget atoms never split, tab stops),
  line boxes, block heights, a height summary tree mapping scroll pixels to
  a block in O(log n), and hit-testing `(x, y) -> display offset -> source`.
- **`kern-platform` (traits + mocks)**: window events, text services,
  renderer, clipboard, clock. The `cfg(windows)` implementation lives in a
  submodule; a mock implementation drives tests.
- **`kern-shell` (binary)**: `#[cfg(windows)] mod win32;` with
  `fn main()` dispatching to it, and a `#[cfg(not(windows))]` main that
  prints "Windows only" - so `cargo test --workspace` stays green on Linux.

Headless integration test (the valuable part): feed a scripted event trace
(keys, resizes, scrolls, caret moves) through view + layout with the mock
metrics and assert:

- caret left/right never lands inside a hidden run or inside a widget: one
  press moves across the whole zero-width/atom span, affinity decides which
  side;
- up/down preserves the desired display column through wrapped and short
  lines, and across a widget (one column);
- home/end land on line content boundaries in display units;
- scroll -> visible block range via the height summary, and hit-test
  `(x, y)` -> source -> `(x, y)` round-trips on the mock;
- wrapping a line with a widget never splits the widget and never loses a
  UTF-16 unit (sum of line box widths == display width of the line);
- golden line-box snapshots for a few fixtures.

This validates the algorithms and the display-map integration. It does not
validate text shaping.

`cargo check --target x86_64-pc-windows-msvc` (after `rustup target add`) is
the one Windows-target validation available on Linux: it type-checks the
win32 module and the `windows` crate usage without linking. `cargo test
--target` cannot run. Whether the target is worth adding to the toolchain is
a repo policy question.

### 3.2 What needs a Windows machine

- DirectWrite: real shaping, font fallback, cluster metrics, font metrics.
- Direct2D/D3D: rendering, swap chain, glyph atlas, DPI scaling, dark mode.
- Win32 window: message pump, `WM_PAINT`, scroll bars, resize, focus,
  high-DPI transitions.
- TSF/IME composition - the hardest and least mockable.
- Clipboard formats, drag and drop, file dialogs, accessibility (UIA).
- Real latency: keystroke-to-present P99 against the 8 ms budget, and
  frame pacing under load.
- Anything about real message ordering, hangs or crashes.

A full cross-build/link is possible on Linux with `cargo-xwin`/`xwin`
(fetch the MSVC CRT + SDK, link with clang/lld) and produces an `.exe` that
still cannot run. **Option**, subject to `docs/dependencies.md`; the
type-check alone catches most win32 API mistakes.

### 3.3 Milestone split

- **M0 (Linux, this unit)**: crates above, mock metrics, headless event-trace
  tests, golden line boxes, `cargo check --target` for the win32 skeleton.
- **M1 (Windows)**: window opens, DirectWrite layout of one fixture,
  Direct2D present, caret moves and scrolls, no editing.
- **M2**: editing, incremental reparse, viewport decoration + display.
- **M3**: IME/TSF, clipboard, undo, accessibility.

Do not write hundreds of lines of unrunnable DirectWrite code: at M0 the
win32 layer should be a window skeleton plus trait impl stubs.

## 4. Conformance / mutation follow-ups

- **Display round trip in the spec lane.** KU-win-009 ideas §4.2 already
  listed "UTF-16 round trip once DisplayMap exists". When the display unit
  lands, add it to the per-block/per-caret loop (test 14 above) and keep the
  lane under ~1 s.
- **Cross-document cache soundness.** Reuse one `InlineCache` across every
  spec example with a deliberately small capacity (e.g. 8) and assert
  cached decoration equals uncached. Block ids restart at 0 per document, so
  this proves that `(block_id, content_hash, start_byte, definitions,
  parser)` is sufficient identity across documents - or exposes when it is
  not. It also exercises clear-on-full thousands of times.
- **Mutation ratchet.** KU-win-010 ideas §1.6: commit a
  `windows/mutants-baseline.txt` of accepted survivors and a `--gate` mode.
  `cache.rs` is cheap (`--lib`, seconds per mutant) so it should be a full
  run every time it changes; add the display module to the scope when it
  exists. Record which test selection produced each score.
- **Known survivor.** The recorded `subtract_widgets` `Claim` field mutant
  (KU-win-010 build report) is still unkilled. Add the direct unit tests
  proposed in KU-win-010 §1.8 for `subtract_widgets`, `make_disjoint`,
  `subtract`, `merge_ranges` and `segments` - one focused test per cluster,
  not per mutant.
- **Node-boundary carets + inverse text oracle** (KU-win-010 §2.1/2.2).
  Highest-value remaining conformance items; the inverse oracle (Text byte
  inside an inline node must be pulldown text) is the one that catches
  over-hiding.
- **Shared test support.** Move the pulldown mask oracle and fixture
  resolver to `tests/support/mod.rs` before the display tests copy them a
  third time.
- **Per-file mutation test selection** (KU-win-010 §1.2) still pays: with
  the cache tests now heavier, `cache.rs` should stay `--lib`-only, and
  `decoration.rs` should include `spec_conformance` and `decoration`.

## 5. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---:|---|
| 1 | **Viewport display map + UTF-16 + revision tags** | 5 | 3 | 3 | 0.83 | The layout lane cannot start without the source<->display contract; section 2 is the spec. |
| 2 | **Windows shell prototype M0** (headless view/layout + win32 skeleton) | 4 | 4 | 4 | 0.50 | Consumes rank 1's API; half of it is fully testable on Linux, the win32 half only type-checks. |
| 3 | **Cache refinements** (spans into `InlineParse`, stats; rebase only after the bench) | 3 | 2 | 2 | 0.75 | Cheap, independent, keeps the edit path honest. |
| 4 | **Conformance/mutation follow-ups** | 3 | 2 | 1 | 1.00 | Best ratio; locks correctness before the renderer depends on it. |
| 5 | **Marker semantics polish** (selection reveal, TaskBox checked, fence info) | 3 | 2 | 2 | 0.75 | Product-visible gaps; some feed the display map's entry kinds. |
| 6 | **Table structure + code metadata** | 3 | 3 | 2 | 0.60 | Needed for real table layout and an honest pipe policy. |
| 7 | **Break nodes + CR hiding** | 2 | 1 | 1 | 1.00 | Small, cheap, improves line segmentation honesty. |

Rank 1 is a strategic override of the raw ratio, as in KU-win-010: the
display map is the only contract the parallel layout lane cannot build
around. Rank 2 follows because it is the largest step toward the product and
can start the moment the display API exists. The two ratio leaders
(conformance, break nodes) are cheap filler units, not critical path.

### Recommended next 2

1. **Viewport display map + UTF-16 + revision tags.** Pure `kern-core`,
   fully testable on this host, unblocks layout. Deliver `DisplayMap`,
   `DisplayLine`, `DisplayEntry`, `Affinity`, `BlockIndex::revision`,
   `DecoratedBlock`/`decorate_viewport`, the naive-table differential, the
   spec-corpus round trip and the `display_map_ms` bench.
2. **Windows shell prototype M0.** Headless view model + mock-metrics layout
   + the `cfg(windows)` win32 skeleton, gated by a headless event-trace test
   and (if the target is installed) a Windows-target `cargo check`.

Runner-up: **cache refinements**. Swap it in for the shell if no Windows
machine or product decision is available in the cycle, or if the shell unit
grows past M0. Inside it, do the `Arc<[InlineSpan]>` unification and stats
first; rebase-on-hit only after `inline_cache_edit_revisit_ms` justifies it.

## 6. Rejected ideas, collected

- Storing block-relative ranges at rest and rebasing on every access: loses
  O(1) `Arc` identity or contaminates every consumer with a base offset.
- A second cache for decoration pieces before the display map exists: two
  invalidation domains for a 0.15 ms/frame walk.
- LRU/CLOCK eviction without a measured thrash scenario.
- Pinning without a renderer working set.
- Zero-width widget placeholders: adjacent widgets collapse to one display
  offset.
- Splitting a widget at a newline: breaks atomicity for a cosmetic line count.
- Affinity on the forward map: the forward mapping is single-valued.
- Mixing block-local and absolute display offsets in one API.
- Fusing decoration and display construction into one walk before measuring
  the second walk.
- Writing DirectWrite/Direct2D code that cannot run on this host beyond a
  type-checked skeleton.
- Putting `BlockIndex::revision` in a cache key: it would invalidate
  everything on every edit.
