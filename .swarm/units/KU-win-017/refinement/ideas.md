# KU-win-017 refinement ideas - after `kern-shell` M0: from a window that works to a window you can live in

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `kern-shell` M0 - a platform-neutral `App` (events in, effects and
a `PaintPlan` out), a pure keymap in `kern-view/src/input.rs`, and a thin
`cfg(windows)` Win32/GDI host that compiles for `x86_64-pc-windows-gnu` but has
never run. 38 suites pass on Linux; the host is type-checked only.

The three threads below: (1) close the M0 gaps in an order that makes the app
usable, (2) evolve the metrics/paint seam *before* writing DirectWrite, and
(3) build the Windows evidence loop so every later unit can be judged.

## 0. What must not regress

1. **`kern-view` stays `#![forbid(unsafe_code)]`**; all shell `unsafe` stays in
   the Win32/GDI modules.
2. **`App` stays the brain.** Every new policy (mouse, selection, save,
   composition, DPI) enters as an `Event` and leaves as an `Effect`; `win32.rs`
   only translates messages. If a decision can be tested on Linux, it does not
   belong in the wndproc.
3. **`PaintPlan` stays the single frame description.** GDI now, DirectWrite
   later, tests always: a backend that needs data the plan lacks is a plan bug,
   not a painter bug.
4. **The M0 keymap table and its exhaustive modifier sweep stay green**, and
   `keymap` remains the only shortcut table (no second VK switch in the host
   beyond the VK -> `Key` translation).
5. **The randomized reference-model replay stays the shell oracle**; every new
   event kind (mouse, composition, save results) joins the seeded soup.
6. **`cargo check --workspace --target x86_64-pc-windows-gnu` stays a gate**,
   and clippy `-D warnings` stays clean for both targets.
7. **`GdiFont` outlives the `App` that measures with it.** `Host` field order
   enforces it today; keep that invariant explicit.
8. **Default trait methods keep the mock path bit-identical.** Any new
   `TextMetrics` hook defaults to the current behavior, and every wrapper
   (`CountingMetrics`, test doubles) forwards it.

## 1. M0 gaps, prioritized

| Gap | User impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Selection painting | High - invisible selection looks like lost text | S-M | Low-Med | paint plan spans | **Do first** |
| Mouse click/drag | High - no mouse is unusable in 2026 | S | Low | selection paint | **Same unit** |
| Clipboard copy/cut/paste | High - selection is pointless without it | S | Low | selection | **Same unit** |
| Save As + Open dialog | High - cannot save new docs or open files | S | Low | - | **Same unit / next** |
| Dirty save-point + close prompt | High trust - silent data loss on close | S | Low | save flow | **Same unit** |
| Focus/caret visibility, blink | Low-Med - polish, hides caret when unfocused | S | Low | - | Cheap ride-along |
| AltGr / dead keys | High for non-US users, invisible to US testers | S-M | Med | real layouts | After the core |
| IME (IMM32, then TSF) | High for CJK users | M-L | Med-High | composition paint | After selection |
| DPI (`WM_DPICHANGED`) | Med - laptop + external monitor | S-M | Low | `set_metrics` seam | Small, do early |
| Resize debounce | Med - dragging the edge on 3.8 MB is a rewrap storm | S | Low | - | With DPI |
| Widget / block chrome | Med - quotes/tasks/rules are invisible today | M | Low | renderer R1 | Renderer M1 |
| Horizontal scroll | Low - wrap plus hard-break already bounds lines | M | Med | scroll-x model | **Reject for now** |

### 1.1 Selection: the geometry is the work, the pixels are easy

`EditorState::selection()` exists and `LinePaint` has no place for it. The
painter change is trivial (fill a highlight before the text); the exact
source-range -> per-line x geometry is the part that needs tests.

**Quick path (recommend for M1, no `kern-layout` change).** For each visible
line, intersect the selection's source range with the line's source range and
derive the two x positions from the existing public API:

```rust
// caret_x = layout.caret_rect_with(offset, affinity)?.x, clamped into the line
let x0 = if start == line.source.start { 0.0 } else { caret_x(start, Affinity::After) };
let x1 = if end   == line.source.end   { line.width } else { caret_x(end, Affinity::Before) };
```

Why the affinities: at a shared soft-wrap boundary `After` takes the later
line for the selection start, `Before` stays on the earlier line for the end,
so a selection crossing a wrap is split exactly once. Hidden runs collapse to
one x (the highlight paints through them); a widget clamps to its edge. Fully
covered lines use `0..line.width` and an empty line inside the selection still
paints a sliver.

**Exact path (Option, when IME or search needs display ranges).** Add to
`LayoutView`:

```rust
pub struct LineSpan { pub line: usize, pub x: f32, pub width: f32 }
pub fn source_range_rects(&self, range: Range<usize>, lines: Range<usize>) -> Vec<LineSpan>;
pub fn display_range_rects(&self, range: Range<usize>, lines: Range<usize>) -> Vec<LineSpan>;
```

Both share `walk_line_stops` (currently `pub(crate)` in `hit.rs`), so the
highlight, the IME composition underline and search hits use one geometry.

**Paint plan shape.** Keep it per line so the z-order is natural:

```rust
pub struct LinePaint {
    pub line: usize,
    pub y: f32,
    pub height: f32,
    pub baseline: f32,            // new: DirectWrite needs it, GDI ignores it
    pub selection: Vec<Span>,     // new: filled before the runs
    pub composition: Vec<Span>,   // new: underlined after the runs
    pub runs: Vec<TextRun>,       // TextRun gains `width: f32`
    pub caret: Option<Rect>,
}
```

**Tests (headless):** a multi-line selection tiles every visible line exactly
once and in order; a selection through a soft wrap belongs to exactly one line
at the boundary; a selection over `**` has no hole; a half-widget selection
snaps to the widget edge; an empty selected line paints; a scrolled-away
selection paints nothing; a reverse selection paints the same spans as a
forward one.

### 1.2 Mouse: `Event::Mouse` in `App`, `WM_*` only translates

The click/drag state machine is policy and should be host-tested. Add to
`Event`:

```rust
MouseDown { x: f32, y: f32, shift: bool, clicks: u8 },
MouseMove { x: f32, y: f32 },   // only while dragging
MouseUp,
```

`App` keeps `drag_anchor: Option<Caret>` and translates client points to layout
points with `y + state.scroll()` (line `x` is 0 today). On down: `SetFocus`,
hit-test with `layout().offset_at_point_with(point, Affinity::Before)`,
Shift-click keeps the existing anchor, double-click selects the word,
triple-click the line, otherwise `set_caret`. On move: `set_selection(anchor,
head)`. On up: clear the anchor.

The host arms: `WM_LBUTTONDOWN` (`MK_SHIFT`, `SetCapture`), `WM_MOUSEMOVE`
while captured, `WM_LBUTTONUP` (`ReleaseCapture`), `WM_LBUTTONDBLCLK`
(`CS_DBLCLKS` is required in the window class - it is not set today). Wheel
already works.

Notes:
- Word/line ranges should come from `kern-view` (`word_range_at(source)`,
  `line_range_at(source)`) because the word class already lives there;
  re-deriving it in the shell duplicates policy.
- `set_selection` calls `settle()`, which follows the caret: dragging past
  the window edge scrolls almost for free, but one line per mouse move. A
  proper edge autoscroll (fraction of viewport per event) is an **Option**.
- `WM_SETCURSOR` can keep the class I-beam; no app event needed.

### 1.3 Save As, Open dialog, dirty save-point, close prompt

Today `App::save` (app.rs:251) clears `dirty` when it *emits* `Effect::Save`,
restores it only through `Event::SaveFailed`, and errors on an untitled
buffer. That is optimistic bookkeeping, not confirmation.

- **Save round trip.** Keep `dirty` until `Event::Saved` arrives (host writes
  synchronously, then dispatches it); `SaveFailed` keeps it dirty with the
  error. Add a `saving: bool` so a re-entrant Ctrl+S cannot double-write.
- **Save As.** `Event::Save` with no path emits `Effect::SaveAs`; the host runs
  `GetSaveFileNameW` (`Win32_UI_Controls_Dialogs`, comdlg32) and dispatches
  `Event::SaveAsResult(Option<PathBuf>)`; the app sets the path, saves, and the
  title updates from `Untitled` to the file name. Same for `Effect::OpenDialog`
  (`GetOpenFileNameW`) and Ctrl+O. `OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT |
  OFN_PATHMUSTEXIST`, a Markdown filter, and a `.md` default extension.
- **Keymap.** `KeyAction` needs more host verbs (`SaveAs`, `Open`, maybe
  `New`). Prefer one `KeyAction::Host(HostAction)` enum over growing the view
  API with file verbs; `Save` is already a leak of shell policy into the view.
- **Dirty save-point.** `dirty` today means "edited since open", so undoing
  back to the saved text still shows `*`. Simplest honest fix: a monotonic
  document revision in `App` (increment on `document_changed`) and
  `saved_revision`; conservative but cheap. Exact: expose a history position
  and compare `(position, redo_len)` - an **Option** if `History` can offer it.
- **Close prompt.** `WM_CLOSE` destroys unconditionally. Route it through
  `Event::CloseRequested`: clean -> `Effect::Quit`; dirty -> `Effect::ConfirmClose`;
  the host shows Yes/No/Cancel, and Yes saves first (Save As if untitled).
  Scripted dialog results make this fully host-testable.
- **Atomic write.** `std::fs::write` truncates before writing. Use a temp file
  in the same directory and `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, or
  `ReplaceFileW` to keep attributes. A crash mid-save must never eat the file.
- **Encoding is its own unit.** `read_to_string` rejects ANSI/UTF-16 files and
  keeps a UTF-8 BOM as U+FEFF in the first block; Enter inserts `\n` into CRLF
  documents, producing mixed endings. Detect BOM/encoding, preserve (or
  normalize) newlines, write back the original convention. The wiki says to
  port the macOS codec semantics; do not smuggle this into the Save As unit.
- **Open while dirty** currently discards edits silently. The same confirm
  flow should cover it.

### 1.4 DPI is a view seam, not a Win32 arm

`GdiFont` reads DPI once (gdi.rs:53) and there is no `WM_DPICHANGED` arm.
Handling it needs `EditorState::set_metrics(M)`, which does not exist -
`LayoutEngine` has no metrics setter either. That is a small cross-crate unit:

- `LayoutEngine::set_metrics(metrics)` marks every block for re-layout (a DPI
  change is rare: full relayout of 3.8 MB is ~230 ms, acceptable) or bumps a
  metrics generation used by the reuse key.
- `EditorState::set_metrics` applies it, keeps caret/selection/scroll, settles.
- Host `WM_DPICHANGED`: recreate `GdiFont`, replace the app's metrics,
  `SetWindowPos` to the suggested `RECT` in lParam, repaint. `PerMonitorV2` is
  already declared at startup.
- Headless test with `MockMetrics::monospace().with_line_height(30.0)`: the
  layout rebuilds, the caret stays anchored, scroll re-clamps, text unchanged.
- Reject rebuilding the whole `App` to dodge the seam: it loses undo history
  and the dirty flag for a DPI change.

### 1.5 Resize: debounce the width, keep the height immediate

Every `WM_SIZE` with a new width calls `SetWidth`, which rewraps every block -
hundreds of ms on the 3.8 MB fixture, per pixel of a drag. Height is cheap
(`SetViewportHeight` only clamps scroll). The report's "two syncs" is really
one expensive rewrap plus a cheap follow; a combined `Command::SetViewport`
saves the follow, not the rewrap.

**Recommend:** apply height immediately; debounce width to `WM_EXITSIZEMOVE`
(or a ~120 ms one-shot timer) and paint the old layout clipped to the new
client while waiting. Add `WM_GETMINMAXINFO` so the viewport cannot collapse.

### 1.6 AltGr and dead keys: extract the character pipeline and test it

The WM_CHAR filter (win32.rs:143-169) is untestable where it lives, and the
report already flags AltGr. Extract a pure function into a host-testable
module:

```rust
fn char_text(unit: u16, surrogate: &mut Option<u16>) -> Option<String>;
```

Tests: control units dropped, ASCII kept, `>= 0xA0` kept, high/low surrogate
recombination, lone low surrogate dropped, non-surrogate clears the buffer.

Then the layout matrix on Windows (**Open** until run): US, German
(`AltGr+Q=@`, `AltGr+E=€`, dead acute), French AZERTY, Polish, Spanish
(`ñ`, `á`), US-International. The honest unknowns:
- Alt-held input may arrive as `WM_SYSKEYDOWN`/`WM_SYSCHAR`, which the wndproc
  does not handle at all. If so, route `WM_SYSCHAR` through the same text path
  when `ctrl && alt` (AltGr) and leave menu accelerators alone.
- Dead keys rely on `TranslateMessage` composing state before `WM_CHAR`.
  Mostly this just works, but a dead key followed by a bound key (an arrow)
  can leave pending composition state. Test it; only take over `ToUnicodeEx`
  if it actually breaks.
- `WM_UNICHAR` (SendInput `KEYEVENTF_UNICODE`, some IMEs, automation) is not
  handled; add it for free.

### 1.7 IME: IMM32 committed text first, inline composition second, TSF much later

The view already has the policy stub (`Composition { display_range, text }`,
`Command::SetComposition`, cleared by any edit), but `SetComposition` sets no
`EditOutcome` flag, so `needs_repaint()` is false and the host would not even
repaint. Fix that first (`composition_changed` in `EditOutcome`).

- **IME-0 (cheap, mostly already works).** With default IME handling, committed
  text arrives as `WM_CHAR` and the surrogate recombination inserts CJK. What
  is missing is the composition window position: on `WM_IME_STARTCOMPOSITION`
  take `ImmGetContext`, call `ImmSetCompositionWindow` at the caret
  (`LayoutView::caret_rect`), and `ImmSetCandidateWindow` near it. This makes
  CJK input usable without any inline painting.
- **IME-1 (inline composition).** Handle `WM_IME_COMPOSITION`:
  `GCS_RESULTSTR` -> `ImmGetCompositionStringW` -> `Event::Text`, clear;
  `GCS_COMPSTR` -> `Event::Composition(Some(string))`; `WM_IME_ENDCOMPOSITION`
  -> clear; `WM_IME_SETCONTEXT` -> `DefWindowProc` first, then clear
  `ISC_SHOWUICOMPOSITIONWINDOW` once we paint inline (keep the candidate list).
  Keep the composition display range in the app: `Event::Composition` maps the
  caret to display units (`LayoutView::display_at_source`) and builds the
  `Composition` - testable on Linux. Paint it underlined via the same span
  geometry as selection. Guard `WM_CHAR` while composing so the result is not
  inserted twice (`WM_IME_CHAR` exists too).
- **IME-2 (TSF).** The long-term stack per the wiki, but it is a COM
  apartment, `ITfThreadMgr`/`ITfDocumentMgr`, an `ITextStoreACP` and a key
  event sink - a large unit only worth it once IMM32 hits a wall and there is
  a Windows host to validate. **Reject TSF now.**

### 1.8 Horizontal scroll: reject for now

`wrap_atoms` (layout.rs:684) hard-breaks words and only lets a *single* atom
wider than the width overflow alone; trailing whitespace may hang. So a line
exceeds the viewport by at most one atom, and there is no product case for a
scroll-x model yet. Clamp runs to the plan width in the painter and document
the limitation. Revisit only if a "no wrap" mode becomes a requirement (code
editing); it would belong in `EditorState` (`scroll_x`), the paint translation
and hit testing - a real unit, not a Win32 flag.

### 1.9 Widgets and block chrome

`WidgetKind` is only `Image` today, and `LinePaint` paints `U+FFFC` in the text
font. More visible is what is *not* painted: `HiddenBlock` roles are dropped
entirely, so block quotes have no bar, task items no checkbox, thematic breaks
no rule, and list items no bullet (the marker is hidden). That is a WYSIWYG
correctness gap, not polish.

**Recommend** `LinePaint.chrome: Vec<Chrome>` with `Chrome { x, width, kind }`
and `ChromeKind::{QuoteBar, TaskCheckbox { checked }, Rule, ListBullet, ...}`,
mapped from `BlockMarkerRole` (the role for list markers has no ordered/bullet
payload - either extend the role in `kern-core` or inspect the hidden marker
text). The GDI painter draws rects, a check mark and a rule; the paint plan
tests assert the chrome. Image widgets get an explicit placeholder box with alt
text; real image decoding (WIC) is a later unit.

## 2. Win32 host review notes (fix while in there)

1. **The WM_CHAR double-insert invariant is implicit and fragile.** The loop
   always calls `TranslateMessage`, so a bound `WM_KEYDOWN` still queues a
   `WM_CHAR`; it is safe only because every bound non-text key yields a control
   char the filter drops. A future printable binding (Ctrl+Space for IME
   toggle is the classic) would insert text. Either add a `swallow_char` flag
   set when a bound key is handled, or document and test the invariant.
2. **`WM_PAINT` allocates a memory DC and bitmap every frame** (win32.rs:197).
   Cache them in `Host` keyed by size.
3. **`TextOutW` y is the top of the font cell, not the baseline.** It is
   correct only while `line.height == tmHeight`; add `baseline` to
   `LinePaint` now so DirectWrite does not inherit a latent alignment bug.
4. **Never hold `&'static mut Host` across a message-pumping call.** `host()`
   manufactures a mutable reference from `GWLP_USERDATA`; a modal
   `MessageBox` or file dialog can re-enter `WM_PAINT`. The current code
   happens to drop the borrow first - make it a documented rule.
5. **Focus/caret.** No `WM_SETFOCUS`/`WM_KILLFOCUS` caret state and no blink
   timer: the caret paints while unfocused and never blinks. Add a `focused`
   flag (hide the caret) and a `WM_TIMER` blink; both are cheap.
6. **No `WM_SYSKEYDOWN`/`WM_SYSCHAR` arms.** Alt+F4 reaches DefWindowProc
   (fine), but AltGr text may arrive there (see 1.6). Handle only the AltGr
   case.
7. **`WM_CLOSE` has no dirty prompt** (see 1.3) and `WM_DESTROY` is the only
   cleanup.
8. **Save clones the whole document on the UI thread** (`app.text()` is a rope
   walk into a `String`) and writes synchronously. Fine at 3.8 MB, wrong at
   50 MB; a background save with `WM_APP` completion is the later shape.
9. **Startup open failure** shows a message box owned by a not-yet-shown
   window; open after `ShowWindow` or report in-window.
10. **`GdiMetrics` is a raw DC copy.** `Host` field order keeps the font alive,
    but `App<GdiMetrics>` can be built independently on Windows and dangle.
    Document it, or make the metrics hold an `Rc` to the font state (which the
    advance cache wants anyway).
11. **The surrogate buffer is per-host state** with no test; it moves into the
    pure function of 1.6.
12. **Wheel sign is correct** (positive wheel -> `-delta` pixels -> scroll up ->
    `Command::Scroll` adds to offset), but it is only a code reading; keep it on
    the Windows manual checklist.

## 3. Renderer: from GDI monospace to DirectWrite/Direct2D

### 3.1 Stage it so each stage is independently validatable

| Stage | Text | Paint | New risk |
|---|---|---|---|
| **R0 (landed)** | GDI monospace, per-char extents | GDI `TextOutW`, double buffer | none - type-checked only |
| **R1** | GDI + advance cache + styled fonts | GDI fills, selection, chrome, widgets | pixels on Windows |
| **R2** | DirectWrite metrics behind `TextMetrics` | still GDI | shaping vs wrap agreement |
| **R3** | DirectWrite | Direct2D on an HDC render target | run x vs layout x |
| **R4** | DirectWrite | DXGI swap chain, glyph atlas, dirty rects | device loss, present, latency |

**Recommend R1 in the next renderer unit** and R2 as its own unit with goldens.
R3 can use `ID2D1DCRenderTarget` and keep the existing `BeginPaint`/`BitBlt`
structure - no swap chain, no device loss, no present loop; move to R4 only
when frame latency is the measured problem.

### 3.2 R1: GDI hardening

- **Advance cache.** `GdiMetrics::advance` calls `GetTextExtentPoint32W` per
  char per measurement; a width change re-measures the entire document. Cache
  ASCII in a fixed array plus a `HashMap` for the rest, keyed by font and DPI,
  shared behind an `Rc`. `GdiMetrics` stops being `Copy` (nothing requires
  that; `Clone` is enough). Add a chars/s micro-bench before and after.
- **Styled fonts.** A small HFONT cache keyed by `(weight, italic, underline,
  height, family)`: regular, bold (strong), italic (emphasis), bold-italic,
  underline (link). Strikethrough is a drawn line (GDI has no attribute).
  `Theme::style_color` already covers color.
- **Fallback honesty.** One GDI font shows tofu for CJK/emoji on many systems.
  Do not build an ad-hoc GDI fallback ladder; document it and let R2 fix it.
- **Paint order in one place:** background, code-span background, selection,
  composition underline, text runs, caret, block chrome.
- **Back-buffer cache** (see 2.2).

### 3.3 `TextMetrics` must carry shaping, not just widths

`TextMetrics` measures per char; a shaper measures per run. Wrapping sums
advances while painting shapes runs, so with a proportional font the chosen
breaks and the painted widths disagree. The `line_breaks` hook proposed in
KU-win-016 is the right instinct but underspecified:

```rust
fn line_breaks(&self, display_text: &str, width: f32) -> Vec<usize>;
```

1. **Hidden markers are in `display_text` but must measure zero.** Passing the
   raw display string to DirectWrite measures Markdown syntax that is never
   drawn, so breaks land in the wrong place.
2. **Widgets do not measure like text.** A widget's advance is
   `widget_advance(kind)`, not the font's width for `U+FFFC`.
3. **Breaks alone do not make widths exact.** The wrapped line's width must
   come from the same shaping, or the caret x and the line box disagree.

**Refined proposal:** three defaulted hooks, all `Option` so the mock/GDI path
is bit-identical:

```rust
pub trait TextMetrics {
    // ... advance, widget_advance, line_height, ascent, tab_advance ...

    /// Break opportunities (UTF-16 offsets into `text`) for a visible run.
    /// `None`: the current whitespace rule.
    fn break_opportunities(&self, _text: &str) -> Option<Vec<usize>> { None }

    /// Exact advance of `text` drawn as one run at pen `x`.
    /// `None`: sum of per-char advances.
    fn run_advance(&self, _text: &str, _x: f32) -> Option<f32> { None }

    /// Cluster start offsets (UTF-16) of `text`; caret stops may not fall
    /// elsewhere. `None`: every char boundary.
    fn cluster_starts(&self, _text: &str) -> Option<Vec<usize>> { None }
}
```

`wrap_display_line` builds the line's *visible* text plus a visible -> display
index map (hidden atoms contribute nothing; widgets stay atoms with their own
advance and forced opportunities around them), asks `break_opportunities`,
maps them back, and measures between breaks with `run_advance`. Add a
randomized test that the new path with all-`None` metrics produces exactly the
old wrapping.

DirectWrite must cache shaped results per `(text, style, width, font, dpi)`
(or the document gets re-shaped on every width sync), and every `TextMetrics`
wrapper must forward the new methods - `CountingMetrics` silently disabling
shaping in tests would be a nasty regression. Add a wrapper test with a fake
shaper that returns `Some`.

### 3.4 Clusters and the caret contract

The existing contract (cluster advance on the *last* unit, zero on the rest)
keeps x monotone but still allows caret stops inside a cluster, because stops
are atom boundaries (between a base and its combining mark, for instance).
DirectWrite supplies real cluster boundaries; filter caret stops to cluster
starts (plus line ends), and let hit testing snap to the nearest cluster
boundary. A ligature has no interior caret x; a ZWJ emoji is one cluster.

Test corpus: base+combining, Devanagari virama, ZWJ emoji, flag pairs, Hangul
jamo. Assert the caret x set equals the cluster x set and
`offset_at_point(caret_rect(offset)) == offset` round-trips.

### 3.5 Fallback must be one resolver shared by metrics and painter

`IDWriteFontFallback::MapCharacters` per run, with one `IDWriteTextFormat`
per resolved face/script. The critical rule: the object that measures and the
object that paints must resolve the *same* fallback for the same text, or the
layout wraps with one face and draws with another. Put the font collection,
fallback and format cache in one `Arc<DwriteFonts>` and give it to both sides.
Never let the painter re-resolve independently.

### 3.6 Golden replay

The only honest way to validate shaping without a Windows host in the loop.

- **Recorder** (Windows-only bin, lives with the DirectWrite adapter): write
  one JSON per case.
- **Replayer** (Linux test): a `GoldenMetrics` implementing `TextMetrics`
  from the JSON, driving the real `LayoutEngine` and hit testing.
- **Schema:**

```json
{
  "schema": 1,
  "os_build": "22631.4460",
  "dwrite_version": "...",
  "font": { "family": "Segoe UI", "size_pt": 11, "dpi": 96 },
  "font_files": [ { "path": "C:\\Windows\\Fonts\\segoeui.ttf", "sha256": "..." } ],
  "cases": [ {
    "name": "cjk-mixed",
    "text": "...",
    "width": 320.0,
    "lines": [ { "utf16": [0, 12], "width": 301.5 } ],
    "clusters": [ { "utf16_start": 0, "x": 0.0 } ],
    "caret_x": [ 0.0, 7.0 ]
  } ]
}
```

- **Assertions:** golden line ranges equal the engine's line boxes; every caret
  stop's x equals the golden cluster x within 0.01 px; hit-test round trips;
  total height = lines x line height.
- **Corpus:** ASCII prose, kerning pairs (`AV`, `To`), ligatures (`fi`, `ffl`),
  CJK, emoji (single and ZWJ), combining marks, tabs, a long unbreakable word,
  mixed scripts. RTL cases are expected-fail until bidi is modelled.
- **Drift:** goldens are only comparable when OS build and font hashes match;
  otherwise assert structural invariants (monotone x, sorted clusters, line
  width <= width + one atom) and warn.
- **Do not fake goldens.** A hand-written mock golden only tests the harness;
  say so in the report.

### 3.7 Painting in R3

`TextRun` gains `width` (from the layout measurement) and `LinePaint` gains
`baseline`. Draw each run at its layout x with a cached `IDWriteTextFormat`
for its style; do not rebuild `IDWriteTextLayout` per frame. Because R2 made
layout measure the same runs, painted widths match the plan. Cache shaped runs
per `(block, block_generation, width, dpi)` - `LayoutView::block_generation`
is public, so invalidation is exact.

### 3.8 Bidi is a display-map problem, not a renderer setting

The display map is logical order. DirectWrite reorders RTL visually inside a
layout, so caret and selection geometry from logical offsets would be wrong.
**Do not enable bidi shaping** until the display map is bidi-aware (visual
order plus a mapping). Document Arabic/Hebrew as unsupported; the golden
corpus marks them expected-fail.

### 3.9 Crate layout and COM ergonomics

- **Recommend a new `kern-dwrite` crate**, `cfg(windows)`, owning the COM
  unsafe and the `DwriteFonts`/`GoldenMetrics` code. `kern-layout` stays
  platform-neutral and mock-testable; `kern-shell` depends on it only on
  Windows.
- `windows-sys` exposes raw COM vtables - workable but verbose. Using the
  `windows` crate just in this crate for ergonomic interfaces is an
  **Option**; mixing with the shell's `windows-sys` is fine.
- Features needed: `Win32_Graphics_DirectWrite`, `Win32_Graphics_Direct2D`,
  `Win32_Graphics_Dxgi` (+ `_Common`), `Win32_System_Com`.

## 4. Validation on Windows

### 4.1 Evidence split

| Linux can | Only Windows can |
|---|---|
| keymap, app state machine, paint plan, randomized replay | window creation, message order (`WM_KEYDOWN` vs `WM_CHAR`), focus |
| build the headless workspace; cross-check the GNU target | real GDI/DirectWrite metrics, DPI transitions, pixels |
| golden harness with mock goldens | real goldens, IME, dead keys, AltGr, wheel sign |
| clippy/fmt both targets | latency, resize storms, save to disk |

### 4.2 Smoke script (`windows/scripts/smoke.ps1`)

Non-interactive gates first, GUI checklist at the end:

```powershell
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
  cargo fmt --check
  cargo clippy --workspace --all-targets -- -D warnings
  cargo test --workspace
  cargo run --release -p kern-bench
  cargo run --release -p kern-view --bin command-bench
  cargo run --release -p kern-layout --bin layout-bench
  if ($args -contains '-Interactive') {
    cargo run --release -p kern-shell -- ..\test-fixtures\stress-test.md
  }
} finally { Pop-Location }
```

An **Option** worth considering: a `kern-shell --screenshot <md> <png>` mode
that creates a hidden window, paints one frame into a bitmap and encodes a
PNG. It turns "the pixels look wrong" into an attachable artifact without
needing a human at the keyboard. It is the cheapest real-pixel evidence we
can get from a Windows host.

### 4.3 Manual matrix (the part a script cannot see)

| Area | Cases |
|---|---|
| Layouts | US, German (AltGr, dead acute), French AZERTY, Spanish (dead ñ), Polish, US-International |
| IME | Japanese, Chinese (Pinyin), Korean - composition window position, commit, inline composition |
| DPI | 100/150/200%, drag between monitors, mixed DPI, restore from minimize |
| Input | typing, arrows, Home/End, PageUp/Down, Shift-selection, Ctrl+arrows, Ctrl+A/Z/Y, wheel both directions |
| Mouse | click, drag, shift-click, double-click word, triple-click line, drag past the edge |
| Resize | small/large, during drag (must not freeze), minimize/restore |
| Files | Save, Save As, Open, close dirty (Yes/No/Cancel), CRLF file, UTF-8 BOM, read-only file |
| Visual | caret visible and blinking, selection colors, quote bar/task/rule/bullet chrome, code/link/strong styles |

### 4.4 Benchmark roster

| Layer | Tool | Metric | Decides |
|---|---|---|---|
| Core pipeline | `kern-bench` (12 metrics) | rope/parse/inline/decorate/display/edit | cross-platform parity with macOS/Linux |
| View commands | `command-bench` | mixed commands/s, p50 per class | product responsiveness on 3.8 MB |
| Layout | `layout-bench` | full layout ms, one-block sync | cold open, resize |
| Metrics | new micro-bench | chars/s through `GdiMetrics` (then DirectWrite) | whether the advance cache pays |
| App | new latency log in `Host` | cold open -> first paint; keydown -> paint end p50/p95/p99; resize rewrap | the only user-visible number |
| Memory | `GetProcessMemoryInfo` | working set after opening 3.8 MB | sanity |

Methodology, same as `kern-bench`: warmup, N >= 50 samples, report min/p50/
p95/p99 and CV, record Windows build, CPU, DPI, font, and whether the session is
a VM or Remote Desktop (both skew everything). Do not gate CI on runner perf;
gate locally against a saved baseline.

### 4.5 CI

`.github/workflows/ci.yml` is macOS-only. **Recommend adding a `windows`
job** (`windows-latest`): `cd windows; cargo test --workspace`,
`cargo clippy --workspace --all-targets -- -D warnings`, and a `cargo check
--target x86_64-pc-windows-gnu` job on Linux/ubuntu. This is the first place
the `cfg(windows)` code is compiled *and its tests run* on the OS it targets,
and it costs one workflow stanza.

### 4.6 What the user must run

```
cd windows
cargo test --workspace
cargo run --release -p kern-shell -- ..\test-fixtures\stress-test.md
```

then the manual matrix (4.3) and, for numbers:

```
cargo run --release -p kern-bench
cargo run --release -p kern-view --bin command-bench
cargo run --release -p kern-layout --bin layout-bench
```

Report back: Windows build, DPI, the command outputs, a screenshot, and any
item of 4.3 that failed. A `windows/README.md` does not exist yet; the smoke
instructions belong there so they do not live only in a unit report.

## 5. Next units ranked

Scores 1-5: impact = product value, effort = cost, risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **File lifecycle M1** - Save As/Open dialogs, save round trip, save-point dirty, close prompt, atomic write | 4 | 2 | 1 | 1.33 | Prevents data loss; almost all host-testable; encoding policy follows |
| 2 | **Shell editing M1** - selection paint, mouse, clipboard, focus/caret | 5 | 3 | 2 | 1.00 | The unit that makes it feel like an editor; needs the layout spans |
| 3 | **Renderer R1** - styled fonts, chrome/widgets, advance cache, back-buffer cache | 4 | 2 | 2 | 1.00 | Visual quality; DPI can ride along |
| 4 | **AltGr/dead keys + char pipeline extraction** | 3 | 1 | 2 | 1.00 | Cheap code, expensive validation (needs layouts) |
| 5 | **Settings** - JSON in `%APPDATA%`, font/theme | 2 | 1 | 1 | 1.00 | Cheap, after the renderer owns a `Theme` |
| 6 | **Windows evidence harness** - smoke.ps1, CI job, latency log, README | 2 | 1 | 1 | 1.00 | Enabler, not a product unit; fold into 1 and 2 |
| 7 | **DPI + resize policy** - `set_metrics`, `WM_DPICHANGED`, width debounce | 3 | 2 | 2 | 0.75 | Multi-monitor correctness |
| 8 | **Packaging** - portable exe/MSIX, icon, file association, signing | 3 | 2 | 2 | 0.75 | Release-time |
| 9 | **DirectWrite R2 + golden replay** | 4 | 4 | 4 | 0.50 | Needs a Windows golden host; the harness half is buildable here |
| 10 | **IME IMM32 inline composition** | 4 | 4 | 4 | 0.50 | CJK input; depends on composition painting and Windows evidence |
| 11 | **Horizontal scroll** | 1 | 3 | 2 | 0.20 | Reject/defer (1.8) |

### Recommended next 2

1. **File lifecycle M1.** It is the cheapest way to stop losing users' work
   (Save As, open dialog, close prompt, confirmed save, atomic write), and
   nearly all of its policy can be tested on this host with scripted dialog
   results. Encoding detection stays a separate follow-up.
2. **Shell editing M1.** Selection paint plus mouse plus clipboard plus caret
   focus turns the M0 demo into something a person can actually edit in. The
   selection-span geometry is the only part that needs care; the quick path in
   1.1 reuses the existing public layout API.

If the process wants the single combined "Shell M1" from the brief, do both in
one unit - but split the commits (editing vs file) so a Windows failure in one
half does not block the other. The Windows smoke script and CI job should be
delivered with whichever of the two lands first; Renderer R1 is the runner-up.
