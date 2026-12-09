# KU-win-019 refinement ideas - after shell editing M1

Advisory brainstorm for the unit after the one that made the Windows shell an editor.
Nothing here is committed scope. Tags: **Recommend** (do this), **Option** (viable,
decide later), **Reject** (do not do this), **Open** (needs evidence or a product
decision).

What landed in KU-win-019: selection painting per visual line, mouse selection
(click/drag/shift-click/double-click word/triple-click line, drag autoscroll),
plain-text clipboard copy/cut/paste with LF normalization on paste, focus-aware
caret, and the native vertical scrollbar - all with the policy in `App` and the
Win32 message arms type-checked only.

Still true after it:

- The Win32 host has **never run on a real Windows box**. CI
  (`.github/workflows/windows.yml`) builds and tests but never launches;
  `windows/scripts/smoke-windows.ps1` has a launch half nobody has executed.
- No find bar, IME, DPI handling, DirectWrite/D2D, menu, encoding detection, file
  watching, caret blink or multi-cursor.
- Copy is plain display text only; `CopyFlavor::Markdown` exists in the view but
  no UI reaches it.
- `EditOutcome` has no composition flag: `Command::SetComposition` changes state
  the host is never told to repaint (a latent IME bug).

---

## 0. What must not regress

1. **`App` stays the brain.** Every new policy (find, IME policy, DPI metrics,
   conflict prompts, autosave) enters as an `Event` or a documented `App` API and
   leaves as an `Effect`; `win32.rs` only translates messages.
2. **`PaintPlan` stays the single frame description.** Find hits, composition
   text/underline, chrome and blink are plan data - never painter guesses. A
   backend that needs data the plan lacks is a plan bug.
3. **The save point is the dirty definition.** Codec, watching and autosave must
   keep `dirty == document_text != saved_text` true; a codec must not disturb it.
4. **`kern-view` stays `#![forbid(unsafe_code)]`**; all `unsafe` stays in the
   Win32/GDI modules.
5. **Selection geometry is derived from the layout**, never re-invented from the
   text: `selection_lines` is the one routine and new consumers (find,
   composition) should share its machinery rather than duplicate it.
6. **`shell_shortcut` + `keymap` remain the only shortcut tables.** Menu
   accelerators (when a menu exists) must dispatch the same `App` events.
7. **The seeded randomized replay stays the shell oracle.** Every new event kind
   (find, composition, blink, disk change, DPI) joins the soup with a model
   invariant.
8. **No host borrow across a message-pumping call** (dialogs, message boxes,
   clipboard, IME context).
9. **Both targets stay green:** `cargo check --workspace --target
   x86_64-pc-windows-gnu` and clippy `-D warnings` for host and GNU.

---

## 1. Editing M1 gaps: what to finish before leaving the text surface

| Gap | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Windows bring-up + smoke | Critical | S | Low | a real Windows box | **Do first** |
| Find bar | High | M | Med | selection spans (done) | **Next feature** |
| 4th-click select-all | Low | S | Low | - | **Cheap ride-along** |
| Word/line-wise drag | Med | S | Low | drag unit state | **Ride-along** |
| Copy as Markdown | Med | S | Low | - | **Ride-along** |
| CRLF clipboard payload | Med | S | Low | - | **Ride-along** |
| Empty-selection copy | Low | S | Low | product decision | **Open** |
| Caret blink | Low | S | Low | `WM_TIMER` | **Option** |
| Multi-cursor | Med-High | L | High | a real `Selections` refactor | **Own unit later** |
| Drag-and-drop text / middle-click | Low | M | Med | - | **Reject now** |

### 1.1 Find bar

The next real editor feature, and the reason selection spans were worth doing
properly. Keep the policy in `App`, the matching in `kern-view`, and the input
box in the host.

**Events / effects (headless-tested):**

```rust
pub enum Event {
    ..., FindRequested, FindQuery(String), FindNext, FindPrevious, FindClose,
}
pub enum Effect {
    ..., FindBar(bool),   // show/hide the host's edit box and focus it
}
```

**Match model in `kern-view` (`find.rs`):**

```rust
pub struct FindOptions { pub case_sensitive: bool }        // smart case decides
pub fn find_matches(text: &str, query: &str, options: FindOptions) -> Vec<Range<usize>>;
```

- Smart case: case-sensitive iff the query contains an uppercase char.
- Case-insensitive matching must keep **byte offsets exact**. Do not
  `to_lowercase()` the whole document (some chars expand and offsets shift).
  Fold char-by-char with a single-char simple fold
  (`ch.to_lowercase().next().unwrap_or(ch)`) and walk the original chars in
  lockstep; ASCII gets a `memchr`/`match_indices` fast path.
- M1 searches **source text** (`state.text()`). A match inside a hidden marker
  selects invisible text - document it. **Option:** search display text per
  block and map back with `display_to_source`, which is what the user actually
  sees, at the cost of per-block maps.
- Empty query clears the match list.

**Policy in `App`:** `find_query`, `matches: Vec<Range<usize>>`, `current:
Option<usize>`. Query change recomputes and selects the first match at or after
the caret (not match 0). Next/previous wrap and call `set_selection` +
`ScrollTo` (the reveal is already internal through `set_selection`). Closing
keeps the current match selected - do not restore an old selection; that state
is never worth the bugs. A document edit while find is open recomputes matches
and keeps the caret.

**Paint:** extend `LinePaint`:

```rust
pub struct HitSpan { pub x: f32, pub width: f32, pub current: bool }
pub struct LinePaint {
    ..., pub selection: Vec<SelectionSpan>,
    pub hits: Vec<HitSpan>,            // find matches, under text, above selection
    pub composition: Vec<CompositionSpan>,  // IME, after text (see 2.1)
}
```

Draw hits under text, selection over them (or a blended color), so the current
match and the selection do not fight. The geometry should come from one shared
source-range helper: refactor `EditorState::selection_lines` into a generic
`range_lines(range) -> Vec<LineSelection>` used by selection and find.

**Host UI:** a child `EDIT` control in a ~28 px strip at the top of the client
area is the pragmatic M1. `EN_CHANGE` -> `Event::FindQuery`; Enter -> `FindNext`;
Shift+Enter -> `FindPrevious`; Esc -> `FindClose`. The messy part is focus and
key routing: while the box has focus the editor does not see keys, so the box
must be subclassed (or the loop must run `IsDialogMessage`) to catch Enter/Esc/
Ctrl+F. Budget for that, not for the matching.

**Tests (headless):** match list and offsets, smart case, next/prev wrap,
select-and-reveal, query change starts from the caret, close keeps the match,
edit invalidates/recomputes, a match across a soft wrap paints on two lines,
Unicode case folding, empty query clears, no matches is a clean no-op. Replace
is a separate later unit (two inputs, match iteration, undo grouping).

### 1.2 4th click selects all

Windows editors commonly go caret -> word -> line -> all. The host already counts
clicks (`Host::clicks`, `win32.rs`); today everything `>= 3` is a triple.

- Add `MouseKind::QuadClick`; the host maps count 4 to it and caps the counter
  (5th click keeps select-all until a fresh press resets).
- `App` handles it as `Command::SelectAll`, and sets the drag anchor/unit so a
  following drag has a defined behavior (recommend: anchor at the click offset
  and restart a char-wise drag, like a fresh press).
- Test the 1..5 click policy in `App`; the counter itself stays host-only.

### 1.3 Word-wise (and line-wise) drag

Today `DoubleClick` selects a word but a following `Drag` extends char-wise
because `handle_mouse` only keeps `drag_anchor`.

- Add `drag_unit: DragUnit { Char, Word, Line }` to `App`, set by Down (Char),
  DoubleClick (Word), TripleClick (Line), QuadClick (Char after select-all).
- On drag with `Word`, take `word_range_at(head_offset)` and use its near edge
  as the head; if the word intersects the anchor's word, select exactly the
  anchor word so dragging back shrinks correctly. Same shape for `Line` with
  `line_range_at`.
- Tests: double-click then drag left/right extends by whole words; dragging back
  onto the original word returns exactly to it; triple-click drag by lines;
  drag past the viewport edge still autoscrolls.

This is ~30 lines plus tests and turns a rough edge into expected behavior.

### 1.4 Copy as Markdown

`EditorState::copy_text(CopyFlavor::Markdown)` already returns the exact source
selection. Only the UI is missing.

- Make the flavor flow through the shell instead of adding a parallel path:
  `Event::Copy(CopyFlavor)` (or keep `Event::Copy` and add
  `Event::CopyMarkdown`; the flavor-carrying form is cleaner and scales to rich
  formats later). `ShellAction::Copy(CopyFlavor)` with Ctrl+C = Plain and
  Ctrl+Shift+C = Markdown; `WM_COPY` is always Plain.
- Test: Markdown payload includes markers, works multi-line, empty selection
  no-ops, cut stays plain.
- The Edit menu item comes with the menu unit; the shortcut can land now.

### 1.5 Empty-selection copy

Current: no-op. Options:

- **Keep no-op (recommend for now).** It is what a Win32 `EDIT` control does and
  never silently overwrites the clipboard. The Edit menu can disable Copy when
  the selection is collapsed, which makes the behavior legible.
- **Copy the caret's source line including its break** (`line_range_at`), the
  VS Code/code-editor convention. Cheap, but surprising in a prose editor and
  it must go through the source text, not the display text.

Pick one and pin it in a test. If line-copy is wanted, consider a separate
binding rather than overloading Ctrl+C.

### 1.6 Clipboard flavor and line endings

Windows convention: `CF_UNICODETEXT` carries **CRLF** line breaks. The buffer is
LF and `set_clipboard` writes the payload verbatim, so a multi-line copy emits
LF today. Modern Notepad and many apps accept LF, but Word, Teams and older
controls expect CRLF.

- Normalize at the App boundary (`clipboard_payload`: LF -> CRLF for the copy
  effect only), keep the buffer LF, and keep paste's CRLF -> LF
  (`normalize_newlines` already exists). Test the round trip: copy a two-block
  selection -> payload has CRLF -> paste -> buffer has LF.
- **Rich clipboard** (`CF_HTML`/`CF_RTF` so Word keeps formatting) is a later
  unit. The seam is the effect payload:
  `Effect::SetClipboard(ClipboardData { text: String, html: Option<String> })`.
  Do not build it now; just avoid a second copy path that would make it hard.
- Pasting HTML as Markdown is a much bigger unit; keep `CF_UNICODETEXT` only.
- Add the classic aliases while here: Ctrl+Insert = Copy, Shift+Insert = Paste,
  Shift+Delete = Cut (one line each in `shell_shortcut`).

### 1.7 The multi-cursor seam (honest version)

There is no cheap half-multi-cursor worth building. What already helps:

- `LinePaint.selection` is a `Vec<SelectionSpan>` per line, so the paint side
  can show many cursors without a shape change.
- `EditOutcome.last_edits` is already a list, so a command can produce several
  primitive edits.
- `is_caret_position`/display maps already forbid carets inside widgets and
  surrogate pairs.

What is singular everywhere: `EditorState.selection`, `caret`, `drag_anchor`,
history records (`caret_before/after`, `selection_before/after`), and every
motion. A real multi-cursor unit needs a `Selections` type (ordered, merged
ranges, one primary), commands applied per range with edits merged into one undo
step, and mouse Alt+click / Ctrl+D UX. That is an L unit, not a ride-along.

**Recommend:** do not add a speculative `Selections` now. If a small seam is
wanted, add one accessor - `EditorState::selection_ranges()` returning an
iterator with one item - so new code (find, copy) goes through it and the later
refactor changes one function instead of every call site. **Reject** paint-only
multi-cursors: a UI that shows carets that do not edit is a lie.

### 1.8 Other small M1 gaps

- **Caret blink** - `WM_TIMER` (`SetTimer` with `GetCaretBlinkTime`), an
  `Event::Blink` in `App` toggling a flag; input resets it to visible; the plan
  hides the caret when off; the timer dies on `WM_DESTROY` and blink pauses
  during IME composition. Headless-testable by sending the events. Low impact,
  but it is what makes the caret feel alive.
- `WM_GETMINMAXINFO` minimum window size (belongs with DPI scaling, 2.2).
- Press inside an existing selection then drag: today it collapses to the click
  and extends. Drag-and-drop of the selection is a later unit; leave it.
- `caret_visible` is redundant with `caret.is_some()` (documented as always
  equal). Harmless; consider deleting the field when the paint plan is next
  touched.

---

## 2. IME (IMM32) and DPI: the next host-facing input units

### 2.1 IME: fix the view seam first, position the composition window second, inline painting third

Current state: `Composition` and `Command::SetComposition` exist in
`kern-view`, `EditorState.composition` is cleared by every edit, but:

- `EditOutcome` has **no composition flag** and `apply(SetComposition)` sets
  none - the host would never repaint.
- `PaintPlan` has no composition field.
- `win32.rs` has no `WM_IME_*` arm; committed text only works through `WM_CHAR`.

**Step 0 (headless, do first):** add `composition_changed` to `EditOutcome`
(or a dedicated `needs_repaint` reason), set it in `SetComposition`, and clear
it (with a flag) on every edit that clears the composition. Tests: set -> flag;
edit -> cleared + flag; composition does not move the save point or the dirty
flag.

**Step 1 (headless paint):** `LinePaint.composition: Vec<CompositionSpan>` with
the provisional text and an underline. `Composition { display_range, text }` is
already in display UTF-16 coordinates, and `LineBox.content_display` is the
per-line display range, so the span is a direct intersection - but note the
composition text is **not in the document**, so the plan must carry the text to
draw (not just an underline) and its width must be estimated from
`TextMetrics::advance` of that text. The caret should paint after the
composition (the IME's `GCS_CURSORPOS` is the refinement). Tests: span at the
caret, split across a soft wrap, clipped to the viewport, hidden when
unfocused, cleared on commit/cancel.

**Step 2 (App policy):** `Event::Composition(Option<String>)` -> compute the
display range from the caret's display offset (source -> display via the block
map at the caret) and the text's UTF-16 length -> `Command::SetComposition`.
Commit path stays `Event::Text` (verbatim) -> `Insert` (which clears the
composition). End-of-composition is `Event::Composition(None)`.

**Step 3 (host, Windows only):**

- `WM_IME_STARTCOMPOSITION`: `ImmGetContext`, position with
  `ImmSetCompositionWindow(COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos:
  caret })`, `ImmReleaseContext`.
- `WM_IME_COMPOSITION`: `GCS_RESULTSTR` -> read with
  `ImmGetCompositionStringW` -> `Event::Text`; `GCS_COMPSTR` -> read ->
  `Event::Composition(Some)`; reposition on both.
- `WM_IME_ENDCOMPOSITION` -> `Event::Composition(None)`.
- `WM_IME_SETCONTEXT`: `DefWindowProcW` first, then clear
  `ISC_SHOWUICOMPOSITIONWINDOW` once inline painting exists (keep the candidate
  list).
- Guard `WM_CHAR`/`WM_IME_CHAR` while composing so the result is not inserted
  twice. Which IME sends which is **Open** until a real IME is in front of it.
- Position from `App::state().caret_rect()` minus scroll, in client pixels, and
  reposition on scroll/resize/typing.

**Headless-testable:** everything in steps 0-2 (composition range, paint spans,
commit-once policy, clearing, save point untouched).
**Windows-only:** IMM32 calls, composition window placement, candidate list,
Japanese/Chinese/Korean IME behavior, the double-insert guard.
**TSF:** reject for now - a COM apartment and `ITextStoreACP` is a large unit only worth it when IMM32 hits a wall.

### 2.2 DPI: a metrics-replacement seam, not a Win32 arm

Current state: PerMonitorV2 awareness is set at startup, `GdiFont` reads the
window DPI once, and there is no `WM_DPICHANGED` arm and no way to replace
`EditorState`'s metrics.

The seam, innermost first:

```rust
// kern-layout
impl<M: TextMetrics> LayoutEngine<M> {
    pub fn set_metrics(&mut self, metrics: M);   // invalidate every slot
}
// kern-view
impl<M: TextMetrics + Clone> EditorState<M> {
    pub fn set_metrics(&mut self, metrics: M);   // keep caret/selection/scroll, settle
}
// kern-shell
impl<M: TextMetrics + Clone> App<M> {
    pub fn set_metrics(&mut self, metrics: M);
}
```

The simple `set_metrics` marks all blocks for re-layout. A DPI change is rare and
a full remeasure of the 3.8 MB fixture is ~230 ms - acceptable. Only add a
metrics generation to the reuse key if a real profile says otherwise.

Host `WM_DPICHANGED` (Windows only): new DPI in `wparam`, suggested rect in
`lparam`; `SetWindowPos` to the suggested rect; recreate `GdiFont`; hand its
metrics to the app; invalidate. Also scale the `WM_GETMINMAXINFO` minimum, and
put `PerMonitorV2` in the manifest (packaging, 5.1) so it applies before the
first window. The old `GdiMetrics` copies keep the old font alive through `Rc`,
which is fine.

**Headless test:** `MockMetrics::monospace().with_line_height(30.0)` ->
layout rebuilds, text unchanged, caret keeps its source offset, selection
survives, scroll re-clamps, paint plan line heights change, and a
`CountingMetrics` proves the display maps were reused while lines were
remeasured.
**Windows-only:** `WM_DPICHANGED` delivery, dragging between a 100% and a 150%
monitor, font smoothing, suggested-rect honoring.

---

## 3. Renderer: R1 now, shaping later without breaking the layout contract

Current state is R0: GDI monospace, `TextOutW` per run, a memory DC + bitmap allocated on every `WM_PAINT`, per-char `GetTextExtentPoint32W` for every non-ASCII char, and the painter ignores `LinePaint.baseline` (it draws at the line top - a latent alignment bug that DirectWrite would inherit).

| Stage | Text measurement | Paint | Gate |
|---|---|---|---|
| **R0 (landed)** | GDI per-char, monospace | GDI `TextOutW`, per-paint buffer | type-checked only |
| **R1** | GDI + advance cache + styled fonts | GDI fills/chrome, baseline, cached back buffer | needs a Windows screen |
| **R2** | DirectWrite metrics behind `TextMetrics` (cluster API) | still GDI | shaping vs wrap agreement, golden replay |
| **R3** | DirectWrite runs | Direct2D on an HDC render target | run x vs layout x |
| **R4** | DirectWrite | DXGI swap chain, glyph atlas, dirty rects | device loss, present, latency |

### 3.1 R1 - concrete GDI polish (recommend before any DirectWrite)

1. **Baseline draw:** `text_y = line.y + line.baseline - metrics.ascent()`.
   Today `baseline == ascent` so it is a no-op, but it is the rule that keeps
   alignment correct when line height gains padding or a shaped font's ascent
   differs from GDI's `tmAscent`. Pin it with a golden of the painter ops.
2. **Advance cache** in `GdiMetrics`: a `Rc<RefCell<HashMap<char, f32>>>` behind
   `advance(&self)` for non-ASCII; ASCII already uses the monospace fast path.
   A new `GdiMetrics` gets a fresh cache, so a font change is invalidation.
3. **Back-buffer cache** in `Host`: keep the memory DC + compatible bitmap,
   recreate only on `WM_SIZE`, delete on destroy. Today every paint allocates
   a full-client bitmap.
4. **Chrome from the plan, not the painter:** quote bars, list bullets, task
   boxes, code-span backgrounds, rules. Add a `LinePaint.chrome: Vec<Chrome>`
   (with a kind + rect) and paint it in both backends. This is the first place the
   plan becomes a real frame description rather than text + selection.
5. Keep the per-run `TextOutW`; styled fonts (bold/italic) already switch.

### 3.2 The shaping path: clusters, fallback and how `TextMetrics` evolves

`TextMetrics` is per-char today, and its doc already anticipates clusters: "a
metrics implementation that shapes clusters returns the cluster advance on the
last char of the cluster and zero on the rest". That convention is the escape
hatch - formalize it.

**Step 1 (R2, compatible):** add a defaulted cluster method that reproduces
today exactly:

```rust
pub struct Cluster { pub len: usize /* chars */, pub advance: f32 }
pub trait TextMetrics {
    ..., // advance/widget_advance/line_height/ascent/tab_advance unchanged
    fn clusters(&self, text: &str) -> Vec<Cluster> {
        // default: one cluster per char, advance(ch)
    }
}
```

`kern-layout` walks clusters instead of chars and splits each cluster's advance
over its UTF-16 units with the existing "last unit carries it" rule, so caret x
stays monotone and never lands inside a cluster. Every existing test passes
because the default is byte-identical behavior; a mock shaper can merge
combining marks and ligature-like pairs and be tested on Linux.

**Step 2: caret stops vs shaping clusters.** Caret stops should be grapheme
boundaries (UAX #29) regardless of font: a caret between `e` and a combining
acute is wrong for every renderer. That belongs in `kern-core`'s display-map
normalization (`is_caret_position`), independent of shaping, and is testable
against the spec corpus. Shaping clusters can be coarser (ligatures); a caret
inside a ligature snaps to the cluster edge for painting, which is acceptable.

**Step 3 (R3): shaped runs in the plan.** `TextRun` gains a resolved face and
optional glyph data:

```rust
pub struct TextRun {
    pub x: f32, pub width: f32, pub text: String,
    pub style: Style,
    pub face: Option<FontId>,          // resolved by the shaping layer, not the painter
    pub glyphs: Option<Vec<Glyph>>,    // when present the painter draws these, not text
}
```

The key rule: **the painter never re-itemizes**. Font fallback and script itemization happen once, in the shaping layer that produced the plan, so paint x and layout x can never disagree.

**Fallback is the hidden cost.** DirectWrite does not hand you fallback for free when you shape manually: you itemize with `IDWriteFontFallback::MapCharacters` (per script/font run), then `GetGlyphs`/`GetGlyphPlacements` per run. That is why the staged plan is right:

- R2-Tier A (**recommend first**): use `IDWriteTextLayout` per block only as a *verification oracle* - compare its line breaks, run widths and caret positions against our GDI/mock layout on a corpus and log mismatches. Nothing user-visible changes; the disagreement data decides whether Tier B is safe.
- R2-Tier B: a real `TextMetrics` that itemizes + shapes text into cluster advances, so our wrapping uses shaped widths. Fallback faces become part of the metrics' cache key.
- R3: move the shaped runs into the plan and let D2D consume them.

**Bidi/RTL:** out of scope until shaping exists; say so explicitly instead of half-supporting it. Selection spans stay one rect per line for LTR.

### 3.3 Golden replay

Three layers, each honest about where it can run:

1. **Plan goldens (Linux):** `PaintPlan` is deterministic under `MockMetrics`
   and `PartialEq`. Serialize it in a stable text form (floats rounded to
   0.01), store under `windows/crates/kern-shell/tests/golden/plans/`, compare in
   a `golden_replay.rs` test, regenerate with `KERN_BLESS=1`. Fixtures: empty
   doc, wrapped stress doc, a selection, find hits, composition, unfocused.
2. **Painter-op goldens (Linux):** a `RecordingPainter` implementing `Painter`
   records `FillRect`/`TextOut { x, y, text, style }`; golden the ops. This is
   the test that pins the baseline rule and the selection-under-text order
   without a screen.
3. **Shaped-run goldens (Windows host only):** a Windows run dumps JSON per
   fixture (`clusters`, advances, resolved faces, run x/width). Commit it; on
   Linux replay it against the plan to assert cluster boundaries are caret-stop
   compatible and widths agree within tolerance. Do not pretend DirectWrite
   runs on Linux - the golden is data, the producer is Windows.

`TextRun.width` is already documented as the plan's measured width, "so a shaper-backed painter can compare its own shaped width against it" - the golden replay is exactly that comparison, written down.

---

## 4. File fidelity M2, external change watching, background save

| Item | Impact | Effort | Risk | Call |
|---|---|---|---|---|
| Codec (BOM, UTF-16, CRLF, byte writes) | High | M | Low (headless) | **Do next** |
| External change watch + conflict policy | High trust | M | Med | **After codec** |
| Background save + generations | Low now | M | Med | **Bundle with autosave** |
| Autosave / crash recovery | Med | M | Med | **Option later** |
| Read-only prompt, long paths | Med | S | Low | **Ride along with codec/packaging** |

### 4.1 Codec: the remaining half of the file lifecycle

Current behavior, unchanged by KU-win-019:

- `App::open_path` uses `std::fs::read_to_string`: **non-UTF-8 files cannot be
  opened at all** (UTF-16 Notepad files, PowerShell 5 output, corporate ANSI).
- A **UTF-8 BOM is not stripped**: it becomes U+FEFF in the document.
- **CRLF survives in the rope** but Enter inserts `\n`, so one edit mixes it.
- `Effect::Save(PathBuf)` carries no encoding: the host reads `app.text()` and
  writes UTF-8/LF, so any non-UTF-8 convention is lost.

Recommended shape (all headless-testable):

```rust
pub enum Encoding { Utf8, Utf8Bom, Utf16Le, Utf16Be }
pub enum Newline { Lf, CrLf, Cr, Mixed(Newline) }
pub struct FileCodec { pub encoding: Encoding, pub newline: Newline }
pub struct DecodedDocument { pub text: String, pub codec: FileCodec }
pub fn decode(bytes: &[u8]) -> Result<DecodedDocument, DecodeError>;
pub fn encode(text: &str, codec: &FileCodec) -> Vec<u8>;
pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()>;
```

- `App` owns the codec (set on open, kept on Save As), and the save effect
  carries bytes: `Effect::Save { path: PathBuf, contents: Vec<u8> }`. The host
  stops knowing what a BOM is; `write_atomic` grows a byte variant.
- **Normalize on open, restore on save:** strip BOM, CRLF/CR -> LF, remember
  the convention, re-expand on save. This is what makes Enter-on-CRLF correct
  and the save point stable across reopen.
- Detection order: BOM (UTF-8, UTF-16 LE/BE) -> strict UTF-8 -> clear error
  with the byte offset of the first bad byte. UTF-32 BOMs are recognized only
  to say "not supported". NUL bytes -> refuse as binary.
- UTF-16 lone surrogate -> refuse to open rather than corrupt on save.
- Mixed endings: remember the dominant style, show `CRLF (mixed)`, normalize
  on save. Per-line preservation is **Reject**.
- ANSI/Shift-JIS: refuse now; an "Open with encoding..." prompt backed by
  `encoding_rs` is a later **Option**.
- Tests: BOM matrix x content classes (ASCII/CJK/emoji), newline matrix, a
  round-trip fixed point, distinct errors for truncated UTF-8/lone
  surrogate/NUL/UTF-32, dirty flag untouched by codec, edit+undo back to the
  save point is clean, and a reopen of our own saved bytes equals the text.

### 4.2 External change watching and the save conflict

Nothing watches the file; `file.rs` says it plainly: last writer wins. Two
editors (or git, or a sync client) silently destroy each other.

- **Host (thin):** a watcher thread on the file's directory with
  `ReadDirectoryChangesW(FILE_NOTIFY_CHANGE_LAST_WRITE | _SIZE | _FILE_NAME)`,
  coalesced after ~250 ms of quiet, posting `WM_APP_DISK_CHANGED`; the wndproc
  re-reads through the codec and dispatches `Event::DiskChanged { text:
  Option<String> }` (`None` = deleted). Stop with an event on `WM_DESTROY` and
  join. Never trust the event type; always re-read.
- **App policy:** compare against `saved_text` first - our own save's event is
  ignored by content. Clean + differs -> reload silently (reset history and
  save point, keep path, clamp caret). Dirty + differs -> stash `pending_disk`
  and emit `Effect::ConfirmReload`; `Event::ReloadChoice(Reload | KeepMine |
  Cancel)` resolves it. Deleted -> mark missing; Save recreates, Save As offered.
- **Close the save race anyway:** the watcher can miss events. Before writing,
  the host should compare the disk content with the last saved text and answer
  `Event::SaveConflict` instead of writing if it changed. Keep IO in the host,
  policy in `App`: `Effect::Save { path, contents, expected_prior }`.
- Tests: scripted sequences for clean reload, dirty keep/reload/cancel,
  own-save ignored, delete then save/recreate, delete then Save As, burst
  coalescing, change while the close prompt is open, and a conflict on save.

### 4.3 Background save and autosave

Only worth doing as one "persistence scheduler" unit:

- Generations: `Effect::Save { generation, .. }`, `Event::Saved { generation }`,
  `SaveFailed { generation, message }`; stale generations are ignored (the
  current one-in-flight rule becomes explicit).
- Host writer thread posts completion; the window must not be destroyed before
  the write finishes - a `closing` state keeps the loop alive, never
  `PostQuitMessage` first. Join the thread on destroy.
- Autosave should be **crash-recovery only** (a shadow copy under
  `%LOCALAPPDATA%\Kern\backup` keyed by a hash of the absolute path + sidecar
  JSON), never writing the user's file. Auto-save-in-place is **Reject**: it
  fights external changes and makes the save point meaningless.
- Recovery prompt on open, backup deleted on successful save/discard/clean
  close, backup failures logged not modal.

---

## 5. Packaging, benchmarks and the real-Windows smoke

### 5.1 Packaging (small, do early)

- `windows/crates/kern-shell/build.rs` embedding an `.rc` via
  `winresource`/`embed-resource`: icon, `VERSIONINFO` from `CARGO_PKG_VERSION`,
  and the manifest. Manifest contents: `PerMonitorV2` dpiAwareness,
  `longPathAware`, Win10/11 `supportedOS` GUIDs.
- `WNDCLASSW.hIcon` from the embedded icon (today null).
- Portable zip + SHA-256 attached to a release first; WinGet when there is a
  first release; Inno Setup when associations/start menu matter; MSIX only
  when auto-update is a real requirement (note its AppData virtualization).
- Stay unsigned while the audience is developers, publish hashes, and never
  say "signed". SmartScreen will warn on first run - say so in the release
  notes.

### 5.2 Benchmark harness (claim-safe)

`kern-bench` already has fixture hashing, environment record, percentiles, CV
gate, JSON baselines. What is missing is Windows orchestration:

- `windows/scripts/bench-windows.ps1`: build release, run `kern-bench
  --save-baseline`, `command-bench`, `layout-bench`, a new `metrics-bench`
  (GDI/DirectWrite chars/s), and the app latency log; write an artifact packet
  `windows/benchmarks/<timestamp>-<host>/` with `MANIFEST.md`,
  `environment.ps.json` (OS build, CPU, RAM, GPU, DPI, power plan, session
  type, VM/battery), core JSON, console log.
- `KERN_LATENCY_LOG=<path>` in the host: input timestamp -> `EndPaint`
  timestamp, CSV rows (`input_to_paint_us, paint_us, lines, bytes`), off by
  default. This is the only user-visible number.
- Claim rules: never compare across machines/sessions/DPI; pin fixture hash +
  commit + release profile; report p50/p95/p99 with N >= 50 for published
  numbers; no CI perf gating on shared runners; label battery/RDP/VM/thermal
  conditions; never mix harness and app numbers.
- `windows/README.md` does not exist yet - write it with the roster, the
  claim rules, and the manual matrix.

### 5.3 Smoke script: from "it launches" to "it edits"

`smoke-windows.ps1` today builds/tests and, unless `-SkipLaunch`, opens the
fixture, waits 3 s, closes it and checks exit code 0. CI does not even run it
(the workflow runs the cargo steps directly). Extend it:

- **Assert the title:** after launch, `MainWindowTitle` is `stress-test.md -
  Kern`; wait for `MainWindowHandle != 0` instead of a blind sleep.
- **`-UiSmoke` (interactive, opt-in):** copy the fixture to a temp file, launch
  it, `AppActivate`, then use `[System.Windows.Forms.SendKeys]::SendWait`:
  type `hello`, Shift+Left, Ctrl+C, read `Get-Clipboard` and assert the copied
  text, then Ctrl+S, wait for the file to change and assert the new content and
  the clean title. Save and restore the user's clipboard around it. This is the
  first end-to-end exercise of `WM_CHAR`/`WM_KEYDOWN`, the clipboard and the
  save path in one script - best-effort, not CI (SendKeys races).
- **`-Matrix`:** print the manual checklist for what automation cannot do:
  IME (JP/CN/KR composition window and commit), DPI drag between monitors,
  mouse click/drag/double/triple/4th, selection colors, scrollbar thumb,
  clipboard from Notepad with CRLF, paste into Word, dialogs cancel, close
  prompt save/discard/cancel, resize during drag, external file change.
- Keep `-SkipLaunch` for headless CI and add `-KeepArtifacts` for logs.
- The first real run should happen before more host code lands: every unit
  after it gets cheaper.

---

## 6. Next units ranked

Scores 1-5: impact = product value, effort = cost, risk = chance of subtle bugs
or rework. Ratio = impact / (effort + risk). Ties break by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Windows bring-up + smoke/UI smoke + manual matrix** | 5 | 1 | 1 | 2.50 | The whole host is unexecuted; one session finds the real bugs |
| 2 | **File fidelity M2** - codec, byte writes, attributes, long paths | 4 | 2 | 1 | 1.33 | Fully headless; prevents silent corruption |
| 3 | **DPI metrics seam** - `set_metrics` through the three layers + `WM_DPICHANGED` | 3 | 2 | 1 | 1.00 | Small cross-crate change; needs a second monitor to validate |
| 4 | **Packaging basics** - manifest, icon, version, zip + sums | 3 | 2 | 1 | 1.00 | Tiny; unlocks the long-path and DPI manifest story |
| 5 | **Selection/copy polish bundle** - 4th click, word drag, Copy as Markdown, CRLF clipboard, Insert aliases | 2 | 1 | 1 | 1.00 | One day; closes every M1 limitation that is a decision, not a feature |
| 6 | **Find bar** | 4 | 3 | 2 | 0.80 | Next editor capability; policy headless, host child-control wiring is the risk |
| 7 | **Renderer R1** - advance cache, baseline, back-buffer, chrome | 4 | 3 | 2 | 0.80 | Needs a Windows screen to judge; do after bring-up |
| 8 | **External change watch + conflict policy** | 3 | 2 | 2 | 0.75 | Needs the codec to re-read safely |
| 9 | **Background save + autosave/recovery** | 3 | 2 | 2 | 0.75 | Same completion plumbing; one unit |
| 10 | **Multi-cursor** | 4 | 5 | 4 | 0.44 | A real `Selections` refactor, not a seam |
| 11 | **IME IMM32** - composition window, inline painting, commit | 3 | 4 | 4 | 0.38 | Essential for CJK users; needs a host with an IME |
| 12 | **Caret blink** | 1 | 1 | 1 | 0.33 | Trivial polish; can ride along anywhere |

### Recommended next 2

1. **Windows bring-up (+ smoke extension)** - half a day, no new features:
   run `smoke-windows.ps1` on a real box, add the `-UiSmoke` typing/clipboard/
   save round trip, and walk the manual matrix for mouse, scrollbar, dialogs,
   clipboard and resize. Everything host-side after this is cheaper and the
   current pile of type-checked-only code stops growing.
2. **File fidelity M2** - the headless unit to run in parallel: it needs no
   Windows, completes the file lifecycle, and targets exactly the files
   Windows users have (UTF-16 Notepad output, CRLF, BOM). Data corruption is
   the one bug class an editor must never ship.

If the process tracks feature units only, take **Find bar** as #2 and let the
bring-up be its first validation step (it adds host code - a child edit control
- so it needs the real box anyway). File fidelity then comes right after.

---

## 7. Open questions for the user

1. Empty-selection Copy: keep no-op (Win32 `EDIT`), or copy the line (code
   editors)? Proposal: no-op now, revisit with the menu.
2. Default Copy flavor: plain display text (current) or Markdown source?
   Proposal: plain, Copy as Markdown on Ctrl+Shift+C.
3. Clipboard line endings: adopt CRLF on `CF_UNICODETEXT` (Windows convention)
   even though the buffer is LF? Proposal: yes, normalize only at the effect.
4. Find in M1: source text (simple, hidden-marker matches) or display text
   (what the user sees, more code)? Proposal: source now, display if it bites.
5. 4th click: select all (VS Code) or keep repeating line selection? Proposal:
   select all.
6. Multi-cursor: is it on the roadmap at all, or does one cursor stay the
   product? It changes how much history/selection work to invest in.
7. Signing: stay unsigned for the developer audience, or budget a certificate
   before the first public zip? Proposal: unsigned + SHA-256 until a release
   audience exists.
