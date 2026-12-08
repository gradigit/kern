# KU-win-014 refinement ideas - kern-view M0 and the next four moves

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `kern-view` M0 - [`EditorState`] over `BlockIndex` + `Layout` with
`Caret`/`Selection`, motions, selection extension, edits with undo/redo
grouping, reveal-aware layout and scroll/viewport state, all headless and
deterministic (48 tests, clippy/fmt clean). On the 3.8 MB fixture every caret
move or edit rebuilds the whole layout: **305-367 ms per command, 3.6
commands/s mixed**. That number is the reason this file exists. The next four
moves are incremental layout M1 (section 1), view M1 (section 2), the Win32
shell M0 (section 3) and the DirectWrite metrics adapter (section 4), ranked in
section 5.

## 0. What must not regress

The view M0 contract is pinned by the report's semantics table and the test
suite. Every later unit keeps it exactly:

1. **Command semantics.** `Move` collapses a live selection first (to its start
   for leftward/upward motions, its end otherwise); `Select` extends `head` and
   keeps `anchor`; `Insert` replaces the selection; `Backspace`/`Delete` remove
   the selection or one atomic unit (hidden run or widget whole, CRLF as one
   unit); `Enter` is structural; `Join` is line-local; `Undo`/`Redo` are one
   grouped step.
2. **Invariants.** `invariant_violations` stays the arbiter: caret/anchor/head
   in bounds, on char boundaries and on legal display-map caret positions
   (never inside a widget, surrogate pair or CRLF half); selection ordered;
   layout parallel to the index with equal source ranges; scroll inside the
   document; total height finite and non-negative.
3. **`EditOutcome` meaning.** `document_changed` / `selection_changed` /
   `layout_rebuilt` describe what happened; `needs_repaint` derives from them.
   Add fields, do not silently change meanings.
4. **Reveal policy.** The layout is revealed at the caret's exact offset (not
   its line: inline markers reveal per node range); scroll-only commands do no
   layout work.
5. **Determinism.** A command trace replays to the same state. No clocks, no
   hash-order dependency, no OS state in the view.
6. **History grouping** exactly as documented in `history.rs` (typed runs,
   backward backspace runs, same-position deletes; everything else seals).
7. **Every edit goes through `BlockIndex::apply_edit`.** The index is the one
   source of truth for text.
8. **The view never does OS I/O.** Clipboard, IME and painting are policy +
   shell, never syscalls in `kern-view`.
9. **The benchmark is a baseline, not a floor.** 305-367 ms per rebuilding
   command is the number to beat by two orders of magnitude.

## 1. Incremental layout M1

### 1.1 The view's problem is reuse first, viewport second

After opening a document there is already an exact full layout. A keystroke
changes one block. The waste is re-decorating, re-wrapping and re-measuring
27,096 blocks for a one-block edit.

Estimate the cost that remains even with perfect dirty-block reuse:

| O(n) remainder | Size | Estimated cost |
|---|---:|---:|
| Flat line `Vec` splice | 56,454 lines x ~100 B = 5.6 MB memmove | ~1 ms |
| `y` rebase over later lines | 56k additions | < 1 ms |
| `HeightSummary::rebuild` (Fenwick) | 56k entries | ~0.5 ms |

So a one-block sync should be **~1-3 ms**, a 100-300x improvement, before any
viewport trick. Viewport-limited layout is a different win: it makes cold open
(~226 ms of layout today) and resize cheap. For typing, dirty reuse alone is
enough.

- **Recommend** treating them as two deliverables: (a) dirty-block reuse,
  (b) viewport-limited exact window + estimates. Land (a) first; it is the
  typing fix.
- **Recommend** measuring both with the existing `command-bench` plus a
  `CountingMetrics` wrapper (1.7), not by feel.

### 1.2 Reuse key and dirty detection

The reuse key is `(id, content_hash, reveal_key, definitions_stamp)`.

- `id` alone is not enough: `BlockIndex::apply_edit` keeps ids when a reparsed
  region produces the same number of blocks with the same kinds
  (`block_index.rs:337-346`), so content can change under a stable id.
- `content_hash` alone is ambiguous for duplicate blocks and says nothing
  about reveal.
- **Reveal key.** The view reveals the caret's exact offset. Per block, the
  effective reveal is the global one iff the block is affected:
  `block.source.start <= caret <= block.source.end` (inclusive). The
  decoration model uses the closed interval `start <= caret <= end` for inline
  nodes and ropey's later-line rule for block-marker lines, so a caret exactly
  at a shared block boundary can affect both neighbours; inclusive is
  conservative and correct. Equivalence with today's global pass: decoration
  only consults the caret against ranges inside the block, so an unaffected
  block produces identical pieces. The differential test (1.7) proves it.
  - Consequence: a caret move within a block dirties one block, across blocks
    two. That is the whole reveal story for M1.
- **Definitions stamp.** `DefinitionMap::identity()` is the attribution-aware
  identity, but forcing the map build on every sync costs a full definition
  scan per keystroke. **Recommend** `BlockIndex::definition_stamp() -> u64`:
  fold `(id, content_hash)` over blocks whose `kind` or `leaf` is
  `ReferenceDefinition`, cache it and invalidate it on edit. It is
  conservative (over-invalidates when a definition's bytes change without
  changing resolution - fine), cheap (only definition blocks), and never
  forces the full map. **Option**: if the scan is measurable, track a
  `definitions_may_have_changed` flag set only when the edit region touched a
  definition block. **Reject** calling `index.definitions().identity()` every
  sync without measuring the build cost first.
- **Recommend** `BlockIndex::revision() -> u64`, bumped in `apply_edit`. The
  engine early-returns an empty delta when the revision and the request are
  unchanged, so scroll and no-op commands cost nothing and `sync` is
  idempotent by construction.

### 1.2.1 Map reuse forces block-relative display bases

`DisplayMap` entries carry absolute display offsets baked in at
`display_base`. If the engine keeps maps across syncs (it must - rebuilding
27k maps is most of the 226 ms), an edit above a block shifts every later
base and invalidates every later map. **Recommend** building maps at base 0 and
adding the block base at the layout layer. That is the same block-relative
decision as 1.3, seen from the map side; it is non-negotiable for map reuse.

### 1.3 Storage: block-relative slots

Today `LineBox.source/display/y` and `BlockLayout.source/display` are
absolute, `y` is materialized in a second pass (`layout.rs:232-251`), and lines
live in one flat `Vec`. After an edit every later block's ranges and `y` move.

- **Recommend** canonical block-relative slots:

```rust
struct BlockSlot {
    key: BlockKey,              // (id, content_hash, reveal_key, definitions_stamp)
    lines: Vec<SlotLine>,       // local source/display/y
    height: f32,
    line_count: usize,
    display_len: usize,
    source: Range<usize>,       // absolute, from the index
    map: Option<DisplayMap>,    // base-0
}
```

  Absolute values come from accessors: source from the index range, display
  from a prefix over block display lengths, `y` from the block summary. The
  public read API returns an absolute `LineView<'_>` so renderers never do the
  arithmetic.
- **Why now:** it is the only way to avoid rewriting every later line box per
  edit, it makes viewport-limited layout possible (a block's lines do not
  depend on where it sits), and it is required for map reuse (1.2.1). It is an
  API break, but the only consumers are `kern-view` and the layout tests.
- **Option** (stopgap): keep absolute fields and accept the linear rebase
  (~1 ms). It preserves the API and is honest for M1a, but the same O(n) pass
  and index-shift bugs stay forever.
- **Reject** absolute `y` as canonical in the engine.

### 1.4 Summary: two levels, same numeric model

`HeightSummary` is a line-level Fenwick with `rebuild` O(n), `update` O(log n)
and no insert/remove; an edit that adds a line shifts every later line index.

- **Recommend** a two-level index: a `BlockSummary` over blocks (line count +
  height sum as an order-statistic prefix) plus per-block line prefix sums.
  `line_at_y` descends blocks then scans one block.
- For M1, `BlockSummary::splice` may be a full rebuild over 27k blocks.
  **Recommend** measuring: if it is under ~0.2 ms, do not build a balanced
  tree yet; swap in an implicit treap behind the same private API later
  (`summary.rs` already promises the tree is private).
- **Recommend** preserving the exact M0 numeric model: `f64` accumulation,
  one `f32` rounding on read, and prefix comparisons that round the running
  sum to `f32` before testing. A two-level structure can keep it if per-block
  sums and the block prefix are both `f64` and the single rounding happens at
  the final read. The existing summary tests are the oracle; keep them.
- **Open**: a per-block Fenwick only for pathological 10k-line code blocks.
  Measure first.

### 1.5 API the view needs

```rust
// kern-layout
pub struct LayoutEngine<M: TextMetrics> { /* slots, block summary, width, metrics, generation */ }

#[derive(Clone, Copy, PartialEq)]
pub struct LayoutRequest {
    pub reveal: Reveal,
    /// Exact window (scroll_y, height) plus overscan; None = whole document.
    pub viewport: Option<(f32, f32)>,
}

#[derive(Clone, Debug, Default)]
pub struct LayoutDelta {
    pub dirty_blocks: Range<usize>,
    pub lines_removed: usize,
    pub lines_inserted: usize,
    /// Exact height before/after the anchor block, for scroll anchoring.
    pub height_before_anchor: f32,
    pub height_after_anchor: f32,
    pub anchor_block: Option<usize>,
}

impl<M: TextMetrics> LayoutEngine<M> {
    pub fn new(index: &BlockIndex, width: f32, metrics: M) -> Self;
    /// Reconcile with the current index; idempotent; never touches scroll.
    pub fn sync(&mut self, index: &BlockIndex, request: LayoutRequest) -> LayoutDelta;
    pub fn resize(&mut self, width: f32) -> LayoutDelta;
    pub fn view(&self) -> LayoutView<'_>;
}

pub struct LayoutView<'a> { /* .. */ }
impl LayoutView<'_> {
    pub fn blocks(&self) -> &[BlockLayout];
    pub fn line(&self, line: usize) -> Option<LineView<'_>>;   // absolute geometry
    pub fn line_at_source(&self, source: usize) -> Option<usize>;
    pub fn line_at_source_with(&self, source: usize, affinity: Affinity) -> Option<usize>;
    pub fn line_at_display_with(&self, display: usize, affinity: Affinity) -> Option<usize>;
    pub fn total_height(&self) -> f32;
    pub fn viewport(&self, scroll_y: f32, height: f32) -> Viewport;
    pub fn caret_rect_with(&self, source: usize, affinity: Affinity) -> Option<Rect>;
    pub fn offset_at_point_with(&self, point: Point, affinity: Affinity) -> Option<usize>;
    pub fn display_map(&self, block: usize) -> Option<&DisplayMap>;
    pub fn block_source(&self, block: usize) -> Option<&str>;
    // paint seam
    pub fn line_runs(&self, line: usize) -> Vec<LineRun>;
    pub fn rects_of_source_range(&self, range: Range<usize>) -> Vec<Rect>;
}
```

- **Recommend** `line_at_source_with`: at a shared boundary the plain lookup
  returns the later line, but a caret with `Before` affinity should start
  vertical motion from the earlier one. `move_line` currently ignores
  affinity; this is the M0 limitation the report documents and a two-line fix
  with tests.
- **Recommend** `line_runs(line) -> Vec<LineRun { source, display, x, width,
  kind }>` in layout, not the shell: the painter must not compute geometry. The
  view wraps runs into themed `PaintOp`s (view M1), GDI/D2D just execute.
- **Recommend** `rects_of_source_range` for selection and the IME candidate
  window. A selection end with `Before` affinity must paint at the end of the
  previous line; pass affinities (`DisplayRange { range, start, end }`) rather
  than a bare range if the view cannot adjust cheaply.

View-side changes (mechanical, ~15 call sites in `state.rs`):

- `layout: Layout<M>` -> `engine: LayoutEngine<M>`; `layout()` returns
  `LayoutView<'_>`.
- Drop `revealed_caret` and `document_dirty`; the engine keys on them.
- `sync_layout` becomes `engine.sync(&index, LayoutRequest { reveal,
  viewport: Some((scroll, viewport_height)) })`; `outcome.layout_rebuilt =
  !delta.is_empty()` (keep the field name; document that it now means "layout
  work happened").
- `set_width` -> `engine.resize(width)`; `SetViewportHeight`/scroll still only
  re-clamp.

### 1.6 Scroll anchoring and viewport stability

- **Recommend** `LayoutDelta` carries heights around an anchor and the view
  owns the policy:
  - `Anchor::Caret` (typing, undo/redo, selection edits): keep the caret's
    line at the same screen y, `scroll += after - before`, then the existing
    minimal `follow_caret`, then clamp.
  - `Anchor::ViewportTop` (wheel, scrollbar, resize): keep the top line fixed.
  - `Anchor::None` (width change): content moves; clamp only.
- Edits below the anchor produce zero adjustment; edits above shift by exactly
  the height delta. Reveal is a height source too, so anchoring runs after the
  reveal sync.
- **Recommend** adding `scroll_changed: bool` to `EditOutcome` so the shell
  knows when to update a scrollbar or caret position.
- Property tests: edit above/below the caret; reveal toggle on the caret line;
  resize; undo to identical text.

### 1.7 Viewport-limited layout and estimation

- Exact set: blocks of every viewport line, plus overscan, plus the caret
  block, selection ends, composition range and the line `Join` would touch.
- Estimates for the rest: `max(last exact height for the same key,
  ceil(display_len * avg_advance / width) * line_height)` with `avg_advance`
  from the last exact block. Estimates must be finite and non-negative; they
  only need to converge as blocks become exact.
- `total_height` changes as you scroll (estimates replaced by exact). With
  `Anchor::ViewportTop` there is no visible jump; the scrollbar thumb wobbles.
  **Open**: accept the wobble in M1, or keep a per-block height cache on disk
  later.
- `line_at_source` for an estimated block returns its single estimated line.
  Audit the call sites: motions, `line_edge` and `join` only query the caret
  block, which is always exact. Keep that invariant in a test.
- Resize: maps are reused (keys unchanged), only the exact window rewraps, the
  rest re-estimates: ~1 ms instead of a full 226 ms rewrap.
- Cold open: index 76 ms + one visible window of layout -> first paint well
  under the 100 ms budget in the wiki.

### 1.8 Tests and gates

- **Differential equality is the gate.** Extend `tests/randomized.rs`: after
  every command, compare `engine.view()` against
  `Layout::build_with_metrics_and_reveal` on every observable (block ranges,
  line boxes, total height, `line_at_y` at random y, hit tests at random
  points, caret rects). Keep the M0 `Layout` as the oracle; do not delete it.
- **Work proof, not just output proof.** `CountingMetrics` counts
  `advance`/`shape` calls: after one insert into a large generated document,
  calls are proportional to the dirty block(s) plus the exact window, not the
  document.
- **Idempotence:** two syncs with the same request -> empty delta, zero dirty
  blocks.
- **Reuse after undo:** returning to identical text dirties at most the two
  reveal blocks.
- **Summary splice** against the naive prefix oracle under random
  insert/remove (the existing summary test pattern, at the block level).
- **Bench gate:** p50 < 5 ms, p99 < 16 ms for move/insert/backspace/undo on the
  3.8 MB fixture after the first build; open-to-first-paint < 150 ms. Record
  the numbers in the report next to the M0 baseline.

### 1.9 Measurements that decide, in order

1. Phase timers on the M0 build (map, decoration, atoms, wrap, line push,
   summary, y) to size the definition and map shares.
2. Counting allocator on the bench: allocations and peak RSS of a retained
   `Layout` - decides how many maps may be retained (memory is the hidden
   constraint of map reuse).
3. Block-count scaling (10/100/1000/all blocks) to confirm linearity and
   predict the viewport-limited cost.
4. Map-reuse share: rebuild everything vs reuse maps with unchanged width.

### 1.10 Rejected for M1

- Reusing a block by `id` alone or `content_hash` alone.
- Absolute `LineBox.y` as canonical in the engine.
- Returning scroll offsets instead of deltas from layout.
- Keying reveal by caret line only - inline markers reveal per node range;
  two offsets on one line can differ. Revisit only with data.
- A per-caret display cache keyed by caret offset.
- Retaining every `DisplayMap` without a memory measurement.
- Optimizing the atom pass before the phase profile exists.

## 2. View M1

The M0 command set is a good spine. M1 turns it into an editor. Ranked by need:
the input seam and clipboard ride with the shell (section 3), then mouse,
indentation, IME hooks, and the multi-cursor seam.

### 2.1 Command surface additions

| Command | Semantics | History |
|---|---|---|
| `SelectAll` | selection `0..doc_end`, anchor `Before`, head `After` | seals |
| `Copy` / `CopyAsMarkdown` | policy only; text goes to `EditOutcome.clipboard` | seals |
| `Cut` | copy + delete the selection's source range | own step |
| `Paste(String)` | replace selection, normalize EOL | own step |
| `DeleteWordLeft` / `DeleteWordRight` | delete the word-motion range | group like Backspace/Delete |
| `Indent` / `Outdent` | line-prefix transform over a multi-line selection, context insert when collapsed | own step |
| `SetComposition(Option<String>)` / `CommitComposition` / `CancelComposition` | IME provisional text | commit is an edit |
| `PointerDown { point, clicks, shift }` / `PointerDrag(Point)` / `PointerUp` | mouse selection | seals |
| `Wheel(f32)` | scroll | seals |

`Command::Insert(String)` stays the typing path. Every new command follows the
M0 rule: non-edits seal the history run.

### 2.2 Clipboard policy

- **Recommend** pure policy in view, OS in shell:
  `EditorState::copy_text(CopyFormat) -> Option<String>` and
  `EditOutcome.clipboard: Option<String>` for Copy/Cut. The shell does
  `OpenClipboard`/`SetClipboardData(CF_UNICODETEXT)`.
- `CopyFormat::{Plain, Markdown}`: Plain is the visible display text,
  Markdown the source (`selected_source()` already exists). Product default:
  Copy = Plain, "Copy as Markdown" = Markdown.
- Plain needs a display-range text extractor:
  `DisplayMap::text_in_display_range(Range<usize>) -> String` (kern-core):
  Text -> source slice, Hidden -> nothing, Widget -> alt text (decide: alt
  text is more useful than U+FFFC), LineBreak -> `\n`. Test it over hidden
  markers, widgets, soft wraps and multiple blocks.
- Cut = copy + delete source range. Paste = normalize `\r\n`/`\r` to `\n`,
  strip NUL, replace selection (the existing "identical replacement consumes
  the selection" path still applies).
- **Open:** save-time EOL policy (canonical LF in the buffer; convert to the
  original file's dominant EOL on save?), and CF_HTML later.

### 2.3 Select all and selection extensions

- `SelectAll` is trivial but must be tested with typing over it, copy, and
  undo.
- Double/triple click (word/line selection) are mouse-driven; they belong with
  the pointer commands, not with motions. `SelectWordAt(Point)` /
  `SelectLineAt(Point)` as separate commands keeps the click-count policy in
  one place.

### 2.4 Word delete

- `DeleteWordLeft` deletes `word_left(caret)..caret`; `DeleteWordRight`
  deletes `caret..word_right(caret)`. `word_left` already skips separators
  before the word, which matches the Windows Edit control (Ctrl+Backspace
  eats trailing spaces).
- With a live selection, delete it (same as Backspace).
- **Recommend** grouping consecutive word deletes by adjacent position, like
  Backspace, so one undo restores the whole burst.

### 2.5 Indentation and list-aware Enter

- **Recommend** `Tab`/`ShiftTab` resolved in the interpreter (the shell sends
  the key, the view decides):
  - multi-line selection: indent every line by one unit; outdent removes up to
    one unit (a tab, four spaces, or the list indent).
  - inside a code block: insert `\t` (or `TabWidth` spaces).
  - inside a list item: indent/outdent the item by one level (two spaces is a
    fine M1 approximation).
  - prose, collapsed: insert four spaces. **Open:** whether Tab should move
    focus instead (accessibility); decide before shipping.
- **Recommend** list-aware `Enter`: if the caret's line starts with a list
  marker, quote marker or task box, insert the same prefix on the new line;
  ordered lists increment; an empty item removes its marker instead of
  continuing. `Block::container_path()` gives the container stack; the literal
  marker text comes from the source line prefix. Pure function
  `continuation_prefix(line_text, containers) -> Option<String>`, golden
  tested.
- **Reject** a full Markdown list model for M1: line-prefix heuristics match
  what users expect and stay pure.

### 2.6 Multi-cursor hooks

Do not implement multi-cursor. Keep the seam cheap:

- All edits go through one private `apply_edit_set(&mut self, edits:
  &[(Range<usize>, String)], group)`, applied bottom-up; `replace_source` is
  the one-edit case. History records each primitive edit exactly as today.
- Painters iterate `selections()` (a one-element iterator today) instead of
  `selection()`.
- `AddCursorBelow/Above` is a later unit; `EditOutcome` then needs a
  `selections_changed` concept.

**Option**: skip the seam until multi-cursor is scheduled. It is a small
refactor now and a large one later, so doing it with the next paint work is
cheap; doing it alone has no user value.

### 2.7 IME composition hooks

- State: `composition: Option<Composition { display: Range<usize>, source:
  Range<usize>, text: String }>`.
- Commands: `SetComposition(Option<String>)`, `CommitComposition`,
  `CancelComposition`.
- On set: `source = DisplayMap::composition_source_range(display_range)`
  (KU-win-012 1.6; kern-core addition) so committing never deletes hidden
  markers; paint an underline over the display range and put the candidate
  window at `caret_rect`.
- On commit: replace `source` with the text as one edit (own undo step), clear
  the composition. On cancel: clear only.
- The composition text is not in the document until commit; invariants must
  allow the caret to sit in the composition range.
- Win32 drives it with `WM_IME_STARTCOMPOSITION/COMPOSITION/ENDCOMPOSITION`
  and `GCS_COMPSTR`/`GCS_RESULTSTR`. TSF is M2+ (section 4.5).
- Tests: composition over hidden markers, across a soft wrap, commit, cancel,
  candidate rect.

### 2.8 Input events and Win32 traces

- **Recommend** a `kern-view::input` module so the Win32 module never decides
  anything (KU-win-013 3.2):

```rust
pub struct Modifiers { pub shift: bool, pub ctrl: bool, pub alt: bool }
pub enum Key { Left, Right, Up, Down, Home, End, PageUp, PageDown,
               Backspace, Delete, Enter, Tab, Escape, F(u8), .. }
pub enum Event {
    Key { key: Key, modifiers: Modifiers, repeat: bool },
    Text(String),                       // WM_CHAR / WM_UNICHAR
    MouseDown { point: Point, button: MouseButton, clicks: u8, modifiers: Modifiers },
    MouseMove { point: Point, buttons: MouseButtons, modifiers: Modifiers },
    MouseUp { point: Point, button: MouseButton },
    Wheel { delta: f32, modifiers: Modifiers },
    Resize { width: f32, height: f32 },
    Focus(bool),
    Ime(ImeEvent),
}
pub fn commands_for(event: &Event, state: &EditorState) -> Vec<Command>;
```

- The shell maps `WM_*` to `Event` and nothing else; `vk_to_key` is a pure
  match in the same module, tested as an exhaustive table.
- Click counting (double/triple) is input policy: a pure `ClickTracker` with
  injected time lives in the shell's platform-neutral core (or the shell
  supplies `clicks` and the view handles it). **Recommend** the shell supplies
  `clicks`; the view stays clock-free.
- Traces: the shell can record `Vec<Event>` behind a debug flag and dump them;
  tests replay hand-written traces (type, select, copy, undo, drag) now and
  recorded ones once the shell exists.

### 2.9 Outcome / effects model

Extend `EditOutcome` with:

```rust
pub struct EditOutcome {
    pub document_changed: bool,
    pub selection_changed: bool,
    pub layout_rebuilt: bool,      // "layout work happened" after M1
    pub scroll_changed: bool,
    pub clipboard: Option<String>,// shell sets the clipboard
    pub composition_changed: bool,
}
```

The shell loop becomes: event -> commands -> apply each -> repaint if
`needs_repaint`, set clipboard if `Some`, reposition the IME window if the
composition changed.

### 2.10 Shaping-aware caret stops (the hook for section 4)

`normalize_caret` uses `DisplayMap::normalize_caret_position`, which knows
surrogates, widgets and CRLF but not clusters. When shaped metrics land, add
`Layout::is_caret_stop(source, affinity)` / `normalize_to_stop` and make the
view use it. **Reject** grapheme logic inside `DisplayMap`: it owns display
legality, clusters are a metrics/layout contract.

## 3. Shell M0

### 3.1 What "smallest runnable app" means

Target behavior:

- `kern-shell.exe path.md` opens a window on the file.
- Paints visible lines, caret and selection; wheel scroll; caret follow;
  resize.
- Types text; arrows/shift/home/end/page; backspace/delete/enter;
  Ctrl+A/C/X/V; Ctrl+Z/Y; Ctrl+S.
- Title shows the file name and a modified marker.

The smallest honest subset if time-boxed: paint + type + arrows + backspace +
wheel + resize. **Recommend** the full list: each item is a few lines once the
seams exist, and Ctrl+S makes it a real editor rather than a demo.

### 3.2 Crate and dependency shape

```
windows/crates/kern-shell/
  Cargo.toml
  src/main.rs         // cfg dispatch
  src/app.rs          // platform-neutral: view, paint list, file I/O, clipboard policy
  src/platform.rs     // #[cfg(not(windows))] scripted trace runner
  src/win32.rs        // #[cfg(windows)] window, message loop, GDI
  src/gdi_metrics.rs  // #[cfg(windows)] TextMetrics over GDI
```

- `windows` only under `[target.'cfg(windows)'.dependencies]`, workspace-pinned,
  minimal features (`Win32_Foundation`, `Win32_UI_WindowsAndMessaging`,
  `Win32_UI_Input_KeyboardAndMouse`, `Win32_Graphics_Gdi`,
  `Win32_System_LibraryLoader`, `Win32_UI_HiDpi` if DPI-aware).
- On non-Windows `main` loads a fixture, replays a scripted trace and prints a
  text rendering of the display list, so `cargo run -p kern-shell` is
  meaningful on Linux and the same trace runs in tests.
- `unsafe` only in `win32.rs`/`gdi_metrics.rs`; `kern-view` stays
  `#![forbid(unsafe_code)]`.

### 3.3 Win32 message map

| Message | Action |
|---|---|
| `WM_CREATE` | create font, back buffer, load document |
| `WM_SIZE` | `SetWidth`/`SetViewportHeight`, recreate back buffer, invalidate |
| `WM_PAINT` | paint display list to memory DC, `BitBlt` |
| `WM_KEYDOWN`/`WM_SYSKEYDOWN` | `vk_to_key` + modifiers -> `Event::Key` |
| `WM_CHAR` | printable -> `Event::Text`; drop control chars already handled |
| `WM_MOUSEMOVE`/`WM_LBUTTONDOWN`/`WM_LBUTTONUP`/`WM_LBUTTONDBLCLK` | `Event::Mouse*` |
| `WM_MOUSEWHEEL` | `Event::Wheel` |
| `WM_SETCURSOR` | I-beam over the client |
| `WM_SETFOCUS`/`WM_KILLFOCUS` | caret visibility |
| `WM_DPICHANGED` | resize + rebuild metrics (M0: physical pixels) |
| `WM_IME_*` | stub (section 2.7 later) |
| `WM_ERASEBKGND` | return 1 (double buffer) |
| `WM_CLOSE`/`WM_DESTROY` | destroy (no save prompt in M0) |

No editing decision lives in `win32.rs`.

### 3.4 Painting with GDI

- **Recommend** GDI + a monospace font (Consolas) for M0. `GdiMetrics`
  measures with the *same* HFONT the painter uses: `advance(ch)` via
  `GetTextExtentPoint32W`, `line_height` = `tmHeight`, `ascent` = `tmAscent`,
  `widget_advance` fixed. Monospace is required because per-char `advance`
  cannot express kerning while `ExtTextOutW` applies it to proportional fonts;
  with monospace, layout and paint agree exactly. DirectWrite removes the
  restriction (section 4).
- Paint order per frame: background; selection rects
  (`rects_of_source_range`); per visible line, `line_runs` -> text runs
  (`ExtTextOutW` at `line.y + line.baseline`), widget boxes with alt text;
  caret (`caret_rect`, solid in M0, blink via `SetTimer` later); composition
  underline.
- Double buffer: memory DC + `HBITMAP` recreated on `WM_SIZE`, `BitBlt` in
  `WM_PAINT`. Without it every keystroke flickers.
- DPI: `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` and work in
  physical pixels for M0 (layout unit == device pixel); `WM_DPICHANGED`
  rebuilds metrics. This deviates from the "shape in DIPs, paint scales" rule
  on purpose and only until DirectWrite; say so in the report.
- Theme colors live in `app.rs`, not in the `win32` module.

### 3.5 Keyboard and text input

- `WM_KEYDOWN` for navigation, shortcuts and the special keys
  (backspace/delete/enter/tab); `WM_CHAR` for text. Filter control chars in
  `WM_CHAR` so Enter/Tab are not applied twice.
- `GetKeyState(VK_SHIFT/CONTROL/MENU)`; AltGr is Ctrl+Alt on some layouts -
  **Open**, note it and do not "fix" it blindly.
- Ctrl+V: the shell reads `CF_UNICODETEXT` and sends `Command::Paste(text)`;
  Ctrl+C/X read `EditOutcome.clipboard` and set it. ~50 lines.
- Dead keys arrive as composed `WM_CHAR`; IME is stubbed in M0.

### 3.6 Type-checking from Linux

- The `x86_64-pc-windows-gnu` target is already installed on this host
  (verified during KU-win-012). There is no MinGW linker and no Wine, so a
  cross-built exe could neither link nor run; check-only is the honest gate.
- **Recommend** the unit gate: `cd windows && cargo check --workspace
  --all-targets --target x86_64-pc-windows-gnu`.
- Also run clippy for the target:
  `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --
  -D warnings`.
- Host gates stay: `cargo test --workspace`, clippy, fmt.
- **Recommend** a Linux CI job with the GNU target installed so the win32
  module cannot rot between Windows sessions.
- Do not add `cargo build --target` to the gate: it fails at link on this host
  and buys nothing.

### 3.7 What shell M0 does not validate

Real message ordering, IME/TSF, DPI transitions, DirectWrite shaping, font
fallback, accessibility and Windows latency. Say it in the unit report.

## 4. DirectWrite metrics adapter

### 4.1 The trait must grow a shaped-run API

`TextMetrics::advance(ch)` is context-free: no kerning, ligatures, script or
bidi. DW shapes runs, not chars.

```rust
pub struct ShapedLine {
    /// Per UTF-16 unit. A cluster's advance is on its last unit, so caret x
    /// is monotone and no stop exists inside a cluster.
    pub advances: Vec<f32>,
    /// Cluster start (UTF-16) per unit, non-decreasing.
    pub clusters: Vec<u32>,
    pub ascent: f32,
    pub descent: f32,
}

pub trait TextMetrics {
    fn advance(&self, ch: char) -> f32;
    /// Default: map each char through `advance`. DW overrides this.
    fn shape_into(&self, text: &str, out: &mut ShapedLine);
    // widget_advance / line_height / ascent / tab_advance as today
}
```

- **Recommend** `shape_into` with a caller-owned buffer: it keeps allocation
  out of the layout loop.
- `line_height`/`ascent` should take a style set eventually (headings and code
  are taller); defer until styles exist.

### 4.2 The DW pipeline

- Platform crate `kern-dwrite` (`#[cfg(windows)]`); `kern-layout` stays
  `#![forbid(unsafe_code)]`.
- One `IDWriteFactory`; `IDWriteTextFormat` per `StyleKey`; font fallback.
- Per display line: encode to UTF-16 in a reused buffer;
  `IDWriteTextAnalyzer::AnalyzeScript` (implement the analysis source) and
  `AnalyzeBidi` in the same pass; split script runs into font runs with
  `IDWriteFontFallback::MapCharacters`; per font run `GetGlyphs` +
  `GetGlyphPlacements`; reduce glyphs to UTF-16 units (a glyph's cluster is
  `[cluster[g], cluster[g+1])`, advance on the cluster's last unit, times the
  fallback scale); ascent/descent from font metrics scaled by `size/em`.
- Cache shaped lines by `(text hash, StyleKey, font generation)` on the block
  slot.

### 4.3 Cluster contract and the view's caret stops

- A caret stop exists only at a cluster boundary. `walk_line_stops` must use
  the shaped clusters; `DisplayMap` stays cluster-free (it owns surrogate,
  widget and CRLF legality only).
- The view's `normalize_caret` gains `Layout::normalize_to_stop` (2.10) so a
  combining mark stops being a separate caret stop - the documented M0 gap.
- Test vectors: `"fi"` ligature `[0, 8]`, `"e\u{0301}"` `[0, 8]`, `"a中"`
  `[8, 16]`, `"🙂"` `[0, 16]`.
- `reduce_clusters(clusters, glyph_advances, text_len) -> Vec<f32>` is a pure
  function; test it exhaustively, leave only COM plumbing untested.

### 4.4 Testing without Windows

- `cargo check --target x86_64-pc-windows-gnu` for the COM code.
- Pure reducers and the font-run splitter tested on Linux with synthetic
  inputs.
- A `cfg(windows)` `dw-golden` dumper writes JSON `(text, style, advances,
  ascent)` for a corpus; commit the goldens and replay them in a Linux test
  through the same reducer. `FakeMetrics` built from the goldens exercises the
  layout path end to end.

### 4.5 Sequencing

Prerequisites: `DisplayMap::line_text`/`line_runs` (or the layout `line_runs`
in 1.5), the shaped-run trait, and a shell that paints at all. **Recommend**
after layout M1 and shell M0; before IMM32 composition and TSF. Do not block
typing speed on DW: layout M1 is the speed fix.

## 5. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk), as in KU-win-013.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **kern-layout M1** - incremental engine: dirty slots, block-relative storage, two-level summary, anchoring, viewport-limited window | 5 | 4 | 3 | 0.71 | The typing blocker: 3.6 cmd/s -> 100+; differential tests against the M0 `Layout` make it safe |
| 2 | **kern-shell M0** - Win32 window + GDI painter + input/keymap seam | 4 | 3 | 2 | 0.80 | First runnable app; check-only on this host; forces the paint/input seams to be real |
| 3 | **kern-view M1** - mouse selection, IME hooks, indentation/list Enter, multi-cursor seam, shaping-aware stops | 4 | 2 | 2 | 1.00 | Small and pure; the input/clipboard/display-list slice should ride with shell M0 |
| 4 | **DirectWrite metrics adapter** - shaped runs, clusters, fallback, goldens | 3 | 4 | 3 | 0.43 | Needs a Windows host for goldens and the paint path first |
| 5 | **Layout perf pass** - P1 scratch atoms, P2 one measurement pass, P5 stop cache | 3 | 2 | 1 | 1.00 | Fold into layout M1 after the phase profile; do not guess |

### Recommended next 2

1. **kern-layout M1.** Every command costs 300 ms; nothing else can be
   evaluated at scale until that is fixed, and it changes the read API the
   shell will paint against (do it before the shell to avoid writing the
   painter twice).
2. **kern-shell M0**, with the minimal view additions it needs (keymap/event
   translation, clipboard commands, `line_runs`-based paint list) folded into
   its scope. It closes the loop window -> input -> view -> layout -> pixels
   and is the first unit whose output is an app.

Runner-up: **kern-view M1** - if the goal is semantics rather than an app,
mouse selection, IME hooks and list-aware indentation are cheap, pure and
fully testable on Linux. DirectWrite waits for a Windows host and a paint
path; TSF and UIA wait longer.

## 6. Rejected ideas, collected

- Reusing a block by id alone or hash alone; absolute `y` as canonical.
- Returning scroll positions instead of deltas from layout.
- Keying reveal by caret line only; a per-caret display cache.
- Grapheme logic inside `DisplayMap`; per-char metrics as the final
  `TextMetrics` shape.
- DirectWrite/Direct2D before the display-list seam and the GDI placeholder.
- TSF before IMM32 composition; UIA before the text/selection model is stable.
- GDI with a proportional font in M0 (layout and paint would disagree).
- DIPs in the M0 shell (physical pixels until DirectWrite).
- Multi-cursor implementation in M1 (keep the seam only).
- A full Markdown list model for Enter; line-prefix heuristics first.
- Optimizing the atom pass before a phase profile exists.
