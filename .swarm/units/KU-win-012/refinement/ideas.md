# KU-win-012 refinement ideas - display map

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `DisplayMap` over `decorate_block` output - `DisplayEntry`
(`Text`/`Hidden`/`Widget`/`LineBreak`), a line table, forward
`source_to_display(offset, affinity)` and inverse
`display_to_source_with(offset, affinity)`, with absolute source bytes and
absolute UTF-16 display units chained by `display_base`. The naive
one-cell-per-UTF-16-unit differential and the spec-corpus sweep already pin the
core contract. Measured `display_map_ms` p50 0.29 ms for the bench's
(block, reveal) sample.

## 0. What must not regress

1. Source is absolute UTF-8 bytes; display is absolute UTF-16 code units;
   `display_base` only shifts display, never changes entries, widths or kinds.
2. Entries tile both coordinate systems exactly and in order; widgets are one
   atomic entry of one unit, never split by a claim or a newline.
3. The forward map is single-valued outside a widget; affinity only
   disambiguates the inverse (`Before` = smallest preimage, `After` = largest)
   and the two affinities at a hidden run give one display offset, two source
   positions.
4. No inverse result ever lands inside a surrogate pair (clamp to the pair
   start) or strictly inside a widget.
5. Every `\n` outside a widget ends a line, hidden or not; `\r\n` is one break
   and `\r` is never content; no phantom trailing line; a widget containing
   `\n` belongs to exactly one line.
6. `from_pieces` panics only for decoration bugs (gap, overlap, char split,
   wrong source), never for a valid tiling.
7. Reveal changes widths and kinds, not entry source ranges (images excepted:
   a revealed image is re-partitioned source, not a widget).
8. The naive unit-table differential stays the oracle. Every new fast path or
   index must be differential-tested against it, not against another binary
   search.

## 1. Display map refinements

### 1.1 Expose the source and the per-line text/runs

`DisplayMap` owns the block source but exposes no accessor, and there is no
way to get the exact string layout should shape. Every layout consumer would
have to re-slice the document and re-derive hiding - duplicating the one thing
the map exists to decide.

```rust
impl DisplayMap {
    pub fn source(&self) -> &str;
    pub fn entry_text(&self, entry: usize) -> &str;   // source slice of one entry

    /// The exact UTF-16 string of a line's content: text entries are their
    /// raw source, a widget is U+FFFC, hidden entries are empty, the break is
    /// excluded.
    pub fn line_text(&self, line: usize) -> String;

    /// Styled runs for layout, in display order.
    pub fn line_runs(&self, line: usize) -> impl Iterator<Item = DisplayRun<'_>>;
}

pub struct DisplayRun<'a> {
    /// Sub-range of the line's content display range.
    pub display: Range<usize>,
    pub source: Range<usize>,
    pub text: &'a str,             // "\u{FFFC}" for a widget
    pub styles: StyleSet,
    pub widget: Option<(&'a WidgetKind, usize)>, // kind, node
}
```

**Recommend.** The load-bearing invariant is

```
line_text(l).len_utf16() == lines[l].content_display.len()
```

for every line of every block: it is the proof that the map's display
coordinate *is* the UTF-16 offset of the string DirectWrite will see. The CRLF
retraction path is exactly where a naive implementation breaks (a `\r` that
lives in the previous entry is excluded from `content_source`), so test the
invariant on CRLF, hidden breaks, astral text and widgets.

`line_runs` should merge adjacent text entries with equal styles by default
(fewer shaping runs); keep `entries()` unmerged as the 1:1 view for debugging.

### 1.2 Range mapping (selection, clipboard, IME)

Point mapping cannot express a selection. Add explicit range primitives and
keep the policy in the caller:

```rust
impl DisplayMap {
    /// Outer image: full widgets touched, hidden runs included.
    pub fn source_to_display_range(&self, range: Range<usize>) -> Range<usize>;

    /// Widest preimage: (Before, After).
    pub fn display_to_source_range(&self, range: Range<usize>) -> Range<usize>;

    /// Explicit affinities for callers with their own policy.
    pub fn display_to_source_range_with(
        &self,
        range: Range<usize>,
        start: Affinity,
        end: Affinity,
    ) -> Range<usize>;
}
```

Policy table (pinned with tests):

| Input | Result | Why |
|---|---|---|
| source `0..4` of `*em*` | display `0..2` | whole construct |
| source `1..3` (`em`) | display `0..2` | content |
| source `0..1` (leading `*`) | display `0..0` | hidden is zero width |
| source `a..b` of a widget | display `d..d+1` | atomic: touching it selects it |
| display `0..2` of `*em*`, `(Before, After)` | source `0..4` | widest preimage includes both markers |
| display `0..2` of `*em*`, `(After, Before)` | source `1..3` | visible text only |

Properties to test on every corpus block and random piece list: endpoints are
entry boundaries; `r ⊆ display_to_source_range(source_to_display_range(r))`;
`source_to_display_range(display_to_source_range(d)) ⊇ d`; monotone in both
directions; a range entirely inside one widget or one hidden run collapses as
the table says.

**Important design point:** do not bake selection policy into the map. A
selection is two carets, and each caret is `(display offset, affinity)` - at a
hidden run the same display offset is two distinct source positions. If the
view stores per-endpoint affinity (see 1.12), mapping a selection is mapping
its two endpoints and reordering; the range helper is only for hit-test
clipping, clipboard extraction and IME checks.

### 1.3 Entry lookup in display space

`entry_at_source` exists; its mirror does not, and layout needs it for "which
style/widget is at this display offset".

```rust
pub fn entry_at_display(&self, offset: usize) -> Option<usize>;
/// The run of zero-width entries sharing `offset` (empty when none).
pub fn empty_run_at_display(&self, offset: usize) -> Range<usize>;
```

Rule: `entry_at_display` is the last entry with `display.start <= offset`,
clamped, mirroring `entry_at_source`; at a boundary it prefers the entry
starting there (the text after wins over the text before), and `offset ==
display().end` returns the last entry. `empty_run_at_display` exists because
that preference is wrong for a caret: a hidden run has several entries at one
offset and affinity picks the side. Document the two rules side by side and
test them at block edges, at widget boundaries and between adjacent hidden
runs.

### 1.4 Caret validity and normalization

The inverse can legitimately return positions that are not caret positions
(widget interiors) and the view will keep re-asking.

```rust
impl DisplayMap {
    /// Char boundary, in the block, not strictly inside a widget.
    pub fn is_caret_position(&self, source: usize) -> bool;
    /// Clamp to the block, floor to a char boundary, snap a CRLF interior
    /// position after the break, snap a widget interior position to the
    /// widget start.
    pub fn normalize_caret(&self, source: usize) -> usize;
}
```

Positions *inside* a hidden run are valid caret positions (the marker is
editable when revealed) - do not exclude them. Add `#[should_panic]` tests for
the `from_pieces` contract (gap, overlap, char split, source mismatch) while
touching this area; the panic is part of the public contract and is currently
untested.

### 1.5 Line metrics

```rust
impl DisplayLine {
    pub fn break_source(&self) -> Range<usize>;   // content_source.end..source.end
    pub fn break_display(&self) -> Range<usize>;  // content_display.end..display.end
    pub fn is_display_empty(&self) -> bool;       // fully hidden line
}
impl DisplayMap {
    pub fn line_of_entry(&self, entry: usize) -> Option<usize>;
}
```

The one real ambiguity: a hidden break gives two lines the same display
start, and `line_of_display` returns the later one (ropey rule). A caret drawn
at the end of the earlier line wants `(offset, Before)`, one at the start of
the later line wants `(offset, After)`.

```rust
pub fn line_of_display_with(&self, offset: usize, affinity: Affinity) -> Option<usize>;
```

Rule: compute the later line as today; for `Before`, if the previous line's
`display.end == offset` return the previous line. Keep plain
`line_of_display` = `After` so hit-testing is unchanged. **Recommend**, it is
~6 lines and removes a rule every consumer would otherwise re-implement.

`is_display_empty` matters because layout must still emit a (zero-width) line
box for a fully hidden line if it wants selection to visit it; that is layout
policy, the map just reports it.

### 1.6 IME composition ranges

TSF works on UTF-16 offsets of whatever text store the app exposes. In this
editor the store should be the *display string* (the WYSIWYG text), so a
composition range is a display range and must be translated to a source range
that is safe to replace.

```rust
/// Source range a composition over `display` may replace, or None when the
/// range is not editable as text.
pub fn composition_source_range(&self, display: Range<usize>) -> Option<Range<usize>>;
```

Rules (**Recommend**, pin each with a test):

- `None` when any `Widget` or `LineBreak` entry intersects the range with
  non-empty overlap: an image atom cannot host a composition and a break is
  not text.
- `None` when a `Hidden` entry lies strictly between the first and last
  covered text entries: replacing the range would delete Markdown markers
  the user cannot see. Example: composing across `a *b*` maps to source that
  includes the `*` - reject; the shell can compose a smaller range.
- Otherwise the range is the first covered text entry's source start to the
  last one's source end; this trims zero-width markers at both ends instead of
  using the widest preimage.
- Collapsed range: map the point with `display_to_source`, require
  `is_caret_position`, return `point..point`.
- The result is always on char boundaries and inside one block; the shell
  clips a document-wide composition at block boundaries before calling.
- TSF offsets can fall inside a surrogate pair; the existing clamp rule
  handles that, but a composition endpoint that clamps should be re-read from
  the store before committing.

The candidate-window rectangle needs layout (`rect_of_display_range`), not
the map; note the dependency and do not add screen geometry here.

### 1.7 Revision tags: keep them out of `DisplayMap`

`BlockIndex` still has no `revision()`, and `DisplayMap` derives
`PartialEq` - the differential test asserts `from_pieces(..) == build(..)`.
Adding a revision field to `DisplayMap` would either break that equality or
force a hand-written `PartialEq` that ignores a field (a type lying about its
own identity).

- **Recommend**: add `BlockIndex::revision() -> u64` (a field bumped in
  `apply_edit`, never part of any cache key) as in KU-win-011 ideas 2.6, and
  put the stamp on a wrapper in the layout/shell lane:

```rust
pub struct DecoratedBlock {
    pub block_id: u64,
    pub revision: u64,
    pub content_hash: u64,
    pub reveal: Reveal,
    pub map: DisplayMap,
}
```

- **Option**: `Reveal` gains `Hash` (it already has `Eq`) so it can be a cache
  key component.
- **Reject**: revision inside `DisplayMap`, or in the `InlineCache` key.

### 1.8 Caching per (block, reveal): measure before building

Facts: 0.29 ms p50 for the bench's whole (block, reveal) sample - two carets
per sampled block plus the reference-link section - so even a viewport the
size of that sample is ~4% of the 8 ms frame, and a 50-block viewport is a
fraction of it. There is no renderer yet.

- **Reject for now**: a display cache. Add `display_map_viewport_ms` to the
  bench when the layout lane exists and revisit with data.
- If it ever matters, the shape is: cache only `Reveal::NONE` maps (at most
  the caret's block is revealed), key = `(block_id, content_hash,
  definitions identity, INLINE_PARSER_VERSION)`, and since `display_base` is
  additive, store the map at base 0 plus a `shifted_by(delta)` that rewrites
  display ranges in O(entries) instead of re-walking decoration.
- Keying on the caret offset is worthless: the caret moves every keystroke
  and inline reveal is node-scoped (closed interval), not line-scoped.
- A cached map owns its source `String`; bound the cache by entries, not bytes,
  until `heap_size` says otherwise (same rule as KU-win-011 1.3).

### 1.9 Widget width is a logical unit, not a pixel width

The 1-unit `U+FFFC` placeholder is the *text offset* the widget occupies, which
keeps display offsets equal to the UTF-16 offsets of a layout string with one
`U+FFFC` per widget. It is not the widget's advance: the font's width for
`U+FFFC` is meaningless. Layout must either split the line string at widget
boundaries and advance by the widget's intrinsic width between runs, or use
DirectWrite's inline-object support so the layout accounts for the object width
while keeping the same UTF-16 offsets. The mock metrics should have a separate
`widget_advance`, never `advance_of('\u{FFFC}')`.

**Recommend** documenting this in `DisplayKind::Widget` and in the layout
crate, because "one unit = one pixel-ish thing" is the natural wrong reading.

### 1.10 Query complexity on long lines

`utf16_prefix`/`source_at_prefix` are O(chars in the entry). Plain text is one
entry per line, so a caret query on a 1 MB single-line block is O(1 MB) - the
corpus max of 167 units hides this because the fixture has short blocks.

- **Recommend**: an ASCII fast path (`if slice.is_ascii() { return offset -
  entry.source.start }`) - vectorized scan, no allocation, huge for the
  common case.
- **Option**: cache a per-entry `ascii`/`all_bmp` flag in a private parallel
  vector (do not change the public `DisplayEntry` fields).
- **Reject**: a full per-entry prefix index before a profile shows the query
  is hot; layout will own x<->display prefix sums anyway and should call the
  map at most once per caret, not in a per-unit loop.
- Add `display_map_query_ns` (or a long-line fixture) to the bench first.

### 1.11 Tabs and columns

The map is UTF-16 offsets, not columns: a tab is one unit. **Reject** adding
tab-stop or column logic here. Layout owns columns. The existing limitation
note is the right answer.

### 1.12 The caret as (display, affinity) - a view-model insight to preserve

At a hidden run the source has two positions for one display offset. A caret
that stores only a source offset cannot answer "which side" after a move. The
view should store `Caret { block, source, affinity }` (or display + affinity)
and move in display space:

- right: `source = display_to_source_with(d + 1, Affinity::After)`
- left: `source = display_to_source_with(d - 1, Affinity::Before)`

so one press crosses a zero-width run in the direction of travel, and the
invariant `is_caret_position(source)` holds after every move. An alternative
product convention ("two stops at a soft boundary", so a multi-char hidden
marker is reachable interior-by-interior) is **Open**; the map supports both,
the view must choose one and pin it with a trace test.

### 1.13 Clusters, not just surrogates - open handoff to layout

The map guarantees no offset inside a *surrogate pair*. DirectWrite clusters
are coarser (combining marks, emoji ZWJ sequences): a UTF-16 offset can be
pair-safe and still not be a caret position. The layout lane must snap hit
tests to cluster boundaries from `TextMetrics`. The map should not grow
grapheme logic now; note the boundary in the docs. **Open** until the layout
unit.

## 2. Next strategic unit: Windows shell M0

### 2.1 Milestone shape

The thick-model/thin-platform split is right, but M0 should be two units, not
one, and should create three crates, not four:

| Crate | M0 content | Testable on Linux |
|---|---|---|
| `kern-layout` | `TextMetrics` trait + deterministic mock, line breaking over `DisplayMap`, line boxes, height summary, hit test, viewport assembly | fully |
| `kern-view` | `Caret`/`Selection` with affinity, left/right/up/down/home/end, desired column, reveal policy, viewport model, event enums | fully |
| `kern-shell` | binary; `#[cfg(windows)] mod win32` window skeleton + message pump; non-Windows `main` prints a pointer to the headless tests | type-check only for win32 |
| `kern-platform` | - | **defer** |

**Recommend deferring `kern-platform` to M1.** In M0 there is exactly one
implementor of every service (a mock), and traits with one implementor are
speculation. The split that actually matters - all logic in pure crates, only
`kern-shell` may say `cfg(windows)` - is enforced without it. Create it when
the first real Win32 service (clipboard, clock, text services, surface) gets a
second implementation.

### 2.2 `kern-layout` M0 scope

```rust
pub trait TextMetrics {
    /// Advance in px for each UTF-16 unit of `text`; len == text.len_utf16().
    /// Units of one shaping cluster: only the last carries the advance, so
    /// caret x is monotone and cluster-safe.
    fn advances(&self, text: &str, styles: StyleSet) -> Vec<f32>;
    fn widget_advance(&self, widget: &WidgetKind) -> f32;
    fn line_height(&self, styles: StyleSet) -> f32;
}

pub struct LineBox {
    pub source: Range<usize>,
    pub display: Range<usize>,  // text units on this visual line
    pub x: f32,
    pub width: f32,
    pub baseline: f32,
}

pub struct BlockLayout {
    pub block: usize,
    pub display: Range<usize>,  // absolute
    pub lines: Vec<LineBox>,
    pub height: f32,
}

pub struct ViewportLayout {
    pub blocks: Vec<BlockLayout>,
    pub summary: HeightSummary,
    pub display: Range<usize>,
}

pub struct HeightSummary { /* Fenwick over block heights */ }
impl HeightSummary {
    pub fn rebuild(&mut self, heights: &[f32]);
    pub fn update(&mut self, block: usize, height: f32);
    pub fn total(&self) -> f32;
    pub fn block_at(&self, y: f32) -> Option<(usize, f32)>; // block, top
}
```

Policies to pin:

- Hard break at every `DisplayLine` boundary, **including hidden breaks**:
  a zero-width break still starts a new visual line. Layout must consume the
  map's line table, never infer breaks from width.
- Soft wrap greedily at the last break opportunity (space) that fits; if none
  fits, the word overflows (no mid-word break in M0). Never split a widget,
  never split a surrogate pair (the trailing-zero advances rule makes this
  checkable).
- A widget is an inline object: its advance comes from `widget_advance`, not
  from `U+FFFC`.
- Sum of line-box widths for a line == sum of advances of its `line_text`
  (no lost or duplicated unit) - a property test.
- `HeightSummary` rebuild on edit is O(n); measure it before making it
  incremental. `block_at` is Fenwick lower-bound, O(log n).
- Hit test: `(x, y) -> block -> line -> display -> source` via the map; round
  trip `source -> display -> x -> display -> source` on the mock.

Mock metrics: `unit = 8.0`, wide CJK = 16.0, astral = 16.0 (2 units),
combining = 0.0, widget = 24.0, line height 18.0 - deterministic and enough to
distinguish every class.

### 2.3 `kern-view` M0 scope

- `Caret { block, source, affinity }` with the movement rules of 1.12.
- `Selection { anchor: Caret, head: Caret }`.
- Movement: left/right over display units, up/down over `LineBox`es preserving
  a desired x, home/end on `content_display` (not `display`, which includes
  the break), word movement with a simple class table, page up/down.
- `reveal(index, caret) -> Reveal`: caret in the block reveals at the source
  offset, otherwise `Reveal::NONE`.
- `Viewport { top: f32, width: f32, height: f32, blocks: Range<usize> }`.
- Event/command enums (`Key`, `Mouse`, `Resize`, `Scroll`, `Text`) and a
  `State::apply(event) -> Vec<Command>` so the trace test and the Win32
  message pump drive the *same* state machine.

### 2.4 `kern-shell` M0

- `main`: on Windows, `win32::run()`; otherwise print one line pointing at
  `cargo test` for the headless model.
- `win32` skeleton only: `RegisterClassW`, `CreateWindowExW`, `ShowWindow`,
  `GetMessageW`/`TranslateMessage`/`DispatchMessageW`, `WM_PAINT` fill,
  `WM_SIZE`, `WM_KEYDOWN`/`WM_CHAR` -> `Event`, `WM_DPICHANGED` stub,
  `WM_DESTROY`. No DirectWrite/Direct2D yet - M1.
- `windows` crate under `[target.'cfg(windows)'.dependencies]` so Linux builds
  do not compile it; keep features minimal (`Win32_Foundation`,
  `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Gdi`,
  `Win32_System_LibraryLoader` for `GetModuleHandleW`).
- Keep this module under a few hundred lines: it is unrunnable here, so every
  line is check-only.

### 2.5 Headless event-trace test (the valuable part)

One scripted trace per scenario through view + layout with the mock:

1. caret left/right never lands inside a widget or between a surrogate pair;
   one press crosses a zero-width run in the direction of travel;
2. up/down preserves the desired display column through wrapped and short
   lines and across a widget (one column);
3. home/end land on `content_display` boundaries;
4. scroll -> visible block range via the height summary, and hit-test
   `(x,y) -> source -> (x,y)` round-trips;
5. wrapping a line with a widget never splits it and loses no UTF-16 unit;
6. golden line-box snapshots (plain text, CRLF, hidden markers, a widget, an
   astral char) as readable text, not binary.

### 2.6 What M0 does not validate

Shaping, font fallback, DirectWrite metrics, rendering, swap chain, DPI
transitions, real message ordering, TSF/IME, clipboard, accessibility, real
latency. State that in the unit report so the win32 check is not oversold.

## 3. Windows toolchain on this machine

Verified while writing this brainstorm (2026-12-08, rustc 1.94.0):

| Fact | Value |
|---|---|
| Installed targets | `x86_64-unknown-linux-gnu`, `x86_64-pc-windows-gnu`, `wasm32-unknown-unknown` |
| MSVC target | **not installed**; `rustup target add x86_64-pc-windows-msvc` is a one-liner and is enough for `cargo check` (no linker needed) |
| Workspace check today | `cd windows && cargo check --workspace --target x86_64-pc-windows-gnu` passes (~8 s) |
| `windows` crate check | verified with a scratch crate: a minimal Win32 window skeleton using `windows` 0.61.3 type-checks cleanly for the GNU target on this Linux host |
| MinGW linker | absent (`x86_64-w64-mingw32-gcc` not found) - `cargo build --target ...-gnu` would fail at link |
| Wine | absent - a cross-built `.exe` could not run anyway |
| MSVC linker/import libs | absent - cross-linking would need `cargo-xwin`/`xwin` |

**Recommend**: gate M0 on `cargo check --workspace --target
x86_64-pc-windows-gnu`. It is zero setup, already installed, and type-checks
`#[cfg(windows)]` code including `windows` crate usage. Do **not** install
MinGW, Wine or cargo-xwin for M0: a linked `.exe` still cannot run, so the
link buys nothing the check does not. **Option**: add the MSVC target too and
check both, since MSVC is the shipping ABI and `windows-rs` picks import
libraries by `target_env`; check-only needs no linker. **Recommend** a Linux
CI job running the GNU-target check so the win32 module cannot rot between
Windows sessions.

Caveat to keep in mind: `cargo test` on Linux never compiles `cfg(windows)`
code, so the target check is the only guard - another reason to keep the
platform layer thin and all logic in the pure crates.

## 4. Conformance / mutation follow-ups for display

- **Mutation scope.** `display.rs` is a perfect mutant target: pure, fast
  tests, no fixtures. Add it to `windows/mutants.toml` `examine_globs` and to
  the `mutants.sh` file case, and run it with `--lib` only (the display tests
  all live in the lib; `spec_conformance` is a second, slower observer).
  Expected survivor hotspots: `utf16_prefix`'s `.min(entry width)`,
  `entry_at_source`'s clamp, the `display_to_source_with` fallback branches at
  block edges, the CRLF retraction condition in `build_lines`, and the
  `break_start > run_start` guard in `push_split`. The random piece-list fuzz
  below is the cheapest killer for most of them.
- **Random piece-list fuzz (highest value).** `from_pieces` is public and the
  only contract; every current test reaches it through decoration, which
  constrains the shapes. Generate random source (ASCII + BMP + astral + CRLF),
  a random char-boundary tiling, and random kinds/styles including: widget at
  a block edge, widget spanning a newline, hidden run containing `\n`,
  adjacent zero-width entries, single-entry block, widget-only block, empty
  block. Compare against the existing naive cell table and a naive line
  splitter. This also exercises the case where `\r` and `\n` end up in
  different pieces (currently only implicit).
- **CRLF split across pieces.** Targeted test: `\r` in a Text piece and `\n`
  in the next Hidden piece (and the reverse). Line break kind, content range
  and widths must still be right; `line_text` must equal the content.
- **Doctests.** `cargo test` reports 0 doc-tests. Add 3-4 examples on the
  public API (affinity at a hidden run, widget atomicity, UTF-16 width,
  `display_base` shifting) so the documented semantics are compile-checked.
- **Astral honesty.** The spec corpora contain no astral text (`astral_text_entries=0`),
  so emoji coverage rests on the generated document test. Either add a small
  synthetic astral corpus block to the sweep or keep the stat with an explicit
  note; do not let the corpus table imply coverage it does not have.
- **Line differential on the corpus.** `line_of_source` is checked against
  `TextBuffer` on the fixture only; run the same check over every spec example
  (milliseconds).
- **Mutation baseline.** Record the display score in a committed
  `mutants-baseline.txt` with the test selection, as KU-win-010 ideas 1.6
  proposed; a score without its selection is not reproducible.

## 5. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---:|---|
| 1 | **`kern-layout` M0** over `DisplayMap` (+ the display accessors/ranges it consumes) | 5 | 3 | 2 | 1.00 | The critical path: nothing downstream can place a caret or a line without it; fully testable on Linux. |
| 2 | **`kern-view` M0 + `kern-shell` win32 skeleton** | 4 | 3 | 3 | 0.67 | Largest step toward the product; half runs headless, the win32 half is check-only. |
| 3 | **Display conformance/mutation hardening** | 3 | 2 | 1 | 1.00 | Cheap, locks the contract the renderer will depend on. |
| 4 | **Cache refinements** (`Arc<[InlineSpan]>`, stats) | 3 | 2 | 2 | 0.75 | Independent; KU-win-011 ideas 1.1/1.5. |
| 5 | **Marker semantics polish** (selection reveal, task checked, fence info) | 3 | 2 | 2 | 0.75 | Product-visible; feeds entry kinds. |
| 6 | **Table structure + code metadata** | 3 | 3 | 2 | 0.60 | Needed for honest table layout. |
| 7 | **Break nodes + CR hiding** | 2 | 1 | 1 | 1.00 | Small; improves line honesty. |

### Recommended next 2

1. **`kern-layout` M0** (+ the 1.1/1.2/1.3 display accessors as a prerequisite
   commit). Pure `kern-layout` crate: `TextMetrics` + mock, line boxes over
   `DisplayMap` lines, greedy wrap, `HeightSummary`, hit test, viewport
   assembly. Golden line boxes and property tests. This is the unit the
   renderer and the view both sit on, and it needs no Windows anything.
2. **`kern-view` M0 + `kern-shell` win32 skeleton.** Caret/selection with
   affinity, movement, reveal policy, event enum, the headless event-trace
   test, and the thin `cfg(windows)` window that is validated only by
   `cargo check --target x86_64-pc-windows-gnu`.

Runner-up: **display conformance/mutation hardening** (best ratio) if the
orchestrator wants one more correctness unit before the UI lane; **cache
refinements** if the layout lane is blocked on something else. Do not start
`kern-platform` until M1 has a real Win32 service to put in it.

## 6. Rejected ideas, collected

- Revision or any non-structural field inside `DisplayMap` (breaks `PartialEq`
  and the `from_pieces == build` differential).
- A display-map cache keyed by caret offset, or before a viewport measurement.
- Block-relative display ranges at rest, or line-relative display offsets.
- Column/tab-stop logic inside the map.
- Zero-width widget placeholders, or the font's `U+FFFC` advance as the
  widget width.
- Splitting a widget at a newline for a cosmetic line count.
- Affinity on the forward map (it is single-valued).
- Changing `source_to_display` to return `Option` for invalid positions -
  clamping is the documented contract and every caller relies on it.
- Grapheme/cluster logic in the map before layout has a shaping model.
- A per-entry UTF-16 prefix index before a profile shows the query is hot.
- Creating `kern-platform` in M0 with one mock implementor.
- Installing MinGW/Wine/cargo-xwin to produce a `.exe` that cannot run.
- Writing DirectWrite/Direct2D code in M0 beyond the win32 window skeleton.
