# KU-win-030 refinement ideas - after readable-width insets

Advisory brainstorm for what follows KU-win-030. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

What landed in 030 (per the build report): a symmetric content-column inset in
`kern-layout` (`LineBox.x = inset`, wrap width `width - 2*inset`), an inset as
`LayoutEngine` state (`set_inset`, part of the sync key, width-change path), both
hit-test clamps subtracting `line.x`, `EditorState::set_readable_width` +
`Command::SetReadableWidth` with a derived `inset`, and the shell applying
`config.readable_width` at startup, on document open and on settings changes. The
GDI paint of the inset column at real DPI is still unobserved - there is still no
Windows host in this environment.

This is the follow-up 029's ideas predicted: readable width was its #2 pick and is
now applied. The files touched here (layout/hit/paint) are the ones every later
inset consumer will reuse.

---

## 0. Facts found while reading (they shape every section below)

Paths are relative to `windows/crates/`.

1. **One symmetric inset, in two owners.** `Layout` holds `inset: f32` and
   `LineBox.x = inset` (`kern-layout/src/layout.rs:87-98, 218-227`); `LayoutEngine`
   holds its own `inset` + `inset_dirty` and re-wraps every block when it changes
   (`engine.rs:481-491, 626-638, 1068-1086`). `content_width(width, inset)` is
   `width - 2*inset` clamped at zero, and `inset == 0` returns the width unchanged
   (`layout.rs:132-145`).
2. **The inset policy lives in one pure function.** `centered_inset(width,
   readable)` is `(width - readable)/2` clamped, and `EditorState::refresh_inset`
   is its only caller (`kern-view/src/state.rs:884-893`). A new policy (asymmetric,
   ems) is a change there plus the layout API - not scattered arithmetic.
3. **The readable width is app state, not document state.** `App::with_config`
   applies it and `open_decoded` re-applies it after replacing the document
   (`kern-shell/src/app.rs:710-738, 975-986`). A settings change is
   layout-affecting but explicitly not metric-owned (it never rebuilds metrics).
4. **Chrome stays full width.** `status_rect` and `find_rect` span the client
   (`app.rs:913-936`); the settings sheet centers on the client, not the column.
   That is tested behavior now, not an accident.
5. **`Config` is four settings.** `version, theme, font_size, tab_width,
   readable_width` (`kern-shell/src/config.rs:76-94`) - no recents, no zoom, no
   status toggle, no palette colors. The readable-width presets are
   `[None, 640, 800, 1000]` px (`settings_sheet.rs:40`).
6. **The paint plan has exactly one overlay type.** `PaintPlan { width, height,
   palette, lines, find, status, sheet }` (`paint.rs:287-305`), and `SheetPaint`
   is settings-specific (rows are `SettingsRow`s). There is no generic list
   overlay to reuse for quick open or an outline.
7. **No outline, no quick open, no tabs, no recents, no images.** A grep over the
   crates finds no outline or quick-open code; `App` owns one `EditorState`
   (`app.rs:484-551`); the image widget is a `U+FFFC` placeholder with no payload
   in the plan and no GDI renderer.
8. **The shaping seam is style-blind but shaped.** `TextMetrics::shape(text) ->
   ShapedRun` exists with a default implementation (`kern-layout/src/metrics.rs:
   30-159`), and `GdiMetrics` implements the trait with that default
   (`kern-shell/src/gdi.rs:288-349`). `PlatformMetrics` is
   `TabbedMetrics<CachingMetrics<GdiMetrics>>` on Windows, `MockMetrics`
   elsewhere (`kern-shell/src/lib.rs:60-70`). `shape` receives no style, although
   the display map's `Text` entries carry a `StyleSet`.
9. **The plan carries no shaped clusters.** `TextRun` is `{x, width, text,
   style}` (`paint.rs:137-150`), so a shaping painter would have to re-shape and
   could disagree with layout.
10. **The benchmark harness is core-only.** `kern-bench` depends on `kern-core`
    (and ropey/serde/sha2); `windows/benchmarks/` does not exist. There are no
    shell rows, so no measured number for the readable-width paths yet.
11. **`BRING-UP.md` is stale.** It still lists "No settings UI, theme/dark mode,
    outline, or tabs" as known gaps and cites a `KERN_LATENCY_LOG` mechanism that
    exists nowhere in code. It also does not mention links, the status line or
    readable width.
12. **The navigation primitives for an outline already exist.** `BlockKind::
    AtxHeading(u8)` / `SetextHeading(u8)` are in the block index
    (`kern-core/src/block_index.rs:48-49`), and `EditorState` has `set_caret` /
    `set_selection` plus `Command::ScrollTo` (`kern-view/src/state.rs:560-600`,
    `command.rs:142-146`). An outline jump needs no new view command.

## 0.1 What must not regress

- **Inset 0 is the pre-inset layout exactly.** The A/B oracle
  (`wrap_equivalence.rs` + `wrap_defaults.txt`) and the paint-plan goldens are the
  proof; every inset extension below must keep that exactness at zero.
- **One geometry walk.** Paint, hit testing and caret stops read the same
  `line.x` and the same metrics. A margin handled anywhere else is a bug.
- **The engine key includes the inset.** A stale slot after an inset change is a
  wrong-placement class of bug, not a perf issue.
- **Chrome is not the column.** Status/find/sheet stay full width until a
  product decision says otherwise.
- **The settings file stays backward-compatible.** A new field must normalize to
  today's behavior, and a version bump must keep older builds read-only rather
  than misreading it.
- **No claim without a run.** The inset column under GDI at real DPI stays
  "type-checked" until a Windows session observes it.

---

## 1. Readable-width follow-ups

### 1.1 Pixels vs ems (Option, decide before zoom)

Today `readable_width` is pixels: the sheet labels it `px`, the presets are px,
and a font-size change re-wraps the same column at a different character count. A
"readable measure" is really a character count (~65-75 chars), so the unit is
arguably wrong - but it is shipped, persisted and documented.

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Keep px | Predictable, no migration | zero | **Recommend for v1** |
| B. Add em/ch presets in the sheet, store px | The sheet converts with the current font/space advance; config unchanged | small, shell-only | **Recommend when font-size UX lands** |
| C. `ReadableWidth { unit, value }` in config | True unit semantics | schema/migration + every consumer | **Option**, only if zoom ships |
| D. Reinterpret the existing field as em | Silent semantic change for existing files | one line, wrong | **Reject** |

B is the cheap compromise: the persisted value stays pixels, so no migration and
no old-file misread, while the UI can offer "70 chars" as a preset. C is the
honest model but needs a config version bump; note that a newer-version file is
already loaded read-only, so the migration is safe if it is done deliberately.
`centered_inset` takes pixels either way - the conversion belongs in the shell,
not the layout.

### 1.2 Asymmetric insets for an outline sidebar (Option, not before the sidebar)

The current model is one symmetric number. A persistent outline sidebar consumes
width on one side, and the text column should center in what remains:

```
left  = sidebar_width + max(0, (width - sidebar_width - readable) / 2)
right =                    max(0, (width - sidebar_width - readable) / 2)
```

The report already names this as the limitation of the shipped model. The
extension is mechanical but touches the engine key and every `content_width`
call:

```rust
pub struct Insets { pub left: f32, pub right: f32 }
pub fn content_width(width: f32, insets: Insets) -> f32; // width - left - right, clamped
// LineBox.x = insets.left
```

Recommendations:

- **Do not build it yet.** The next navigation features (quick open, outline)
  are overlays: they draw over the editor and change no layout. A persistent
  sidebar is a later product decision, and the overlay path gets the same user
  value without the inset churn.
- When it is built, keep the symmetric constructor exact: `Insets { left: i,
  right: i }` with `i == 0` must hit the same code path (the A/B oracle stays
  green).
- The engine key becomes the struct; `set_inset` becomes `set_insets` with a
  dirty flag if either side changes.
- Decide then whether the sidebar scrolls with the document or is fixed - that
  decides whether its width is part of the layout or of the viewport.

### 1.3 Per-document override (Reject for v1; session toggle is the cheap version)

There is no per-document config today, and `open_decoded` re-applies the app
setting after the new state exists, so an override would have to be read before
that call and applied after it.

| Option | Idea | Verdict |
|---|---|---|
| A. Frontmatter (`readable_width: 700`) | Per-file, travels with the doc | **Reject for v1**: document metadata is a product decision, and it makes the setting part of the document model |
| B. Per-extension / per-directory rule | Notes vs code | **Option**, later |
| C. Session-only override (a keybinding steps the column) | Try wider/narrower without saving | **Option**, cheap: it is `set_readable_width` without the config write |
| D. Keep it app-level | Today | **Recommend** |

### 1.4 Chrome relative to the column (Recommend keep full width)

Status and find strips stay full width. Reasons to keep it:

- The status row is the only place a refused link explains itself; narrowing it
  to the column steals space from exactly the items that need it.
- The find strip is an input surface; wide fields are more usable than column
  width.
- The settings sheet is modal chrome centered on the client - it should stay
  centered on the window, not on the text column.

The one defensible variant is aligning the find strip's left edge with the column
when it is open, purely for visual coherence. That is a bring-up judgment (look at
it on a real screen), not something to decide from tests. **Option**, revisit
after the first Windows session.

### 1.5 Zoom (Option; do not add a second scale)

There is no zoom today: `font_size` is the only scale knob, applied through the
metrics seam. DPI change (`Event::DpiChanged`) is a different thing - a physical
scale the host reports.

- **Recommend**: implement zoom, if wanted, as font-size stepping (Ctrl+= /
  Ctrl+- / Ctrl+0), reusing `ConfigMetrics::with_config` and `set_metrics`. No
  new state, no painter transform.
- **Reject** a painter-level zoom transform: it would break the one-geometry-walk
  invariant (hit testing would need the inverse transform, and stops/paint would
  disagree).
- If zoom ships, the em/ch question (1.1) matters more: a pixel column at 200%
  zoom holds half the characters.
- Note the caret must survive a zoom exactly as it survives a font change today
  (`set_metrics` preserves it) - that path already has tests.

### 1.6 Small follow-ups worth folding into a later polish unit

- **Measure the inset toggle cost.** `set_inset` re-wraps every block. On the
  3.8 MB fixture that is a full rewrap (maps reused). If it is slow enough to
  notice, debounce the sheet's step key - the same question as font stepping.
- **A non-zero-inset paint golden.** The report lists the insets suites but the
  paint-plan goldens are still inset-0 only. One golden with a column and one
  with a margin click would pin the paint side as strongly as the layout side.
- **Empty-document composition at the inset** is tested; add a golden for the
  synthetic caret line at the inset so a future change to `line 0` cannot drift.
- **Scrollbar:** the native scrollbar is non-client, so nothing to do. Keep it
  documented in the inset API so nobody "fixes" it later.

---

## 2. The next v1 feature by value

Candidates from the brief: quick open (Ctrl+P) with a generic list overlay,
outline sidebar, tabs, images. Scores 1-5 (value: product value; effort: cost,
5 = most; risk: chance of subtle bugs or rework). "Headless" = buildable and
fully testable on this host.

| Feature | Value | Effort | Risk | Headless part | Host-only part | Call |
|---|---:|---:|---:|---|---|---|
| Quick open + list overlay (+ recents) | 4 | 2 | 1 | filter, selection, overlay plan, recents config, open through the dirty guard | none (open/save dialogs already exist) | **Recommend** |
| Outline overlay | 3 | 1 after the overlay | 0.5 | headings from the block index, jump via `set_caret` + `ScrollTo` | none | **Recommend right after** |
| Tabs / multi-document | 4 | 4.5 | 3 | session model only | tab strip paint, per-window state | **Open**: product decision first |
| Images (local) | 3 | 3.5 | 2 | decode/size only | draw | **Option** after a D2D renderer |

- **Quick open (Recommend).** The daily-value feature and the one that forces the
  overlay abstraction. Prerequisites in the same unit:
  - `Config.recent_files: Vec<PathBuf>` (MRU, capped ~20, deduped, serde default
    so old files load; updated on open and save-as).
  - A generic `ListOverlay` in `paint.rs` instead of a second bespoke sheet:

    ```rust
    pub struct ListOverlay {
        pub rect: Rect,
        pub query: String,
        pub rows: Vec<ListRowPaint>,
        pub selected: Option<usize>,
        pub footer: String,
    }
    pub struct ListRowPaint {
        pub label: String,          // file name
        pub detail: Option<String>, // directory
        pub selected: bool,
        pub y: f32,
        pub height: f32,
    }
    ```

  - One modal slot in `App` (an `Overlay` enum or a single `list` field checked by
    the same routing as `sheet_captures`) so the sheet and quick open can never
    both own the keyboard.
  - Fuzzy subsequence filter, basename matches ranked first, empty query shows
    recents, missing files filtered once when the overlay opens (not per
    keystroke - that is I/O in the filter).
  - Open through the existing `Event::Open` path so the dirty guard, discard
    prompt and title all keep working; opening the already-open file is a no-op.
  - Tests: ranking order, selection wrap, recents MRU/dedupe/cap, missing-file
    drop, dirty-guard interaction, overlay paint golden, Escape restores focus.

- **Outline (Recommend right after).** Headings are a pure read of the block
  index; as a second `ListOverlay` page it is cheap, and it pays off twice (a
  later `#heading` link anchor reuses the list). Jump = `set_caret` at the
  heading's source start + `ScrollTo` the line's y. Level shown as detail
  (`H2`), indentation optional. A true sidebar is later (and is what would need
  asymmetric insets, 1.2).

- **Tabs (Open, product).** `App` owns one document, one find bar, one sheet.
  Multi-document means per-document undo/find/scroll/path and a session model - a
  large refactor that touches everything. One document per window is a
  defensible v1; do not start before the product says tabs are in v1. (Note the
  cheap middle ground: one process, many windows - each window is an `App` - if
  the host supports it.)

- **Images (Option).** The widget placeholder exists but the plan has no image
  payload and GDI has no renderer, so the payoff is host-only. Decode/size can be
  done headlessly (a small PNG/BMP header parser before adding a dependency),
  but a half-rendered image is worse than the placeholder. Defer until the D2D
  path.

---

## 3. DirectWrite backend

### 3.1 The binding decision (Recommend the `windows` crate)

The 029 spike measured `windows = 0.61.3` with only DWrite + Foundation at ~4.2 s
cold `cargo check --target x86_64-pc-windows-gnu` in a fresh target dir, ~0.06 s
warm, ~2.7 s more with D2D/DXGI/WindowsAndMessaging. The workspace already builds
syn/quote for serde_derive, so the marginal cost is seconds. Hand-rolled COM
vtables over `dwrite.dll` would be ~6+ interfaces written blind on a platform we
cannot run - **Reject**.

Two things to record, not to block on: `kern-shell` would link two binding
families (`windows-sys` for the host, `windows` for DWrite), and the version must
be pinned in the workspace lock and revisited deliberately.

### 3.2 The pure shaper half (Recommend, fully testable here)

Put everything decidable on Linux in `kern-layout`, behind defaulted trait hooks,
with the DWrite adapter as one implementation:

```rust
// kern-layout, pure:
pub fn clusters_from_utf16(
    text: &str,
    clusters: &[(Range<usize>, f32)], // UTF-16 unit ranges + advances, as DWrite reports
    total: f32,
) -> ShapedRun;
```

- Map UTF-16 unit ranges to UTF-8 byte ranges with one char pass (surrogate
  pairs, astral chars, combining marks).
- Normalize: snap boundaries to char boundaries (a cluster that splits a code
  point extends to the code point's end), merge gaps, drop empties, keep order.
- Validate with `ShapedRun::is_valid_for`; on invalid input fall back to the
  default shape in release and assert in debug - exactly the trait contract.
- Replay recorded DWrite cluster data through the existing 025 replay path:
  emoji ZWJ, combining marks, `fi` ligature, kerning pair, CJK fallback, missing
  glyph, and one RTL run.
- **Bidi is a declared limitation for v1.** DWrite reorders RTL visually while
  the display map is logical. The first shaper is LTR-only; test that RTL input
  is shaped logically or rejected, never silently reordered. Full bidi is its
  own unit.

### 3.3 The style seam (Recommend before the adapter)

`shape(text)` cannot see bold/italic/code, so a DWrite backend would measure
every run with one format while the painter draws bold with another font.

```rust
pub enum FontStyle { Regular, Bold, Italic, BoldItalic, Code } // layout-owned
fn shape_styled(&self, text: &str, style: FontStyle) -> ShapedRun { // defaulted
    let _ = style;
    self.shape(text)
}
```

`display_line_atoms` already has the entry's `StyleSet` when it pushes text atoms,
so it can pass the derived style with no new plumbing. Tests: a mock whose
`shape_styled` differs per style proves wrapping and atom advances consume it;
the default must reproduce `shape` exactly (A/B).

### 3.4 The adapter (two shapes; pick the smaller first)

| Adapter | Interfaces | Gives | Verdict |
|---|---|---|---|
| `IDWriteTextLayout` + cluster metrics | factory, format, layout, font metrics | per-cluster UTF-16 length + advance (`GetClusterMetrics`), line metrics, fallback, bidi | **Recommend first** |
| `IDWriteTextLayout` + `IDWriteTextRenderer` | above + one callback | glyph runs for painting | **Recommend for paint**, same layout |
| `IDWriteTextAnalyzer` + analysis source/sink + `GetGlyphs`/`GetGlyphPlacements` | 2 callbacks + explicit glyph calls | full per-glyph control | Option after the first cut |

The metrics half is smaller than it looks: `GetClusterMetrics` already returns
`DWRITE_CLUSTER_METRICS { width, length (UTF-16), canWrap, isWhitespace, ... }`,
which is exactly `ShapedRun` after `clusters_from_utf16`. `canWrap` is also a
better `break_opportunities` than the whitespace default. `line_height`/`ascent`
come from the format and font metrics at the DPI-scaled size; `fingerprint` is a
hash of family + size + style + DPI.

### 3.5 Shaped painting: one source of truth (Recommend design now)

| Option | Idea | Verdict |
|---|---|---|
| A. Painter re-shapes with its own settings | `TextOut`-style remeasure | **Reject**: two sources of truth |
| B. Plan carries shaped clusters | `TextRun.clusters: Option<Vec<ClusterPaint>>` (byte range + advance) | **Recommend when a shaped golden needs it**; backend-neutral, no glyph ids |
| C. Painter shares the layout's metrics/format/cache | pass the same `DwriteMetrics` to the painter | **Recommend first**: deterministic by construction, no plan change |

The plan must never carry glyph ids (font-specific). C plus a recording-painter
assertion `sum(cluster.advance) == run.width` proves paint and layout agree;
`CachingMetrics` already keys by run text, so C is cheap. B is the durable
artifact once shaped goldens exist.

### 3.6 What Linux can validate

The UTF-16↔UTF-8 map, cluster normalization, advance merging, fixture replay,
styled mock differentials, fallback range tables, and golden paint plans. It
cannot validate real glyph runs, baselines, antialiasing, font availability,
hinting, bidi reorder, or performance. Those stay bring-up claims.

### 3.7 Order I would defend

Style seam + `clusters_from_utf16` + replay fixtures (all here) → shaped plan
field if goldens need it → first DWrite adapter (layout/cluster path) after the
first bring-up → renderer for paint → analyzer path only if needed. Do not write
the COM backend before a Windows session can observe it.

---

## 4. Benchmark packet and the first Windows bring-up

### 4.1 What is missing

- Shell rows in `kern-bench` (it depends only on `kern-core` today).
- `windows/benchmarks/` packet directory and claim rules.
- `KERN_LATENCY_LOG` in the host: documented, absent from code.
- A current `BRING-UP.md` (fact 11).
- The `cli_contract` timing flake (pre-existing backlog).

### 4.2 Shell rows to add now (all headless)

`kern-bench` can depend on `kern-shell` without a cycle; on Linux
`PlatformMetrics` is the mock, so rows are honest for the state machine and the
plan, not for GDI.

| Row | What it answers |
|---|---|
| `app_open_ms` | open a fixture + first layout |
| `keystroke_to_plan_ms` p50/p95 | handle one text event + build the plan |
| `paint_plan_ms` | plan only |
| `readable_toggle_relayout_ms` | **new in 030**: the full rewrap cost of an inset change on the 3.8 MB fixture - decides whether the sheet needs debouncing |
| `resize_recenter_ms` | **new in 030**: width change re-derives the inset |
| `status_info_ms` | status derivation |
| `link_at_ms` | hover resolution in a link |
| `find_query_ms`, `replace_all_ms` | find/replace regressions |
| `settings_open_ms`, `settings_step_palette_ms` | sheet cost |
| `font_change_relayout_ms` | the 028 debounce question over the 3.8 MB fixture |
| `sheet_paint_ms` | plan with the sheet open |

Host rows (latency log): paint, GDI text, open/save dialogs, `ShellExecuteW`,
config save.

### 4.3 `KERN_LATENCY_LOG`

Opt-in env var naming a CSV path. One small module records `ts,event,kind,ms`
around message handling and paint with `Instant`, appends one line, flushes per
line, and never logs text or paths. The formatting and file lifecycle are pure
and testable here; the timing call sites are Windows-only. Fix `BRING-UP.md` if
the design differs from what it documents.

### 4.4 `BRING-UP.md` refresh (part of the packet)

It is stale in four ways now: no settings UI/theme (028), no links or status line
(029), readable width still described as a no-op (030 changed it), and a latency
mechanism that does not exist. Rewrite it before the next host session so the
checklist the session uses is the checklist the code supports.

### 4.5 First bring-up session: what to validate after 030

1. Build + full tests (MSVC), launch `stress-test.md`, screenshot.
2. **Readable width:** off / 640 / 800 / 1000 on a wide window; every line starts
   at the same inset; wrapping matches the column; caret and selection follow;
   margin clicks clamp to line start/end; resize recenters; settings change keeps
   the caret; 100/150/200% DPI; a narrow window (column does not fit → full
   width); IME composition at the inset; find hits and the composition underline
   at the right x.
3. **Status line:** every field after move/edit/save/open/encoding change/CRLF;
   long path elision; theme switch; find strip + status together (viewport
   math); a huge selection.
4. **Links:** Ctrl+click http/https/mailto; hand cursor; plain click places the
   caret; `file:`/`javascript:` refusal message and its clearing; image-link
   edges; a click on the status row (observe the known leak); hand cursor under
   the open settings sheet (observe).
5. **Settings sheet:** all rows; font-step latency against the new bench row;
   readable-width step latency (4.2).
6. **IME** near the bottom of the viewport with the status row present.
7. File matrix, packaging, smoke script (unchanged).
8. **DWrite spike on MSVC:** `cargo check --timings` with the pinned `windows`
   features; record the number next to the Linux one.
9. **GDI probe:** `GetCharacterPlacementW` on CJK/emoji/kerning pairs to decide
   whether GDI shaping is worth a fallback path.
10. Run the latency log on open/typing/scrolling and archive the report.
11. Write `claims.md`: every host claim gets a screenshot or a command.

### 4.6 What must not be claimed from the plan

GDI inset painting at real DPI, GDI status painting, the hand cursor,
`ShellExecuteW`, dark OS chrome, DWrite, IME ordering, or readable-width behavior
on a real screen. Keep that list current in every unit's report.

---

## 5. What is left before v1-complete, and what to declare a limitation

| Item | State | Call |
|---|---|---|
| Core editing (layout/view/shell/hit/undo) | done, headless-tested | v1 gate: keep green |
| File lifecycle (encodings, atomic save, dirty) | done | v1 gate |
| Find/replace | done | v1 gate |
| Settings/theme | done, but a custom palette is not persisted | small fix, then v1 |
| Links + status line | done, host unverified | v1 gate after bring-up |
| Readable width | done, host unverified | v1 gate after bring-up |
| IME/DPI | headless state machine done | host-verify, then v1 |
| **Running on Windows at all** | **never run** | **the single biggest v1 gap** |
| DirectWrite shaping | not done (GDI default shape) | v1 gate if the product insists on native shaping; otherwise a limitation for the first release |
| R1b plan chrome (code bg, quote bars, table rules, task boxes, strikethrough) | partial; strikethrough is not painted | v1 polish (headless plan + goldens) |
| Images | placeholder only | **limitation** until D2D |
| Math / Mermaid | none | **limitation** (declare in docs/UI) |
| Tabs / multi-document | one document per window | **limitation** for v1 |
| Outline / sidebar / quick open | none | **later** (not v1) |
| Per-document readable width, ems, zoom | none | **limitation** (app-level px setting) |
| Bidi / RTL editing | logical order only | **limitation** |
| Accessibility (UIA) | none | **limitation** |
| Installer / code signing | portable zip only | **limitation** |
| Custom palette persistence | in-memory only | small fix |
| `cli_contract` timing flake | pre-existing | backlog |

The honest v1-complete definition: a Windows build that opens, edits, saves,
find/replaces, applies settings (including readable width) with real metrics,
and shapes text with DirectWrite - everything else declared. Without a Windows
host the program cannot cross that line no matter how many headless units land;
the DWrite adapter is the other host-gated half.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Config follow-ups** (custom palette persist) | 2.5 | 0.5 | 0.25 | 3.33 | Tiny; closes a real data-loss gap |
| 2 | **Quick open + list overlay + recents** | 4 | 2 | 1 | 1.33 | Next product feature; overlay reused by the outline |
| 3 | **Bring-up readiness packet** (shell rows, latency log, BRING-UP, claims) | 4 | 2 | 1 | 1.33 | Multiplier for every host claim; payoff at bring-up |
| 4 | **Outline overlay** | 3 | 1 | 0.5 | 2.0 | Almost free after quick open |
| 5 | **DWrite pure half** (style seam, UTF-16 clusters, replay, fallback table) | 3.5 | 2.5 | 1 | 1.0 | De-risks the adapter; no visible change yet |
| 6 | **R1b plan chrome** | 3 | 3 | 1 | 0.75 | Most visible WYSIWYG gap; headless plan |
| 7 | **Readable-width follow-ups** (non-zero golden, em presets, chrome alignment) | 1.5 | 1.5 | 0.5 | 0.75 | Wait for the sidebar/zoom decisions |
| 8 | **Tabs / multi-document** | 4 | 4.5 | 3 | 0.53 | Product decision first |
| 9 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a renderer |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host exists |

The two I would actually pick:

1. **Quick open + generic list overlay (+ recents).** The highest-value headless
   feature, and the overlay is the reusable piece the outline wants next. Fold
   the tiny config follow-up (custom palette persistence) into the same unit
   since it touches `Config` anyway.
2. **DWrite pure half** (style seam, `clusters_from_utf16`, replay fixtures,
   fallback table). It is the only DWrite work that can be validated here and it
   must precede the COM adapter; the product's native-shaping claim depends on
   it.

Swap rule: if a Windows host is expected this cycle, replace #2 with the
**bring-up readiness packet** and let the session itself outrank both. If visible
WYSIWYG polish is preferred over shaping prep, **R1b plan chrome** is the
alternative #2.

---

## 7. Open questions

1. Readable width: keep px, offer em/ch presets, or migrate the schema?
2. Do we ever want a persistent sidebar (asymmetric insets), or are overlays
   enough?
3. Per-document readable width: frontmatter, extension rule, session toggle, or
   never?
4. Zoom: font-size stepping only, or a real scale (and does the column scale
   with it)?
5. Should the find strip align with the column? (Bring-up judgment.)
6. Quick open: one generic overlay for sheet + quick open + outline, or keep the
   sheet bespoke and generalize only the list pages?
7. Are tabs in v1? If yes, plan the session model before more per-document
   features.
8. DWrite: does v1 require real shaping, or is GDI monospace acceptable for the
   first Windows release with DWrite as the follow-up?
9. When is the first Windows host session? Every host-gated claim above waits on
   it.
