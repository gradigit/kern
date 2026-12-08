# KU-win-013 refinement ideas - layout engine

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `kern-layout` M0 - `TextMetrics` + deterministic mocks, line
boxes over `DisplayMap` display lines, greedy wrap, `HeightSummary` (Fenwick
over line heights), viewport assembly, and hit testing, all headless. Measured
on the 3.8 MB fixture at width 960 with mock metrics: layout-build p50
**221.8 ms** for 27,096 blocks / 56,454 visual lines, caret-rect ~1.77 us/op,
point-offset ~1.52 us/op. The next consumer is the view, then the Win32 shell;
the next engineering problem is making the build incremental and cheap enough
for a keystroke.

## 0. What must not regress

The M0 contract is pinned by 53 tests. Every incremental cache, atom cache and
shaping backend must keep it exactly:

1. Per block, `LineBox.source`/`display` tile the block range exactly and in
   order; `content_*` nest inside; only the last visual line of a display line
   owns the break.
2. Every `DisplayLine`, visible or hidden, yields at least one visual line; no
   visual line crosses a display line.
3. Greedy wrap at the last whitespace that fits; hard break only when no break
   opportunity exists; one atom is never split; trailing whitespace may hang.
4. An astral char is one atom, its advance on the last unit, and no caret stop
   exists inside a surrogate pair.
5. A tab is one display unit with a position-dependent advance measured from
   the visual line start; tab stops restart on every wrapped line.
6. A widget is one atom whose advance is `widget_advance`, never the font
   width of `U+FFFC`.
7. Hidden runs are zero-width atoms; their source bytes stay attached to the
   visual line that owns the display position.
8. Viewport: scroll clamps to `[0, total - height]`; visibility is
   intersection; zero-height lines at the top boundary are skipped and ones
   between visible lines are included.
9. Hit testing clamps source to the block span, y to the document and x to the
   nearest caret stop; ties go left for `Before`, right for `After`; affinity
   resolves collapsed runs.
10. `HeightSummary` is exact: `f64` accumulation, one rounding on read.

Two invariants are implicit in the code and easy to break silently, so write
them down:

11. `caret_rect` and `offset_at_point` consume the same stop sequence
    (`walk_line_stops`), so a point and a caret agree exactly (report
    invariant 9). Any atom/shaping cache must serve both sides from one table.
12. `Layout::build` is pure and deterministic: same index, width, metrics,
    reveal -> identical layout. No clocks, no hash-order-dependent output.

And one honest gap that the M0 tests do not cover:

13. An atom is one **char**, not one **cluster**: a combining mark currently
    produces a zero-width caret stop inside a grapheme. Surrogate safety is
    guaranteed; cluster safety is not (see 2.7 and 4.3).

## 1. Incremental layout

### 1.1 There is no edit delta to consume

`BlockIndex::apply_edit` returns `()` (`block_index.rs:246`). `Block::id` is
stable for surviving blocks and `content_hash` is an FNV-1a hash of the raw
slice, container markers included (`block_index.rs:82-107`).

- **Recommend** `BlockIndex::revision() -> u64` bumped in `apply_edit` (also
  KU-win-012 ideas 1.7) plus a layout-side mirror of `(id, content_hash)` per
  block. One merge pass over old slots and new blocks yields the dirty range;
  no index API change beyond the counter.
- The reuse key is `(id, content_hash, reveal, definitions_generation)`.
  `id` alone is not enough: a reparse that produces the same number of blocks
  with the same kinds keeps ids (`block_index.rs:337-346`), so content can
  change under a stable id. `content_hash` alone is ambiguous for duplicate
  blocks and says nothing about reveal.
- **Recommend** keeping `apply_edit -> ()`. The delta is derivable, and the
  block index should stay a pure text model. **Option**: a
  `BlockIndex::diff_since(&snapshot)` helper if the merge pass shows up in a
  profile.
- Definitions: editing a reference definition changes inline parses of
  blocks whose own bytes did not change (KU-win-011). **Recommend** including
  `DefinitionMap::identity()` in a generation stamp; when it changes, dirty
  everything. Cheap and correct now, refine only with data.

### 1.2 Absolute coordinates are the trap

`LineBox` stores absolute `source`, `display`, `y`; `BlockLayout` stores
absolute `source`/`display`; `y` is materialized from the summary in a second
pass. After an edit every later block's ranges and y shift, so a "dirty blocks
only" update still touches all 56k lines - O(n) with a small constant, and the
y pass is inherently O(n) while y is a stored field.

- **Recommend** block-relative canonical storage: `BlockSlot { key, lines:
  Vec<LineBox>, height }` with line-local source/display ranges and line-local
  y. Absolute values come from accessors:
  - source: `block_byte_range(block).start + local`
  - display: `display_base(block) + local`, `display_base` a prefix over
    block display widths
  - y: `summary.y_for_block(block) + local_y`
  Expose an absolute `LineView<'_>` so renderers never do the arithmetic.
  This is an API break; make it now while only the layout tests depend on the
  public fields.
- **Option** (if the break is too costly): keep absolute fields and accept a
  linear rebase pass on every edit - 56k lines of a few additions is probably
  under 1 ms. It keeps the API but makes "incremental" mostly cosmetic and
  complicates anchoring. I would still break the API.
- **Reject** keeping absolute y as canonical: every edit then rewrites every
  later line box, and no cache above it can help.

### 1.3 Summary granularity: lines are the wrong unit

`HeightSummary` is a fixed-length Fenwick over lines with `rebuild` O(n) and
`update` O(log n); there is no insert/remove, and an edit that adds a line
shifts every later line index.

- **Recommend** a two-level index: a `BlockSummary` over blocks storing
  `(line_count, height_sum)` as an order-statistic prefix structure, plus
  per-block line prefix sums inside each `BlockSlot`.
  `line_at_y(y)` descends the block tree, then scans one block; a
  pathological 10k-line code block can get a lazily built per-block Fenwick.
- `BlockSummary::splice(blocks, heights)` for M1 may be implemented as a
  rebuild over 27k blocks. **Recommend** measuring it: if it is under ~0.2 ms,
  do not build a balanced tree yet; if not, swap in an implicit treap or
  weight-balanced tree behind the same private API (`summary.rs` already
  promises the tree is private).
- If the summary stays line-based for M1, add `splice(at, removed, inserted)`
  and document that it is O(n) internally; the differential test is unchanged.

### 1.4 Height estimation and anchoring

Only visible blocks (plus overscan) are laid out exactly; the rest need a
height. Two states per block: `Exact(f32)` / `Estimated(f32)`. Estimate from
the last exact height while the key is unchanged, else from
`display_line_count * line_height` (times a wrap factor if display lines can
wrap). When a block scrolls in, lay it out and replace the estimate; the
summary absorbs the delta.

- **Recommend** the layout returns a delta and never applies scroll:
  `LayoutDelta { dirty: Range<usize>, line_delta: isize, height_before_anchor:
  f32, height_after_anchor: f32, anchor_line: Option<usize> }`. The view owns
  the policy:
  - `Anchor::Caret` - keep the caret's line at the same screen y; the typing
    default: `scroll += new_y(caret_line) - old_y(caret_line)`.
  - `Anchor::ViewportTop` - keep the top visible line fixed (programmatic
    edits, scrollbar drags).
  - `Anchor::None` - content moves (resize, width change).
  Clamp afterwards to `[0, total - viewport_height]`.
- Edits below the anchor produce zero delta; edits above shift by exactly the
  height delta. Zero-height lines and empty blocks are already handled by the
  summary, so anchoring needs no special cases.
- Reveal is a height source too: revealing markers in the caret block can
  change its wrapping, so anchoring runs after the reveal rebuild.

### 1.5 Reveal-aware layout

`Layout::build` hardcodes `Reveal::NONE` (`layout.rs:141`). The view needs the
caret's block revealed and everything else hidden.

- **Recommend** `Layout::build_with_reveal(index, width, metrics, reveal)`
  (or a `Reveal` field on the request of the incremental engine).
- The incremental key includes each block's effective reveal. Moving the caret
  usually dirties two blocks (old, new); moving within a block dirties one.
  Decoration reveal is line-scoped, so many caret moves within a line produce
  identical maps - **Open** whether keying on the caret's line start is worth
  it; measure before adding the complexity.
- Hidden markers are zero-width atoms, so wrapping is reveal-safe, but
  revealed markers are visible text: a revealed line can wrap differently and
  change height. Expected; anchoring handles the scroll.

### 1.6 Resize: reuse maps, rewrap only

`DisplayMap` does not depend on width - only on text, reveal and definitions.

- **Recommend** keeping `InlineCache` and the per-block `DisplayMap`s in the
  engine across builds so `resize(width)` reruns only wrap/line/summary.
  Measure the split first (section 2): if maps are 30% of the build, resize
  drops from ~222 ms to ~150 ms for free.
- A viewport-limited layout makes resize cheap anyway (only visible blocks
  rewrap).

### 1.7 API sketch

```rust
pub struct LayoutEngine<M: TextMetrics> { /* metrics, width, slots, summary, generation, hit_cache */ }

pub struct BlockKey {
    pub id: u64,
    pub content_hash: u64,
    pub reveal: Option<usize>,
    pub definitions: u64,
}

pub struct LayoutRequest {
    pub reveal: Reveal,
    pub viewport: Option<(f32, f32)>, // scroll_y, height
}

pub struct LayoutDelta {
    pub dirty: Range<usize>,
    pub line_delta: isize,
    pub height_before_anchor: f32,
    pub height_after_anchor: f32,
    pub anchor_line: Option<usize>,
}

impl<M: TextMetrics> LayoutEngine<M> {
    pub fn new(index: &BlockIndex, width: f32, metrics: M) -> Self;
    /// Reconcile with the current index; idempotent. Never touches scroll.
    pub fn sync(&mut self, index: &BlockIndex, request: LayoutRequest) -> LayoutDelta;
    pub fn resize(&mut self, width: f32) -> LayoutDelta;
    /// Absolute-coordinate read view over the slots.
    pub fn layout(&self) -> LayoutView<'_>;
}
```

Names are placeholders; the contract is: `sync` is idempotent, returns a delta,
and scroll policy stays in the view.

### 1.8 Tests

- **Differential equality is the only test that matters.** Random edit
  scripts (insert/delete/replace, CRLF, astral, block split/merge, definition
  edit, caret moves, width changes). After each `sync`, every observable -
  line boxes, block ranges, total height, `line_at_y` at random y, hit tests
  at random points - equals a fresh full build of the same
  index/width/reveal.
- **Work proof, not just output proof.** A `CountingMetrics` wrapper: after an
  edit, the number of `advance`/`shape` calls is proportional to dirty blocks,
  not the document. Output equality alone would pass an implementation that
  silently rebuilds everything.
- Anchor: for an edit above the caret, `scroll + delta` keeps the caret's
  screen y within epsilon; below, delta is zero.
- Reuse: after a no-op edit (undo/redo to identical text), zero blocks are
  dirty.
- Summary splice against the naive prefix oracle under random insert/remove.
- Estimation: scrolling replaces estimates monotonically and the total
  converges to the exact build.

### 1.9 Rejected

- Reusing a block by id alone, or by hash alone.
- Absolute `LineBox.y` as canonical in the incremental engine.
- A line-level Fenwick with a hidden O(n) splice as the permanent design.
- Returning scroll offsets (not deltas) from layout: scroll is view state.
- A per-caret display cache keyed by caret offset (KU-win-012 1.8).
- Rebuilding the display map for a block whose `(id, hash, reveal)` did not
  change.

## 2. Performance: why 221.8 ms

### 2.1 Allocation inventory of one full build

27,096 blocks, 56,454 visual lines, 3,781,193 chars, width 960.

| Site | Count | Notes |
|---|---:|---|
| `InlineCache` per build (`layout.rs:130`) | grows | cold every build; nothing reused across builds |
| decoration pieces `Vec` per block | ~27k | `decorate_block_cached` |
| `DisplayMap` entries + lines `Vec` per block | ~54k | `from_pieces` |
| `DisplayMap.source` `String` per block | ~27k | `display.rs:158` |
| `BlockData.source` `String` per block | ~27k | `layout.rs:77` - duplicates the map's source |
| `display_line_atoms` `Vec<Atom>` per display line | 56,454+ | grows by push; 3.78M atoms at ~40 B = ~150 MB written, plus realloc copies |
| `wrap_atoms` `Vec<Range<usize>>` per display line | 56,454 | one per line |
| `LineBox` vec growth | ~17 reallocs | 56k x ~104 B = 5.9 MB |
| heights + Fenwick tree + backing | 3 | 56k entries |
| rope slicing per block | ~27k+ | `text_buffer().slice(...)` -> `String`, plus whatever `DisplayMap` does internally |
| widget `WidgetKind` clones (Strings) | per widget | image-heavy documents only |

Two multipliers matter more than any single row:

- Every atom is measured **at least twice**: once in `wrap_atoms`, once in
  `push_display_line` to compute `line_width` (`layout.rs:406-409`); a split
  re-measures the moved atoms again (`layout.rs:580-585`). That is >= 7.5M
  `advance` calls for 3.78M chars, before any re-measure.
- The source text is materialized more than once (rope slice in layout,
  `DisplayMap.source`, `BlockData.source`).

### 2.2 Hypotheses and their falsifiers

- **H1 - atom allocation/churn dominates.** Falsify by reusing one scratch
  `Vec<Atom>` per line and a 16-byte `Atom`; if the build does not drop >= 25%,
  H1 is wrong.
- **H2 - double measurement matters.** Fold width computation into the wrap
  pass; expect 10-20%.
- **H3 - display map/decoration is a large share.** Measure a maps-only loop;
  if >= 30%, cross-build map reuse (1.6) is the next win.
- **H4 - metrics call cost.** Compare `MockMetrics::monospace` with a
  `ConstMetrics` returning a constant; if < 5%, do not micro-optimize
  `advance`.
- **H5 - hit-test walk.** 1.5 us/op with an allocation per query: a cached
  stop table should bring it to ~100 ns.

### 2.3 Measurements that decide, in order

1. Phase timers in the bench binary only (map, atoms, wrap, line push,
   summary, y). `layout-bench` exists; add phases behind a flag.
2. Counting global allocator in the bench: allocations, bytes, peak. Turns
   the table above into data.
3. `perf record -g` (or `cargo flamegraph`) on the release bench.
4. Block-count scaling: build on prefixes of K blocks (10, 100, 1000, all) to
   confirm linearity, get per-block cost, and predict viewport-limited cost
   before implementing it.
5. Peak/retained RSS of a `Layout` kept alive: decides whether retaining
   every `DisplayMap` is allowed.

### 2.4 Optimizations ranked (after measurement)

- **P1** Scratch buffers + compact atoms: `Vec<Atom>` cleared per display line
  instead of reallocated; `Atom { source: u32, display: u32, advance: f32,
  kind: u8, flags: u8 }` = 16 B (document the 4 GB source limit, or keep
  `usize` for source). Expected largest single win.
- **P2** One measurement pass: `wrap_atoms` returns `(ranges, widths)` and
  `push_display_line` stops re-measuring.
- **P3** Fuse atomization into wrapping: the builder only needs line start,
  current x, last break and each atom's advance; stream atoms without storing
  them. Hit testing rebuilds per line on demand (with P5).
- **P4** Cross-build reuse: keep `InlineCache` and maps in the engine; resize
  only rewraps.
- **P5** Per-line caret stop cache for hit testing: `Vec<(u32 display, f32
  x)>` built lazily for visible lines, LRU-bounded, binary search by x and by
  display. Serves both `caret_rect` and `offset_at_point` (invariant 11).
  Also early-exit `x_at_display` past the target.
- **P6** Store source once: drop `BlockData.source` and expose
  `DisplayMap::source()` (KU-win-012 1.1), or share `Arc<str>`.
- **P7** Pre-size `LineBox`/`heights` from block display lengths.

### 2.5 Hit testing

1.5-1.8 us/op is not a CPU problem, it is an allocation in the input path:
`walk_line_stops` re-atomizes the whole display line on every query and
`display_line_atoms` allocates a `Vec`. Mouse moves call this at 100+ Hz. P5,
or at minimum a scratch buffer, is required before the shell handles mouse
input. The stress fixture's long fenced-code lines are the worst case, which
is exactly what the bench measures - good.

### 2.6 Memory

`Layout` retains, per block, a `DisplayMap` (entries, lines, source),
`BlockData.source`, and line boxes. Measure it with the counting allocator; if
a 3.8 MB document retains ~100 MB, the app must keep maps only for the
viewport + caret block and rebuild on demand for hit testing (a block map is
microseconds). Decide with data, but shape `LayoutView` so maps are not
required to be retained.

### 2.7 Atomization is not cluster-aware

`display_line_atoms` emits one atom per char (`layout.rs:508-525`) and
`walk_line_stops` emits a stop at every atom boundary. A combining mark is a
zero-width caret stop even though the metrics contract says a cluster's
advance lives on its last unit. M0 tested astral pairs (one atom) but not
combining marks.

- **Recommend** fixing it when shaping lands (atoms become clusters, 4.3), and
  adding the combining-mark regression now with mock proportional metrics
  (base + U+0301) asserting the stop set. It will fail today - that is the
  point.

## 3. Next units

### 3.1 kern-view M0

Purpose: the entire interaction state machine, headless.

```rust
pub struct Caret { pub source: usize, pub affinity: Affinity } // block derived from layout
pub struct Selection { pub anchor: Caret, pub head: Caret }
pub struct ViewState { pub caret: Caret, pub selection: Selection, pub desired_x: Option<f32>, /* .. */ }

pub enum Motion { Left, Right, Up, Down, WordLeft, WordRight, Home, End, PageUp, PageDown, DocumentStart, DocumentEnd }
pub enum Event {
    Key(Key), Text(String),
    MouseDown { point: Point, modifiers: Modifiers }, MouseDrag(Point), MouseUp, Wheel(f32),
    Resize { width: f32, height: f32, dpi: f32 }, Focus(bool), Timer,
}
pub enum Command {
    Redraw, ScrollTo(f32), RequestLayout(LayoutRequest), SetCursor(CursorShape),
    Copy, Cut, Paste, SetComposition(Option<Composition>),
}
```

Contents, exactly:

- Caret normalization after every move (char boundary, not inside a widget or
  surrogate pair) via `DisplayMap::is_caret_position` /
  `normalize_caret_position`.
- Horizontal motion in display space with affinity (KU-win-012 1.12): right =
  `display_to_source_with(d+1, After)`, left = `(d-1, Before)`; crossing
  soft-wrap and block boundaries uses `Layout::line_at_display`.
- Vertical motion: `caret_rect(caret)` for x, then `offset_at_point(x, y +/-
  line_height)`, preserving `desired_x` until a horizontal move clears it.
  This is exactly what the M0 hit-testing API supports.
- Home/End on `content_display` boundaries, not `display` (which includes the
  break).
- Word motion with a documented class table (alphanumeric + `_`); page motion
  from the viewport height.
- Selection: Shift+move extends `head`; double-click word and triple-click
  line optional; anchor kept with its own affinity.
- Reveal policy: `Reveal::caret(caret.source)` for the caret's block,
  `Reveal::NONE` otherwise; emits a `LayoutRequest`.
- Clipboard policy, pure and testable now: `copy_text(layout, selection,
  flavor) -> String` with `Plain` = visible display text, `Markdown` = source;
  cut also deletes the source range; paste inserts at the caret. Product
  default: Copy = what you see, "Copy as Markdown" = source.
- Display list for painting:
  `display_list(&LayoutView, &Viewport, &ViewState, &Theme) -> Vec<PaintOp>`
  with `PaintOp::{Text { x, y, display: Range<usize>, style }, Widget { rect,
  node }, Caret(Rect), Selection(Rect), Composition { rect, text }}`. A
  selection spanning wrapped lines is one op per line segment. This seam lets
  GDI, Direct2D and accessibility consume the same output.
- `Key::from_vk` is a pure function here, so the Win32 module never decides
  anything.
- Tests: scripted traces - left/right never lands in a widget or surrogate
  pair, one press crosses a hidden run, up/down preserves desired x across
  wraps and widgets, home/end, scroll -> viewport, reveal only the caret
  block; selection copy/cut/paste golden strings; display-list goldens as
  readable text.

Not in view M0: window, HWND, clipboard syscalls, IME. **Open**: undo - a
simple undo stack is pure and makes typing usable, but can be M1.

### 3.2 kern-shell M0

Purpose: the thinnest Win32 host that executes the view's commands; every
decision lives in view.

- `main`: on Windows `win32::run(args)`; otherwise build a small in-memory
  document, run a scripted event trace through view + layout, and print the
  display list - so `cargo run -p kern-shell` is meaningful on Linux.
- `win32` module (`#[cfg(windows)]`, `windows` crate under
  `[target.'cfg(windows)'.dependencies]`, minimal features):
  `RegisterClassExW`, `CreateWindowExW`, `ShowWindow`,
  `GetMessageW`/`TranslateMessage`/`DispatchMessageW`, `WM_PAINT` (execute
  the display list with GDI), `WM_SIZE`, `WM_DPICHANGED` (scale only),
  `WM_KEYDOWN`/`WM_CHAR`/`WM_UNICHAR`,
  `WM_MOUSEMOVE`/`WM_LBUTTONDOWN`/`WM_LBUTTONUP`/`WM_MOUSEWHEEL`,
  `WM_SETCURSOR`, `WM_IME_*` stub, `WM_DESTROY`.
- App state: `BlockIndex`, `ViewState`, `LayoutEngine`, scroll, viewport,
  dpi; file path from argv (or an embedded sample); Ctrl+S save optional.
- GDI executor: monospace font, `ExtTextOutW` per text op, `FillRect` for
  caret/selection; DIPs -> physical px via `MulDiv(dpi, 96)`.
- Gate: `cargo check --workspace --target x86_64-pc-windows-gnu` (verified to
  work on this host in KU-win-012 ideas 3) plus a Linux CI job so the module
  cannot rot. No MinGW/Wine install: a linked exe could not run here anyway.
- Keep it under a few hundred lines. If a decision appears in the win32
  module, move it to view.

**Recommend** painting with GDI in M0: it closes the loop window -> input ->
view -> layout -> pixels with zero DirectWrite risk, and makes the next Windows
session a real app instead of a blank window. The display-list seam means the
GDI code is throwaway without touching view.

### 3.3 What M0 does not validate

Shaping, font fallback, DirectWrite metrics, Direct2D/D3D, swap chain, DPI
transitions, real message ordering, TSF, accessibility, real keystroke
latency. Say so in the unit report.

### 3.4 kern-layout API additions collected

Needed by the units above, in dependency order:

1. `Layout::block_at_source(source) -> Option<(usize, usize)>` (currently
   `block_for_source` is `pub(crate)`).
2. `Layout::build_with_reveal(...)` / a reveal field on the incremental
   request.
3. `Layout::line_y(line) -> f32` (or absolute `LineView`) once y is
   block-relative.
4. `Layout::rect_of_display_range(range) -> Option<Rect>` for the IME
   candidate window and composition underline.
5. `LineBox.display_line: usize` so a painter can ask the map for the line's
   text without a `line_of_source` round trip.
6. `DisplayMap::line_text(line)` / `line_runs(line)` (KU-win-012 1.1) - the
   shaping input and the styled paint input.

## 4. DirectWrite metrics adapter

### 4.1 The trait must change before DW lands

`TextMetrics::advance(ch)` is context-free: no kerning, no ligatures, no
script, no bidi. DW shapes runs, not chars. Keep `advance` as the mock-friendly
default and add a run API:

```rust
pub struct ShapedLine {
    /// Per UTF-16 unit. Cluster rule: only the last unit of a cluster carries
    /// the advance, so caret x is monotone and no stop exists inside a cluster.
    pub advances: Vec<f32>,
    /// Cluster start (UTF-16) per unit, non-decreasing.
    pub clusters: Vec<u32>,
    pub ascent: f32,
    pub descent: f32,
}

pub trait TextMetrics {
    fn advance(&self, ch: char) -> f32;

    /// Default: map each char through `advance`. DW overrides this.
    fn shape_into(&self, text: &str, styles: StyleSet, out: &mut ShapedLine);

    fn widget_advance(&self, widget: &WidgetKind, max_width: f32) -> f32;
    fn line_height(&self, styles: StyleSet) -> f32;
    fn ascent(&self, styles: StyleSet) -> f32;
    fn tab_advance(&self, x: f32) -> f32 { /* as today */ }
}
```

- **Recommend** `shape_into` with a caller-owned buffer: it keeps the
  per-line allocation out of the layout loop (2.4 P1).
- **Recommend** `line_height`/`ascent` take styles: headings and code can be
  taller; the summary already stores per-line heights.
- Prerequisite: the exact line text. `DisplayMap::line_text` / `line_runs`
  are not implemented yet; add them before DW (3.4).

### 4.2 The DW pipeline

`DwMetrics` lives in a `#[cfg(windows)]` platform crate; `kern-layout` stays
`#![forbid(unsafe_code)]`.

1. Own one `IDWriteFactory`; `IDWriteTextFormat` per `StyleKey` (family, size,
   weight, style, stretch); `IDWriteFontFallback` from the factory.
2. Encode the line to UTF-16 into a reused buffer.
3. `IDWriteTextAnalyzer::AnalyzeScript` (implement `IDWriteTextAnalysisSource`)
   -> script runs; `AnalyzeBidi` in the same pass.
4. Split each script run into font runs with
   `IDWriteFontFallback::MapCharacters` -> `(font, mapped_length, scale)`.
5. Per font run: `GetGlyphs` (indices, props, glyph -> cluster map), then
   `GetGlyphPlacements` (advances, offsets).
6. Reduce glyphs to text units: a glyph's cluster is
   `[cluster[g], cluster[g+1])` for LTR; add the advance to the cluster's last
   unit, zero to the rest, times the fallback scale. Reverse RTL runs or
   defer them (see 4.6).
7. `ascent`/`descent` from `IDWriteFontFace::GetMetrics`, design units scaled
   by `size/em`.

### 4.3 Cluster contract

- A caret stop exists only at a cluster boundary. Interiors of a ligature or
  of base+combining are not stops. This is exactly the gap in 2.7:
  atomization should consume `clusters`, not `chars`.
- Test vectors (pure, Linux-testable): `"fi"` ligature advances `[0, 8]`,
  `"e\u{0301}"` `[0, 8]`, `"a中"` `[8, 16]`, `"🙂"` `[0, 16]`.
- **Recommend** extracting the reduction as a pure function
  `reduce_clusters(clusters: &[u16], glyph_advances: &[f32], text_len: usize)
  -> Vec<f32>` and testing it exhaustively; only COM plumbing stays untested.

### 4.4 Other policy

- **Recommend** shaping in DIPs; the renderer scales by `dpi/96`.
  `WM_DPICHANGED` must not invalidate layout - only paint scale (and font size
  if the user opted into DPI-scaled fonts). Pin this now.
- Tabs: keep layout's tab stops (currently 4 spaces) as a documented layout
  constant, not a metrics property. DW's incremental tab stop defaults to 8
  average-char widths and we are not using DW line breaking anyway.
- Widgets: never shaped; width from intrinsic image size in DIPs, capped to
  the wrap width.
- Cache shaped lines by `(text hash, StyleKey, font generation)`; hang it off
  the same block slot the layout engine already keeps.

### 4.5 Testing without Windows

- `cargo check --target x86_64-pc-windows-gnu` for the COM code (verified on
  this host).
- Pure reducers and font-run splitting tested on Linux with synthetic inputs.
- A `dw-golden` binary (`cfg(windows)`) dumps JSON `(text, style, advances,
  ascent)` for a corpus; commit it and replay it in a Linux test through the
  same reducer. That keeps the adapter honest against real DW output without
  a Windows CI host.
- A `FakeMetrics` built from the golden file exercises the layout path end to
  end on Linux.

### 4.6 Open

- Ligatures: snap the caret to cluster boundaries (simple) or interpolate
  inside the ligature (DW hit testing does proportions). **Recommend** snap
  for M0, revisit with user testing.
- Bidi: DW returns levels but the display map is logical order. Full bidi
  needs visual reordering in layout and visual-line caret movement. Defer,
  but do not bake LTR-only assumptions into `LineBox` (store logical ranges;
  x is per line).
- Font fallback of markdown markers vs body text: decided by the style set;
  DW fallback handles missing glyphs.

## 5. IME/TSF, clipboard, accessibility

| Concern | Earliest honest entry | Prerequisites | Pure part now |
|---|---|---|---|
| Clipboard | view M0 (policy) + shell M0 (Win32) | selection model | `copy_text`/`cut`/`paste` policy in view |
| IME (IMM32 messages) | shell M1, after caret rect + painting | display-list composition op, caret rect, `composition_source_range` | `Composition` state in view |
| TSF | M2+, after the app is usable | `ITextStoreACP`, key event sink, undo grouping | none - COM only |
| Accessibility (UIA) | M1/M2 | stable text/selection model, caret rects | `A11ySnapshot` in view |

- Clipboard: **Recommend** Copy = visible display text (product default),
  Copy as Markdown = source; Cut deletes the selection's source range; Paste
  inserts `CF_UNICODETEXT` at the caret through `BlockIndex::apply_edit`.
  Win32 plumbing is ~50 lines in shell; the policy is testable now. CF_HTML
  later.
- IME: a composition is provisional text. **Recommend** modelling it in view
  as `Composition { display_range, text }`, painting an underline and the
  candidate window at `caret_rect`, and committing through the display map on
  `GCS_RESULTSTR`. `WM_IME_*` works without TSF; use it first. TSF buys
  reconversion, input scopes and proper candidate UI at a large COM cost - do
  it when input quality is a product priority, not before. Prerequisite:
  `DisplayMap::composition_source_range` (KU-win-012 1.6) so a composition
  never deletes hidden markers.
- Accessibility: **Recommend** keeping `A11ySnapshot { text: display text,
  selection_display: Range<usize>, caret_display: usize }` pure in view so the
  UIA `ITextProvider`/`ITextRangeProvider` later is a thin mapping. High
  contrast from the start: theme tokens, no hardcoded colors in PaintOps.

## 6. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **kern-view M0** (caret, selection, motion, reveal, clipboard policy, display list, event trace) | 5 | 3 | 2 | 1.00 | Pure and fully testable; every later UI unit consumes its events. |
| 2 | **kern-shell M0** (win32 skeleton + GDI executor of the display list) | 4 | 2 | 2 | 1.00 | Small, check-only, and makes the next Windows session a real app. |
| 3 | **kern-layout M1** (viewport-limited build, map reuse, anchoring, then dirty-block incremental) | 5 | 4 | 3 | 0.71 | The correctness-heavy one; do after the view has a real edit loop to drive it. |
| 4 | **Layout perf pass** (P1/P2/P5 from 2.4) | 3 | 2 | 1 | 1.00 | Fold into M1 after the phase profile; do not guess. |
| 5 | **DirectWrite metrics adapter** | 4 | 4 | 3 | 0.57 | Needs the trait extension and display line accessors first; best done with a Windows host available. |
| 6 | **IME composition (IMM32)** | 3 | 3 | 2 | 0.60 | Needs shell M1 + painting + composition ranges. |
| 7 | **Accessibility (UIA text provider)** | 3 | 4 | 2 | 0.50 | Shipping requirement, but only after the model is stable. |
| 8 | **Clipboard Win32 plumbing** | 2 | 1 | 1 | 1.00 | Tiny; bundle with shell M0 if Ctrl+C/V is wanted immediately. |

### Recommended next 2

1. **kern-view M0.** It is the brain of the app, pure, and fully testable on
   Linux. Include the display-list painter and the clipboard policy so the
   shell has nothing to decide.
2. **kern-shell M0.** Thin Win32 host plus GDI executor of the display list;
   gate on the GNU-target check and a Linux CI job. Together with view M0 it
   converges on a runnable app: window, typing, caret, selection, scrolling,
   pixels.

Runner-up: **kern-layout M1**, starting with the cheap half - viewport-limited
build + map reuse + anchoring - because a viewport build is likely ~0.2-1 ms
(scaling to be measured in 2.3 step 4) and may make full dirty-block
incremental unnecessary for the first usable app. DirectWrite waits for a
Windows host and the trait extension.

## 7. Rejected ideas, collected

- Absolute `LineBox.y` as the canonical coordinate in an incremental engine.
- Reusing a block by id alone or hash alone; a line-level Fenwick as the
  permanent summary.
- Returning scroll positions instead of deltas from layout.
- A per-caret display cache keyed by caret offset.
- Retaining every block's `DisplayMap` without a memory measurement.
- Optimizing the atom pass before a phase profile exists.
- Per-char metrics as the final `TextMetrics` shape (it cannot express DW
  shaping).
- Shaping in physical pixels; layout should be in DIPs and paint scales.
- DW line breaking: we own wrapping (hanging whitespace, widgets, tabs).
- Grapheme logic inside `DisplayMap`; clusters are a metrics/layout contract.
- DirectWrite/Direct2D before the display-list seam and the GDI placeholder.
- TSF before IMM32 composition and before the app is usable.
- UIA before the text/selection model is stable.
