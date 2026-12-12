# KU-win-035 refinement ideas - after the DirectWrite pure half

Advisory brainstorm for what follows the style seam, UTF-16 converter, replay v2 and
fallback table. Nothing here is committed scope; line numbers are from the tree at the
time of reading (035's files uncommitted, program.md still says "in progress" while
`build/report.md` says complete - a program-state update is pending).

Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do
this), **Open** (needs evidence or a product decision).

Paths are relative to `windows/crates/` unless they start with `windows/` or `wiki/`.

---

## 0. Facts found while reading (they shape every section below)

1. **The style already exists upstream; layout throws it away.**
   `DisplayKind::Text { styles: StyleSet }` is in the display map
   (`kern-core/src/display.rs:98-108`), but `display_line_atoms` matches
   `DisplayKind::Text { .. }` (`kern-layout/src/layout.rs:849`) and calls
   `push_text_atoms(..., metrics)` (`layout.rs:854`), which shapes with the plain hook
   (`layout.rs:932`). Threading is a signature change, not a data-model change.
2. **`push_text_atoms` has two more style-blind spots**: the invalid-shape fallback and
   the tab-splitting path both call `metrics.advance(ch)` (`layout.rs:940-944`,
   `961-965`); they should call `advance_styled(ch, style)`.
3. **Vertical metrics are layout-wide, not per line.** `Layout::build_with_inset` reads
   `metrics.line_height()`/`ascent()` once (`layout.rs:228-229`) and copies them into
   every `LineBox` (`layout.rs:261-262`). `LineBox` already has per-line `height` and
   `baseline`, so per-style verticals are possible - but they touch wrapping, the height
   summary, `BlockSlot` heights and every test that assumes uniform lines.
4. **`Atom` carries no style** (`layout.rs:692-703`), and the atom/stop caches are keyed
   by display line index only (`layout.rs:721-780`). That stays sound: a `Layout` is
   immutable, its metrics never change, and style comes from the map - no cache key
   change is needed.
5. **`text_advance` is public and used by the IME composition overlay**
   (`kern-view/src/state.rs:438`); it must keep measuring regular by default.
6. **Block-level style has no carrier.** `DisplayMap` exposes only ranges
   (`display.rs:156-163`), while `BlockKind` (`kern-core/src/block_index.rs:46-59`) is
   concrete and available where layout builds. Heading/code-block emphasis therefore
   needs an explicit block base style, not just the inline set.
7. **Paint already consumes styles, measurement does not.** `Style::from_set`
   (`kern-shell/src/paint.rs:109-118`) and GDI's four font variants
   (`kern-shell/src/gdi.rs:37-76`) exist, but GDI metrics are regular-only by admission
   (`gdi.rs:9-10`). The style seam is exactly the missing measurement half.
8. **DPI is a unit trap.** Layout coordinates are window (physical) pixels;
   `font_size` and `readable_width` are logical and scaled by DPI at use
   (`kern-shell/src/app.rs:1430-1437`, `gdi.rs:126-149`). A DWrite format must be given
   the DPI-scaled size in DIPs (1 DIP = 1 px without a transform), or every advance
   disagrees with GDI by `dpi/96`.
9. **The host speaks `windows-sys`**, not the `windows` crate
   (`kern-shell/Cargo.toml:31-47`); only `windows-sys` is in the lock. Adding `windows`
   is a real (small) dependency addition: `windows-core`, `windows-targets` and the
   arch crate.
10. **`TabbedMetrics` silently drops the styled hooks.** It overrides `advance` and
    `shape` but not `advance_styled`/`shape_styled` (`kern-shell/src/metrics.rs:79-137`),
    so wrapping a styled backend in it falls back to the default (regular) hooks. Any
    wrapper must forward the styled pair - this is a concrete fix for the threading unit.
11. **Replay v2 records one run per fixture, no style, one vertical pair**
    (`kern-layout/src/replay.rs:126-159`). A styled golden or a multi-run document golden
    cannot be expressed yet.
12. **The pure layer is ready for a styled caller.** `CachingMetrics` keys both caches by
    style (`metrics.rs:691-696`, `875-905`) and `FallbackMetrics::shape_styled` forwards
    style per family segment (`fallback.rs:394-423`); layout is the only missing caller.

---

## 1. Threading `ShapeStyle` into layout

### 1.1 Where the style comes from

One composition rule, in `kern-layout` (it already depends on `kern-core`):

```rust
// In metrics.rs next to ShapeStyle, unit-testable without layout.
pub fn shape_style(block: BlockKind, styles: StyleSet) -> ShapeStyle
```

- **Inline styles** (`StyleSet`): `STRONG -> bold`, `EMPHASIS -> italic`,
  `CODE -> monospace`, `LINK | AUTOLINK -> underline` (Option: underline is paint unless
  a backend measures it; keeping it in the key is harmless), `MARKER` and
  `STRIKETHROUGH -> nothing` (paint only).
- **Block base** (`BlockKind`): `AtxHeading`/`SetextHeading -> bold`, `FencedCode`/
  `IndentedCode -> monospace`. Table header emphasis is **Open** - decoration does not
  distinguish a header row today.
- Compose with a new `ShapeStyle::union` (or a `|` impl).

The block base must reach both layout entry points: `LineBuilder` (`layout.rs:265-275`
gets `block_kind` in addition to `block: usize`) and the engine's `BlockSlot` (it builds
from the index too). Inline-only threading would leave every heading measured regular.

### 1.2 `push_text_atoms` and its call sites

```rust
fn push_text_atoms<M: TextMetrics>(
    atoms: &mut Vec<Atom>,
    text: &str,
    source_start: usize,
    display_start: usize,
    style: ShapeStyle,   // new
    metrics: &M,
)
```

- `let shaped = metrics.shape_styled(text, style);` (the one-line change that makes the
  whole pipeline style-aware).
- Fallback and tab split use `advance_styled(ch, style)`.
- `text_advance` keeps its signature and delegates to a new
  `text_advance_styled(metrics, text, start_x, style)` with `REGULAR`; the IME overlay
  stays regular (it is provisional text, not Markdown).
- `display_line_atoms`: `DisplayKind::Text { styles } => push_text_atoms(..., shape_style(block_kind, *styles), ...)`.
- `TabbedMetrics` gains `advance_styled`/`shape_styled` forwards (fact 10).

Nothing else moves: wrapping and hit testing consume atom advances, and the stop cache is
derived from atoms.

### 1.3 What stays styleless (deliberately)

- `break_opportunities`: line breaking is a text property. If DWrite's
  `canWrapLineAfter` must drive it, the cleaner long-term move is to fold breaks into
  `ShapedRun` rather than add a style parameter (**Open**, a bigger trait change).
- `tab_advance`: tab stops are a line property from the space advance.
- `widget_advance`: widgets are images, not text.
- Caret stops and selection geometry: they inherit style for free through atoms.

### 1.4 Tests and the A/B gate

- The existing 1008-pair A/B in `kern-layout/tests/styled_seam.rs` stays the regression
  gate: with default hooks, threaded layout must be bit-identical.
- New `StyledMockMetrics` that *actually varies* by style (e.g. bold = 1.5x): a long bold
  word wraps earlier; caret stops and `offset_at_point` agree with the painted width;
  `CachingMetrics` shows two entries for the same text under two styles.
- A block-base test: an ATX heading's text atoms measure bold even though its `StyleSet`
  is `EMPTY`.
- GDI Option: make `GdiMetrics` style-aware using the four variants' extents (the HFONTs
  already exist, `gdi.rs:245-251`). Host-only and type-checked, but it makes bold
  painting and bold wrapping agree on the first Windows session.

### 1.5 Style-aware vertical metrics

| Option | What it means | Verdict |
|---|---|---|
| A. One vertical metric per layout (today) | Declare "line metrics are the regular face's"; DWrite ascent/descent per face usually differ by <1 px in one family | **Recommend for the next unit** |
| B. `line_height_styled(style)`/`ascent_styled(style)`, `WrappedLine` carries max ascent/descent over its atoms, `LineBox` uses them | Structurally possible (per-line fields exist, the summary sums), but touches empty-line boxes, `BlockSlot`, hit testing and uniform-height tests | **Option**, only after a recorded golden shows a real delta |
| C. Per-run baseline only for painting | Not layout's problem | **Reject** (duplicate of paint) |

Design note: underline never changes metrics (it is drawn), so it must not enter
verticals. The v3 fixture should carry per-style `line_height`/`ascent` *now* so B can be
decided with evidence instead of taste.

---

## 2. The DWrite COM adapter

### 2.1 Placement and dependency

| Option | Scope | Verdict |
|---|---|---|
| A. `kern-shell/src/dwrite.rs` next to `win32.rs`/`gdi.rs`, `windows` crate target-gated in kern-shell | one host file, minimal churn | **Recommend** |
| B. New `kern-dwrite` crate depending on kern-layout, empty on non-Windows | cleaner boundary, more workspace churn | **Option** - split later if the file outgrows the host |
| C. Hand-rolled COM over `windows-sys` vtables | no new dependency, hundreds of lines of unsafe boilerplate, unverifiable here | **Reject** |
| D. Keep GDI monospace | - | **Reject** if shaping is v1 identity: the program's non-negotiable names DirectWrite |

The `windows` crate is the same windows-rs project the program decision names; pin one
version in the workspace and keep its feature list minimal
(`Win32_Graphics_DirectWrite`, `Win32_Foundation`, maybe `Win32_System_Com`). The
dependency policy (`docs/dependencies.md`) should get one line.

### 2.2 Object model and lifetimes

```
DwriteMetrics { inner: Rc<DwriteInner>, }        // Clone shares; ConfigMetrics rebuilds
DwriteInner {
    factory: IDWriteFactory,                     // shared factory
    fallback: IDWriteFontFallback,                // for recording only
    formats: RefCell<HashMap<ShapeStyle, IDWriteTextFormat>>, // built on demand
    family: String, code_family: String,
    font_size_px: f32, dpi: u32,
}
```

- The UI thread's existing COM apartment (clipboard/OLE) is reused; if there is none,
  `CoInitializeEx(COINIT_APARTMENTTHREADED)` once at startup. The adapter never
  `CoUninitialize`s - the host owns the apartment.
- No COM type crosses the `TextMetrics` boundary: the adapter returns plain
  `ShapedRun`/`f32`.
- `with_config` rebuilds the inner on font size/DPI change, clones otherwise; interfaces
  release in reverse order on drop.
- Style is a *call argument* (`shape_styled`), not a metrics instance - the format map is
  keyed by `ShapeStyle`.

### 2.3 Measuring one run (cluster recording)

`shape_styled(text, style)`:

1. `format = formats[style]`: weight bold/normal, italic/normal, UI or code family,
   underline flag, size = `scale_for_dpi(font_size, dpi)` DIPs (fact 8).
2. `factory.CreateTextLayout(wide(text), format, f32::INFINITY, f32::INFINITY)`.
3. `layout.GetClusterMetrics()` -> `DWRITE_CLUSTER_METRICS { width, length,
   canWrapLineAfter, isWhitespace, isNewline, isSoftHyphen, isRightToLeft }`. Cluster
   starts are the cumulative `length` sums (UTF-16), advances are `width`; feed
   `Utf16Cluster::new(offset, width)` into `clusters_from_utf16` (`utf16.rs:207`) - the
   converter already exists for exactly this shape.
4. Total: `layout.GetMetrics().widthIncludingTrailingWhitespace`; record both widths and
   assert the cluster sum agrees within a documented epsilon. The cluster sum is what
   layout consumes.
5. **Never panic in release** (the release exe is `windows_subsystem` with no panic
   hook - 034's fact 9). On a converter error or a bad HRESULT: `debug_assert!(false)`,
   return the per-char estimate as a valid run, and record the raw UTF-16 map so the
   session can debug it. `push_text_atoms` already has a contract fallback, but a
   recorded map is the evidence.
6. `break_opportunities`: from the same cluster metrics, `canWrapLineAfter` -> UTF-16
   offset after the cluster -> byte offset; `isWhitespace` as a cross-check.
7. Tabs are layout's business (they are split before shaping); `advance('\t') = 0`.

To verify in the session: DWrite documents cluster metrics in logical order. If a bidi
run reports visual order, `clusters_from_utf16` returns `RtlUnsupported` - which is
exactly the evidence that settles 035's open question 2 (bidi level parameter vs text
heuristic).

### 2.4 Families and fallback

- **Runtime: do not wrap DWrite in `FallbackMetrics`.** `CreateTextLayout` already
  applies the system fallback chain; composing the two would double-apply fallback.
  `FallbackMetrics` stays the deterministic oracle it says it is (`fallback.rs:1-13`).
- **Recording**: `IDWriteFontFallback::MapCharacters` over the text gives
  `(family, mapped_length)` segments - the same chain layout uses. For ground truth,
  implement a no-op `IDWriteTextRenderer` and read `DrawGlyphRun`'s `fontFace` per run
  (family name via `GetFamilyNames`) with the run's `textPosition`/`textLength`. If the
  two views disagree, record both - that disagreement is a finding about the fallback
  chain, not a test to paper over.
- The recorded families should be checked against `FamilyTable::default()` on Linux; a
  mismatch updates the oracle table, never the other way round.

### 2.5 Vertical metrics, space advance, DPI

- `line_height` = ascent + descent + lineGap from `layout.GetMetrics()`; `ascent` =
  ascent, documented (leading split).
- `space_advance` = shape `" "` regular width (only a fallback: `TabbedMetrics` uses the
  config tab width).
- Do **not** scale the output by DPI *and* the font size - pick scaling the font size,
  matching GDI.
- `fingerprint`: fold family names, size, DPI, fallback-table identity and a DWrite
  version if exposed; otherwise return `None` (safe, just re-measures).

### 2.6 What Linux can and cannot prove

- **Can**: type-check the file for `x86_64-pc-windows-gnu`, the UTF-16 conversion, the
  style->format key, the error/fallback policy through a fake backend, and the fixture
  pipeline (section 3.5).
- **Cannot**: real cluster maps, real advances, fallback behavior, COM lifetimes,
  HRESULT paths. Not "done" until a Windows session records.

---

## 3. Goldens: capture on Windows, replay on Linux

### 3.1 What the v2 schema cannot say

- no style (one run, regular);
- one run per fixture - a document is many runs, and `ReplayMetrics::covers` matches by
  text, so the same text under bold and regular collides;
- no font metadata (family, size, DPI) and no `source: recorded | synthetic`;
- one vertical pair - per-style verticals are unrepresentable;
- no place to keep the raw cluster map when conversion fails - the very evidence the
  session needs.

### 3.2 A v3 sketch

```json
{
  "version": 3,
  "format": "kern-metrics-replay",
  "source": "recorded",
  "font": { "family": "Segoe UI", "code_family": "Consolas", "size_px": 16.0, "dpi": 96 },
  "runs": [
    {
      "style": { "bold": true, "italic": false, "underline": false, "monospace": false },
      "text": "AV fi e\u0301",
      "clusters_utf16": [0, 1, 2, 4],
      "advances": [7.5, 7.5, 4.0, 8.0],
      "run_advance": 27.0,
      "fallback_families": ["latin", "latin", "latin", "latin"],
      "breaks": [2],
      "line_height": 19.0, "ascent": 14.0, "space_advance": 4.0
    }
  ],
  "raw_on_error": null
}
```

- Replay keys by `(style, text)`, not text: `ReplayMetrics` must override
  `shape_styled`, and `shape` must delegate to regular - the trait doc already asks
  backends to do exactly that (`metrics.rs:227-242`).
- Additive: keep v1/v2 parsing, `deny_unknown_fields` catches a mixed document.
- The array preserves recording order and duplicates; a map keyed by style+text would
  lose both.

### 3.3 The capture corpus

Small and adversarial, one fixture per style x script class:

- kerning `AV`, ligatures `fi`, `ffl`;
- combining `e\u0301`, `a\u0308\u0301`;
- ZWJ emoji `👩‍💻`, flag `🇰🇷`, astral CJK `𠀀`;
- CJK `中あ한`, fullwidth `Ａ`;
- RTL Hebrew `אב`, Arabic `اب`, mixed `abc אב`;
- tab `a\tb` (layout owns it, but record the raw run as evidence);
- trailing space `ab `, NBSP;
- empty string (must be a no-op run);
- a long ASCII sentence (cross-cluster kerning);
- for each of regular, bold, italic, bold+italic, code.

That is roughly 50 runs - one small JSON that settles kerning, clustering, fallback and
RTL questions at once.

### 3.4 The document-level golden

The strongest end-to-end evidence: one small Markdown document covering heading,
emphasis, strong, code span, code block, list, quote, table, link, image widget, CJK,
emoji, RTL and a long wrapping line. On Windows, record every shaped run through the
recorder *and* the layout summary (line count; per line source/display ranges, width,
height, baseline; caret stop x). On Linux, replay with `ReplayMetrics` and compare the
summary bit for bit. That proves core -> display map -> atoms -> wrap -> hit test agree
across hosts, not just one run. Keep the summary in the same JSON (`layout` section):
one file, one golden. Widget advance needs a fixture field (or keep widgets out until
images are real - Option).

### 3.5 Make the recorder Linux-testable

`RecordingMetrics<M>` in `kern-layout` under `testkit`: a `TextMetrics` decorator that
records `(style, text) -> shaped run, breaks, families` and serializes v3. With
`MockMetrics`/`ShapedMockMetrics` it produces synthetic fixtures on Linux; the Windows
session swaps the inner metrics for `DwriteMetrics` and records the same corpus. Then
"record on Windows" is one command and the schema/pipeline is already proven. This is
probably the highest-value pure piece left in the DWrite track.

---

## 4. The remaining v1 items

| Item | State today | Call |
|---|---|---|
| Overlay mouse rows (quick open, outline, palette) | missing; keyboard-only | **Recommend** - see 034's design: click selects, release accepts, click-away cancels, wheel moves clamped; hit test through the same `window_start` as the painter |
| New document | missing - no `Event::New`, no `Discard::New`, no Ctrl+N | **Recommend** - refactor `open_decoded` into `install_document(path: Option<PathBuf>, ...)` so New and Open share one install path; decide New-during-pending-save (queue vs refuse) with tests |
| Custom palette editor | no producer; `ThemeChoice::Custom` paints light | **Declare for v1** ("built-in themes only") and either hide Custom from the cycle or document it. Do not persist colors without an editor |
| Images / math / Mermaid | placeholders | **Declare for v1**. Write the policy down: image widgets show alt; math and Mermaid stay their source text (honest, no renderer). Revisit images only after the bring-up session, when painting and widget layout can be observed |
| Bring-up session | never observed on a host | **The v1 gate.** 034's packet is the checklist; add the DWrite recording corpus (3.3) and the release-build panic hook to its to-do list |

---

## 5. Next unit: style threading, COM adapter, or bring-up readiness?

Among these three (no host this cycle):

1. **Style threading** - cheap, completes the seam 035 opened, makes every later DWrite
   golden meaningful, and fixes a real wrapper gap (`TabbedMetrics`). Low risk because
   the defaults preserve output and the 1008-pair A/B is already the gate.
2. **COM adapter** - not yet. Writing it now produces unverifiable unsafe code whose
   input contract (cluster order, RTL, trailing clusters, fallback families) is still
   guesswork. Its design is section 2; its implementation belongs after the session has
   recorded the corpus, or at least after 3.5 exists.
3. **Bring-up readiness** - only when a session date exists. The panic hook is ten
   minutes and can ride any unit; latency Paint/Present phases plus the CSV reader are
   worth doing in the session-prep unit, not now.

**Recommendation: style threading now; the COM adapter after recorded goldens; bring-up
prep when a host is scheduled.**

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance of
subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Overlay mouse rows** | 3 | 1 | 0.5 | 2.0 | Most visible host-free gap; 034 designed it |
| 2 | **Styled layout + replay v3 + recorder** (sections 1 + 3.5) | 3 | 1.5 | 0.5 | 1.5 | Completes 035's purpose; unblocks styled goldens |
| 3 | **New document** | 2.5 | 1 | 0.5 | 1.67 | Small real lifecycle gap |
| 4 | **Bring-up prep** (latency phases, CSV reader, panic hook) | 2 | 1 | 0.5 | 1.33 | Rises to #1 if a session is scheduled |
| 5 | **Custom palette producer** | 1 | 0.5 | 0.25 | 1.33 | Only with an editor; else declare |
| 6 | **DWrite COM adapter** (type-checked only) | 3 | 3 | 2.5 | 0.55 | Better after recorded goldens |
| 7 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs paint + host |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | **#1 whenever a host exists** |

The two I would pick now:

1. **Overlay mouse rows** - finishes all three pickers in one shared, testable unit and
   removes the most likely "this feels unfinished" in the first session.
2. **Styled layout + replay v3 + recorder** - the last pure piece of the DWrite track:
   it threads `ShapeStyle` through `push_text_atoms`, adds the style to the fixture and
   builds the recorder that turns the first session into committed goldens.

Swap rules: a Windows host -> the **bring-up session** replaces both; a session
scheduled soon -> **bring-up prep** replaces #2; shaping declared non-identity -> the
styled layout drops below New document and the COM adapter leaves the table.

---

## 7. Open questions

1. Does a heading's block-level emphasis belong in `ShapeStyle`, or should layout consume
   only inline styles and leave block emphasis to paint? (Metrics correctness says
   include it; it is a visible width change once a proportional font lands.)
2. Underline: metrics or paint only? DWrite draws it; keep it in the cache key but out of
   verticals unless a backend proves otherwise.
3. Should `break_opportunities` grow a style, or should breaks move into `ShapedRun`?
   DWrite's `canWrapLineAfter` comes with the shaped run either way.
4. Is v3 the right shape, or a separate `kern-dwrite-record` schema with its own format
   tag? Two document shapes (layout v1, UTF-16 v2) are already confusing - a third should
   be explicit about what it is.
5. `windows` crate vs `windows-sys` for the adapter: an extra dependency tree for COM
   ergonomics - does the dependency policy accept it?
6. Per-style vertical metrics (1.5 B): decide only from a recorded golden.
7. RTL: pass the run's bidi level instead of the text heuristic? The recorded fixture
   answers it empirically.
8. 035 open question 3 (trailing zero-width cluster: fold or error) - the recorded corpus
   should include a case that produces one.
9. Widget advance in the fixture: record it, or keep widgets mock until images are real?
10. Should `GdiMetrics` become style-aware in the same unit as threading, or separately?
    It is the only way the first session sees bold wrapping match bold painting.
