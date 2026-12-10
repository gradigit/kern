# KU-win-028 refinement ideas - after the settings sheet

Advisory brainstorm for what comes after the settings sheet. Nothing here is
committed scope. Tags: **Recommend** (do this), **Option** (viable, decide
later), **Reject** (do not do this), **Open** (needs evidence or a product
decision).

What landed in 028: `SettingsSheet` (a selected row over the app's live
`Config`), the `SettingsOpen/Close/Move/Adjust/Activate` events, modal key
routing in `App::handle`, the `SheetPaint` overlay in `PaintPlan`, GDI drawing of
the panel, and `VK_OEM_COMMA` in the host. Every change applies immediately
through the 027 path (palette, metrics, config) and emits `SaveConfig` only
after a successful apply. No draft state, no mouse, no theme editor, no
dedicated chrome roles.

## 0. Facts found while reading (they shape every section below)

1. **The runtime settings path is finally reachable.** `Ctrl+,` maps to
   `ShellAction::Settings` (`app.rs:1162`) and the host translates
   `VK_OEM_COMMA` (`win32.rs:1201`). The first Windows session can now exercise
   `SaveConfig`, the brush rebuild, the font rebuild and palette switching -
   none of which could be triggered before 028.
2. **Every step applies and saves immediately.** `adjust_settings`
   (`app.rs:2057-2075`) routes through `apply_settings` (`app.rs:1080-1117`),
   which emits `Effect::SaveConfig` at `app.rs:1115`. Escape only closes
   (`app.rs:2035-2043`); `settings_sheet.rs:11-13` documents "stop changing",
   not cancel. There is no draft and nothing to revert.
3. **A font-size or tab-width step is a full relayout.** `apply_settings`
   calls `set_metrics` (`app.rs:1093-1099`), which re-lays out the document
   through the metrics seam (`metrics.rs:26-37`). The 027 analysis measured
   ~230-250 ms for a full layout build of the 3.8 MB fixture. Key repeat makes
   that per repeat.
4. **`readable_width` is now a user-facing no-op.** The field is persisted and
   validated (`config.rs:87-91`: "Reserved") but `kern-layout` has no
   margin/inset concept (grep for `margin|inset`: no matches). A user can set
   `800 px` in the sheet and see nothing change.
5. **The sheet reuses editor roles.** Panel = `find_bar`, selected row =
   `selection`, text = `text` (`gdi.rs:727-767`). `Role::ALL` is still the 12
   editor roles (`theme.rs:48-61`); there is no panel, border, focus or
   disabled role.
6. **The selected row is nearly invisible in dark mode.** `Palette::DARK`
   has `selection = #264F78` on `find_bar = #252526`: about **1.8:1**
   (computed from the palette constants), below the 3:1 WCAG guideline for UI
   components. The `> ` prefix is the only strong cue. Light mode is strong
   (~8:1 class); high contrast is fine.
7. **Mouse is captured and dropped while the sheet is open.** `sheet_captures`
   includes `Event::Mouse` (`app.rs:2465-2488`), so `handle_mouse` never runs.
   Adding sheet mouse support is additive routing, not a rethink.
8. **Sheet geometry exists only at paint time.** `sheet_paint`
   (`app.rs:2265-2294`) computes the panel and row positions; `SheetRowPaint`
   carries `y`/`height` but no `x`/`width` (`paint.rs:250-266`). Hit testing
   needs one pure layout function shared by paint and input.
9. **Save outcomes never come back to the app.** `Effect::SaveConfig`
   (`app.rs:429`) is handled in the host (`win32.rs:853-904`) with a
   `MessageBoxW` on failure; success is silent. There is no `ConfigSaved` /
   `ConfigSaveFailed` event, unlike the document save lifecycle
   (`Event::Saved` / `Event::SaveFailed`).
10. **`Custom` is unreachable and not persisted.** The theme row skips it
    (`settings_sheet.rs:176-186`), `Config` has no custom colors
    (`config.rs:76-92`), and `Palette::for_choice(Custom)` is `LIGHT`
    (`theme.rs:195-208`) unless the host installs a palette first.
11. **Sheet chrome does not scale like text.** `SHEET_MARGIN`,
    `SHEET_PADDING`, `SHEET_ROW_GAP`, `SHEET_MAX_WIDTH` are fixed pixels
    (`app.rs:489-499`) while the font scales with DPI. At 150-200% the panel
    is cramped relative to its text.
12. **A short window clips the panel.** The panel is content-sized and
    anchored at the top margin when it does not fit (`app.rs:2274-2276`);
    bottom rows simply fall off. There is no scroll.
13. **Link destinations already exist.** `InlineParse.links` is a
    `Vec<LinkInfo>` with a source range and the resolved `LinkTarget`
    (`inline.rs:159-186`), and image widgets carry their destination
    (`decoration.rs:167-176`). `TextRun` carries only a link *style* bit, no
    destination (`paint.rs:137-150`).
14. **Heading structure is already in the block index.**
    `BlockKind::AtxHeading(u8)` / `SetextHeading(u8)` (`block_index.rs:46-49`)
    plus `block_byte_range` (`block_index.rs:218`) make an outline a pure read.
15. **One document per app.** `App` owns a single `EditorState` (`app.rs:437-484`).
    Tabs are a session refactor, not a flag.
16. **GDI measures regular-only and paints per run.** Style variants are
    assumed cell-compatible (`gdi.rs:1-12`), and paint is `TextOutW` per run
    (`gdi.rs:621-656`). The plan carries no shaped clusters, so a DWrite
    painter would otherwise have to re-shape.
17. **The benchmark gaps are unchanged from 027.** No shell rows in
    `kern-bench`, no `windows/benchmarks/` packet, and `BRING-UP.md:68`
    documents a `KERN_LATENCY_LOG` mechanism that exists nowhere in code
    (grep finds it only in that document; `win32.rs` has no `Instant`).
18. **Part of the 027 config hardening already landed.** 028's config now
    strips a UTF-8 BOM, parses per field with fallback, marks newer-version
    files read-only and saves atomically (`config.rs:16-29`, `245-288`).
    Still absent: custom palette persistence, recent files/window placement,
    a migration function, a backup generation and save-on-change.

## 0.1 What must not regress

- **Load never fails**: a missing file is defaults; an unreadable or malformed
  one is defaults plus warnings. Warnings stay data, not errors.
- **Atomic config save**: a failed write leaves the old file byte-identical;
  a newer-version file is never overwritten.
- **Palette totality and contrast**: every painted style resolves to a role,
  every built-in theme keeps its tested text/caret contrast.
- **Renderer neutrality**: `PaintPlan` carries no Win32 types and no palette
  logic in a painter; `kern-view` stays `#![forbid(unsafe_code)]`.
- **Modal safety**: document save/save-as/open keep working while the sheet is
  open; Escape closes the sheet before the find bar.
- **One geometry walk**: paint and hit testing read the same layout data.
- **No claim without a run**: GDI drawing, dark chrome and DWrite stay
  "type-checked" until a Windows session observes them.

---

## 1. Settings follow-ups

### 1.1 Apply and save semantics: keep immediate, coalesce the write, acknowledge it (Recommend)

The sheet's apply model is honest and simple, but the save model is chatty and
blind: one write per step, no confirmation, and a key repeat rewrites the file
dozens of times. `apply_settings` early-returns only when the config equals the
*current* config (`app.rs:1090-1092`), so cycling Light -> Dark -> Light writes
three times even though the final state is the one already on disk.

| Option | Writes | Escape | Complexity | Verdict |
|---|---|---|---|---|
| A. Immediate apply + save per step (today) | one per step | closes | done | keep the apply, fix the save |
| B. Save on close only | one per session | closes | small | loses changes on a crash; needs a close hook |
| C. Immediate apply, coalesced save on idle/close | one per burst | closes | small: a tick event + an ack | **Recommend** |
| D. Draft preview + commit | one | reverts | large: draft model, preview palette, brush rebuild without save | Option, only if C is rejected |
| E. Debounce the expensive apply (font/tab) | one relayout per burst | closes | medium: pending config + tick | **Open** until bring-up measures it |

**Recommend C**, split into three small changes:

1. **Compare against the last saved config, not just the current one.** Keep
   `saved_config: Config` and emit `SaveConfig` only when `config !=
   saved_config`. Toggling back to the saved value writes nothing.
2. **Acknowledge the save.** Add `Event::ConfigSaved` and
   `Event::ConfigSaveFailed(String)`, dispatched by the host after the write
   (the same pattern `ConfirmClose` already uses at `win32.rs:846-849`). The
   app records `config_status` and the sheet footer shows it (§1.6). A failed
   write then leaves the app knowing the file is stale, instead of only the OS
   message box knowing.
3. **Coalesce.** Emit the write on a `SettingsIdle` event posted by the host
   after a short timer (300 ms is plenty), or on sheet close, whichever comes
   first. The host already has a message loop; `SetTimer` is two lines. The
   debounce is a pure state machine and fully headless-testable.

```rust
pub struct App<M> {
    // ...
    config: Config,          // in use (applied)
    saved_config: Config,    // last known on disk
    config_status: ConfigStatus,
}
pub enum ConfigStatus { Clean, Pending, Saved, Failed(String), ReadOnly }
```

Sketch of the flow: `SettingsAdjust` -> apply in memory + `config_status =
Pending`; `SettingsIdle`/`SettingsClose` -> `SaveConfig(config)` if pending;
host writes -> `ConfigSaved` (status `Saved`, `saved_config = config`) or
`ConfigSaveFailed` (status `Failed`). Read-only configs stay `ReadOnly` and
never save, as today.

**Do not debounce the layout yet (Option E).** The relayout cost is real but it
is a layout cost, not a save cost, and it can be measured *headlessly* in
`kern-bench` over the 3.8 MB fixture with `MockMetrics` (the GDI font creation
is small next to the 230 ms layout). Measure `font_change_relayout_ms` first;
only then decide between accepting it, applying font/tab on Enter only, or an
idle-tick apply. A draft for expensive rows is a deliberate break of the "every
change applies" invariant and needs its own test model - do not pay that before
the benchmark says it matters.

Tests: repeated steps produce exactly one `SaveConfig` after the tick; an ack
updates the status; a failed ack shows the failure and keeps `saved_config`
unchanged; cycling back to the saved value emits nothing; read-only never
saves; closing flushes a pending save; a stale ack is ignored.

### 1.2 Dedicated chrome roles: panel, border, focus, disabled (Recommend)

Facts 5-6 make this the visual fix the sheet needs most: in dark mode the
selected row is a 1.8:1 fill away from the panel, and the panel is the same
color as the find bar it may cover. Borrowing editor roles happened to pass the
contrast tests; it does not produce good chrome.

| Role | Used by | Requirement |
|---|---|---|
| `Panel` | sheet/overlay background (distinct from `FindBar`) | text on it >= 4.5:1 |
| `Border` | 1 px outline of panels/strips | >= 3:1 vs panel and background |
| `Focus` | selected row (fill or ring) | >= 3:1 vs panel; text on it >= 4.5:1 |
| `Disabled` | future unavailable rows/values | >= 3:1 vs panel (non-text) |

Mechanics, in the deliberate-change spirit of 027: extend `Role` and `Palette`
(`theme.rs`), give each built-in theme explicit values, add the contrast
assertions for every new pair, and extend `GdiBrushes` (`gdi.rs:420-488`).
Today `GdiBrushes` is a fixed seven-field struct; **Recommend** refactoring it
to be keyed by role (`[HBRUSH; Role::ALL.len()]` or a small `FillRole` enum) so
the next role is one table entry instead of four scattered matches.

Alternative considered: a separate `UiPalette` derived from the editor palette.
It keeps `config.json`'s custom theme small, but it duplicates coherence and
contrast decisions across two palettes. **Reject** for now; revisit if the
custom palette editor makes the role list unwieldy.

Also: no scrim. GDI cannot alpha-composite cleanly; an opaque panel with a
border is the honest choice. The sheet already covers the find strip and
composition (`PaintPlan::sheet` is painted last).

### 1.3 Readable width: make the row true (Recommend, cross-crate)

Fact 4: the sheet now exposes a setting that does nothing. This is the
follow-up with the clearest user-visible payoff and a known shape from the 027
analysis:

- `kern-layout`: add `LayoutInsets { left, right }` (or
  `LayoutEngine::set_insets`), `content_width = (width - left - right).max(0)`,
  and `LineBox.x = insets.left`.
- `kern-layout/src/hit.rs`: `x = (point.x - line.x).clamp(0.0, line.width)` -
  the missing subtraction currently makes clicks land `margin` pixels off.
- `kern-view`: expose `Command::SetInsets` (or fold into the width command) and
  re-sync on resize.
- `kern-shell`: a pure `readable_insets(client_width, readable_width)` used by
  `Event::Resize` **and** `Event::SettingsChanged`. Center the column:
  `left = right = ((width - readable) / 2).max(0)` when readable < width, else
  zero. Fix the empty-document synthetic caret, which hardcodes x=0
  (`app.rs:2216`), and the empty-document composition piece.
- Chrome stays full width: find strip, sheet panel (centered on the client, not
  the column) and the future status line.

Decide the semantics while there: the value is pixels today, so changing the
font size re-wraps differently at the same column width. Keeping px is fine if
documented; storing ems is **Open**.

Tests: inset math (off, wider/narrower window, NaN, window narrower than the
column); wrap width shrinks; `line.x == left`; hit-test round trip at
`line.x + k` equals `k` un-inset; caret/selection/find spans/composition shift
by the margin; empty-document caret; resize re-centers; scrollbar height
unchanged; golden plan.

### 1.4 Custom palette: persist, resolve, edit (persist first)

Not done in 028, still worth doing in this order:

1. **Persist (Recommend, small).** `custom_palette` in the config: a base
   choice plus a role -> `#rrggbb` map (all resolved roles written on save, so
   resolution is deterministic and new roles fall back to the base). Add
   `Config::palette() -> (Palette, Vec<ConfigWarning>)` and make both the host
   and `App::with_config` consume it - this fixes the "Custom starts as Light"
   disagreement (fact 10) by construction. `Role` gains serde. Validate hex,
   warn on unknown roles and low contrast (warn, never refuse).
2. **Edit (Option, medium).** A sub-page of the sheet: one row per role, hex
   text entry, live preview, a sample line, "reset to Light/Dark". The hex
   field is ASCII and one line: extract the find bar's append/pop/word helpers
   into a small `TextField` and reuse them rather than duplicating editing.
3. **Import/export (Option, low).** A theme is a short JSON document; paste
   and copy through the sheet avoids a file dialog.

Ordering note: with the current read-only newer-version policy a custom palette
cannot be silently lost by an older binary (it refuses to save), but a
same-version older build that ignores unknown fields would drop it. Config
follow-ups (§5) should land first if both are scheduled close together.

### 1.5 Mouse interaction with the sheet (Option, the natural next polish)

Fact 7 means mouse events already arrive and are dropped; routing them is
additive. The real work is one shared geometry function:

```rust
pub struct SheetGeometry { pub panel: Rect, pub rows: Vec<Rect>, pub footer: Rect }
fn sheet_geometry(panel: Rect, rows: usize, line_height: f32) -> SheetGeometry
```

`sheet_paint` builds rows from it, and a new `sheet_row_at(x, y)` hit-tests the
same rectangles - no second layout formula to drift. Interactions: click a row
selects it; click the value area (drawn as `‹ value ›`) steps it; wheel scrolls
an overflowing panel; click outside closes (standard modal behavior).
Hover highlighting needs a new `MouseKind::Move` and a repaint per move - keep
it optional.

Tests: hit at each row center and boundary, outside the panel, on the label vs
the arrows, with a clipped/scrollable panel and at 150% DPI. Keep the keyboard
path complete: mouse is an addition, never the only way.

### 1.6 Save state: inline status instead of a message box (Recommend, small)

Fact 9: config save failure is a modal OS box and success is invisible. With
the ack events from §1.1, show the status in the sheet footer (and later in the
status line): `Saved`, `Saving...`, `Not saved (read-only)`, `Save failed:
<reason>`. A config save failure is non-destructive and should not stop the
session with a modal dialog; reserve `MessageBoxW` for startup failures where
no sheet exists. This also closes the "SaveConfig failure must be visible, not
silent" risk from the 028 plan properly: visible, non-blocking, and testable.

Tests: status transitions per event; read-only status; failure text; the
status clears on the next change; a stale ack does not overwrite a newer one.

### 1.7 Sheet robustness and the row set (mixed)

- **Overflow (Recommend, small).** A short window clips bottom rows (fact 12).
  Either cap the row height and padding at small client heights, or add a
  scroll offset driven by wheel/PageUp/PageDown with the geometry from §1.5.
  Test 200x150 and a 96 px font in a normal window.
- **DPI (Recommend, small).** Scale chrome spacing by `dpi/96` (the app knows
  `self.dpi`), or derive padding from the line height. Today only the text
  scales (fact 11). Test at 96 and 144 with a golden sheet rect.
- **Narrow width (small).** The right-aligned value is drawn over the label
  when the panel is narrow; elide the label or hide the value below a
  threshold. Test at 200 px wide.
- **Pages (Option).** Future rows (custom colors, keybindings) need a page
  stack: `SheetPage::Main | Colors`, with Escape popping a page before
  closing. Design it when the second page exists, not before.
- **Row set (Option).** Status line toggle, line-ending display, reset to
  defaults, custom colors. Each row is a small model change plus formatting.
- **Footer completeness (small).** It omits Enter and Tab and `+`/`-`; a
  two-line footer or a key glyph row would be more honest.
- **New document while open (small).** Opening a file leaves the sheet open
  (the sheet is global, not per document). Decide deliberately: close it on
  open, or document that it survives.

---

## 2. Next v1 features by value

Scores 1-5: value = product value, effort = cost (5 = most), risk = chance of
subtle bugs or rework. "Headless" = can be built and fully tested on this
Linux host; "host" = needs Windows to observe.

| Feature | Value | Effort | Risk | Headless now | Host needed | Call |
|---|---:|---:|---:|---|---|---|
| Link handling (Ctrl+click open, underline paint) | 3.5 | 1.5 | 0.5 | destination query, resolution, effect, plan | `ShellExecuteW` | **Recommend** |
| Status line (position, encoding, EOL, dirty, save state) | 3 | 1 | 0.5 | segments, viewport shrink, plan | GDI row | **Recommend** |
| Quick open / recent files (Ctrl+P) | 3 | 2 | 1 | filter model, selection, open effect | recent list from config; optional dir scan | **Option** |
| Outline panel | 2.5 | 2 | 1 | headings from block index, jump, panel plan | paint | **Option** |
| Tabs / multi-document | 4 | 4 | 2.5 | session model only | strip paint, window state | **Open** (product) |
| Images (local) | 3 | 3.5 | 2 | decode/size | draw | **Option**, after a renderer |
| Math | 2 | 4 | 3 | no | no | **Reject for v1** |
| Mermaid | 1.5 | 4.5 | 3 | no | no | **Reject for v1** |

### 2.1 Link handling (Recommend)

The data is already there: `InlineParse.links` carries the source range and the
resolved destination (fact 13), and images carry theirs in the widget. What is
missing is the query and the effect:

- **Headless**: a `link_at(block, source_offset)` over the block's links
  (binary search by range); resolve relative destinations against the
  document's directory; an allowlist of schemes (`http`, `https`, `mailto`;
  `file`/local paths behind an explicit decision); `Effect::OpenLink(String)`;
  Ctrl+click (plain click keeps placing the caret) turned into that effect;
  tests for label vs hidden destination offsets, reference links, relative
  paths, rejected schemes and missing targets.
- **Paint**: underline link runs. Add a backend-neutral `underline: bool` to
  `TextRun` (or a plan decoration span) and let GDI draw it with an underline
  font/`DrawTextW` rect. No Win32 type in the plan.
- **Host-only**: `ShellExecuteW`, its failure message, and (later) a hand
  cursor over links via the §1.5 geometry work.

This is the cheapest visible v1 feature and it exercises the plan -> host
seam in a new way.

### 2.2 Status line (Recommend)

A one-row strip like the find strip, but always on (config toggle):

```rust
pub struct StatusLine { pub y: f32, pub height: f32, pub segments: Vec<StatusSegment> }
pub struct StatusSegment { pub text: String, pub role: Role }
```

Segments: `Ln 12, Col 4`, selection size, encoding, EOL, modified dot,
readable width, config save state, sheet status. The app builds it, the host
paints it with the palette.

Design point: `set_client_height` (`app.rs:1893-1907`) currently subtracts only
the find strip. A status line is a second bottom-chrome consumer - generalize
to `bottom_chrome_height()` (find + status) before adding it, or the two will
stack incorrectly. The viewport shrink changes every golden: deliberate, like
the 027 palette change.

Headless: segment contents per event (caret, selection, encoding, EOL, dirty,
save ack), shrink math with find + status together, resize, DPI, empty
document. Host: one GDI text row.

### 2.3 Quick open / recent files (Option)

`Ctrl+P` is unbound (the keymap has no `p`, the shell has no chord). Model:
`QuickOpen { query, items, selected }` with a fuzzy filter, Up/Down, Enter to
open, Escape to close. Persist `recent: Vec<PathBuf>` (MRU, capped, deduped) in
the config and feed the list; an optional host directory scan comes later.

One real design decision: the sheet overlay is settings-specific
(`SheetPaint.rows` carry `SettingsRow`). Quick open is the second overlay, and
the second overlay is the right moment to generalize into a list overlay
(`ListOverlay { rect, rows: Vec<ListRow { id, label, value, selected }>,
footer }`) - not before, not never. Tests: ranking, empty query shows recents,
missing files dropped, dedup, open effect.

### 2.4 Outline panel (Option)

Headings are a pure read of the block index (fact 14): `outline(index) ->
Vec<Heading { level, text, range }>` with a jump that sets the caret/scroll.
Start as an overlay list (same generic overlay as quick open); a true sidebar
later, since it consumes width and changes the layout/resize model. Tests:
heading extraction (ATX, setext, hidden markers), jump target, empty document.

### 2.5 Tabs / multi-document (Open, product decision)

`App` owns one document, one find bar, one sheet (fact 15). A session model
(`Vec<Document>` + active index, per-document undo/find/scroll) is a large
refactor with a headless half, but the strip paint and window state are host
work. Worth doing only if the product says tabs are in v1; one document per
window is a defensible first release. **Do not start before that decision.**

### 2.6 Images (Option, after a renderer)

The widget placeholder exists; local decode/size is headless (dependency
decision: which decoder), drawing needs a renderer. Payoff is low until the
DWrite/D2D path exists. Defer.

### 2.7 Math / Mermaid (Reject for v1)

No headless validation and heavy renderers. Paint the code block and declare
the limitation in the docs instead of shipping a half-renderer.

---

## 3. The renderer path

### 3.1 Where it stands

GDI draws plan text only (`TextOutW` per run, baseline corrected, one HFONT per
variant); plan chrome (code backgrounds, quote bars, table rules, bullets, task
boxes, strikethrough) is still not painted; `GdiMetrics` is style-blind and
measures regular only; fallback is whatever GDI does at draw time, which
measurement does not model; the plan carries no shaped clusters, so any painter
that wants glyphs must re-shape.

### 3.2 DWrite bindings: the fork, and how to decide it

`windows-sys` 0.101 (the only Win32 dependency) exposes no DirectWrite. The
two paths:

| Path | Cost | Risk |
|---|---|---|
| `windows` crate, shell target only, feature-scoped (`Win32_Graphics_DirectWrite`, later D2D/DXGI) | large compile surface; a dependency-policy decision | low unsafe surface |
| Hand-rolled COM vtables over `dwrite.dll` | ~6 interfaces for a first shaper; no dependency | high: vtable layout must be exact and is unverifiable here |

**Recommend a decision procedure, not a pick yet**: (1) spike the `windows`
crate with only `Win32_Graphics_DirectWrite` + `Win32_Foundation` on the GNU
target and measure `cargo check --timings`; (2) enumerate the interfaces a
first shaper needs (`IDWriteFactory`, font collection/font, font face,
`IDWriteTextAnalyzer`, analysis source/sink, maybe `IDWriteTextLayout`);
(3) decide with numbers. If the compile cost is acceptable, the `windows`
crate wins because an unverifiable vtable is the worst class of risk on a
platform we cannot run yet. **Reject** writing the COM backend before the
first bring-up either way.

### 3.3 Shaped painting: one source of truth (Recommend design now)

Today `TextRun` carries `text`, `x` and `width` (`paint.rs:137-150`) and GDI
re-measures at draw time. In monospace that mostly hides disagreement; with
DWrite it becomes a second shaper with different flags, fallback and rounding
than the layout used.

| Option | Idea | Verdict |
|---|---|---|
| A. Painter re-shapes | painter calls its own shaper on `text` | **Reject**: two sources of truth |
| B. Plan carries cluster data | `clusters: Option<Vec<ClusterPaint { source: Range<usize>, advance: f32 }>>` | **Recommend** |
| C. Painter shares the layout's shaper instance | pass the same `Shaper` to the painter | Option: cheaper plan, couples painter to metrics |

Option B is the principled one: the layout is authoritative, paint replays.
Clusters are backend-neutral (glyph ids are font-specific and would leak into
the plan); a DWrite painter maps them to glyph runs, a GDI painter ignores them
and keeps `TextOutW`, and a recording painter can assert
`sum(cluster.advance) == run.width` for every run. The UTF-16 <-> UTF-8
conversion stays in the DWrite adapter's pure half.

Tests: cluster sums equal run widths over the spec corpus; cluster count equals
`cluster_starts`; a shaped golden plan; replay with a fake shaper.

### 3.4 Style-aware metrics and fallback

- **Style-aware metrics (Option, pure half).** Add a defaulted
  `shape_styled(text, style)` / `variant_advance` hook so bold/italic can be
  measured instead of assumed cell-compatible (fact 16). The default delegates
  to today's methods, so nothing changes until a backend implements it. Mock
  tests prove layout and paint agree per style.
- **Fallback (Option).** A pure `FontFallback` table (codepoint range -> face)
  plus `GetGlyphIndicesW` missing-glyph detection on Windows. The metrics and
  the painter must consult the same table or wrap widths drift; testable table
  and recorded arrays here, the probe only on Windows.

### 3.5 GDI `GetCharacterPlacementW` probe (Option, probe first)

GDI can return glyph indices, advances and caret positions with kerning and
ligature flags - a dependency-free way to get real shaping through the
existing shaped model. The adapter from recorded arrays is testable on Linux.
Probe CJK, emoji and kerning pairs on Windows before believing its coverage.

### 3.6 R1b plan chrome (Recommend before DWrite)

Code backgrounds, quote bars, table rules, bullets, task boxes and
strikethrough are backend-neutral `PaintPlan` fields plus GDI painting and
goldens - fully testable here, and the largest visible WYSIWYG gap. A future
D2D painter consumes the same plan. It pays off on GDI today; DWrite does not
until a Windows session exists. So the renderer order I would defend is:
plan chrome -> shaped-cluster plan field -> fallback/style metrics -> DWrite
backend after bring-up.

### 3.7 What can be validated on Linux

Plan fields and geometry, the pure shaper half (UTF-16 mapping, cluster
aggregation, fixture v2 replay), the fallback table, style-aware mock
differential tests, golden plans, and benchmark harness structure. Cannot:
real glyph runs, antialiasing, baseline/clip pixels, hinting, font
availability, or performance.

---

## 4. Benchmark packet and the first bring-up session

### 4.1 Still missing

- Shell rows in `kern-bench` (`app_open_ms`, `first_layout_ms`,
  `keystroke_to_plan_ms` p50/p95, `paint_plan_ms`, `find_query_ms`,
  `replace_all_ms`, `composition_paint_ms`).
- `KERN_LATENCY_LOG` in the host: documented at `BRING-UP.md:68` but absent
  from the code (fact 17).
- `windows/benchmarks/` packet directory and claim rules.
- The `cli_contract` timing flake fix.

### 4.2 Rows to add now (some are headless)

| Row | Where | Headless |
|---|---|---|
| `config_load_ms` | kern-bench (parse a saved config) | yes |
| `settings_open_ms` | kern-bench (open + first plan) | yes |
| `settings_step_palette_ms` | kern-bench | yes |
| `settings_step_font_ms` / `font_change_relayout_ms` | kern-bench over the 3.8 MB fixture with `MockMetrics` | yes (layout dominates; GDI font creation is host-only and small) |
| `sheet_paint_ms` | kern-bench (plan with the sheet open) | yes |
| `paint_ms`, `save_config_ms` | host, via the latency log | no |

The font-size question in §1.1 can be answered *before* the Windows session:
add the `kern-bench` row over the fixture and read the number. Bring-up then
confirms the felt latency and the GDI overhead, not the whole cost.

### 4.3 `KERN_LATENCY_LOG` design

Opt-in environment variable naming a CSV path. The host records event kind,
duration and a timestamp per handled event (`Instant::now` around message
handling and paint), appends one line, flushes per line, and never logs text or
paths (privacy and noise). Header: `ts,event,kind,ms`. Keep it in one small
module so the benchmark claims and the code agree - and fix `BRING-UP.md` if
the design differs.

### 4.4 Bring-up script (settings-aware)

1. Build, test and launch as `BRING-UP.md` says; screenshot
   `stress-test.md`.
2. Press `Ctrl+,`: the sheet opens. Screenshot. Navigate every row with
   Up/Down; verify the footer and the selected row.
3. Change the theme through all three built-ins: screenshot each. Check the
   panel, the selected row and the editor behind it.
4. Change the font size small/large on a normal file and on the 3.8 MB
   fixture: record felt latency and the `font_change_relayout_ms` row; hold the
   key and see whether repeat is tolerable.
5. Change tab width on a tab-indented file: wrapping visibly changes.
6. Change readable width: expected **no visible change** today - record it as
   the known gap (fact 4), not a bug.
7. After each change, inspect `%APPDATA%\Kern\config.json`: content, atomic
   replace, no BOM, version 1.
8. Failure matrix: read-only config, no `%APPDATA%`, malformed JSON, BOM,
   newer version, out-of-range values (the 027 §5.2 matrix still applies).
9. Modal matrix: typing does nothing; `Ctrl+S` saves the document; `Esc`
   closes the sheet before the find bar; mouse does nothing (expected).
10. Keyboard layout: does `Ctrl+,` arrive as `VK_OEM_COMMA` on the actual
    layout? Record if not - the translation is layout-dependent.
11. DPI: 150% screenshot of the sheet; check text vs padding and row clipping.
12. Dark chrome observation list: title bar, scrollbar, `MessageBoxW`, file
    dialog, IME candidate. Record which stay light in a claims file instead of
    calling them bugs.
13. Optional spike: `cargo check --target x86_64-pc-windows-gnu --timings` with
    the `windows` crate DirectWrite feature for §3.2.

### 4.5 What the first session must validate now

The runtime settings path end to end (palette switch, brush rebuild, font
rebuild, `SaveConfig`), the modal key matrix, the config file after changes,
the font-step latency, and the sheet's DPI layout. It must **not** claim:
dark OS chrome, DWrite, mouse, or readable width - none of those exist yet.
Claims go in `claims.md` with a screenshot or a command, never from the plan.

---

## 5. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Link handling + status line** | 3.5 | 1.5 | 0.5 | 1.75 | Best standalone v1 win; both fully headless except the OS call and the GDI row |
| 2 | **Readable width insets** | 2.5 | 1.5 | 0.5 | 1.25 | Closes the one setting the sheet exposes but does not apply; pinned spec from 027 |
| 3 | **Settings polish** (chrome roles, save ack/coalesce, DPI spacing, overflow) | 3 | 2 | 0.5 | 1.2 | Fixes the 1.8:1 dark selection and the blind save; could fold into #2 |
| 4 | **Config follow-ups** (custom palette persist, recent files, migration, backup) | 3 | 1.5 | 0.5 | 1.5 | Highest-ratio small unit if data fidelity is the priority |
| 5 | **Quick open / recent files** | 3 | 2 | 1 | 1.0 | Natural second overlay; needs the list-overlay generalization |
| 6 | **Outline panel** | 2.5 | 2 | 1 | 0.83 | Cheap read of the block index |
| 7 | **R1b plan chrome** | 3 | 3 | 1 | 0.75 | Fully plan-testable; visible WYSIWYG progress |
| 8 | **DWrite pure half** (cluster plan field, UTF-16 map, style metrics, fallback table) | 3 | 3 | 1.5 | 0.67 | De-risks the adapter without a host |
| 9 | **Tabs / multi-document** | 4 | 4 | 2.5 | 0.62 | Big `App` refactor; product decision first |
| 10 | **Images** | 3 | 3.5 | 2 | 0.55 | Payoff needs a renderer |
| 11 | **Math / Mermaid** | 1.5 | 4 | 2.5 | 0.23 | Declare limitations |
| - | **Bring-up session** (host-gated) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host is available |
| - | **Bring-up readiness packet** | 4 | 2.5 | 1 | 1.14 | Only worth it if a session is scheduled soon |

The two I would actually pick:

1. **Link handling + status line** - the highest-ratio feature pair that is
   almost entirely testable here, it makes the editor feel like a product,
   and the status line is the surface every later status (config save, sheet,
   readable width) will reuse.
2. **Readable width insets** - it removes the only user-visible lie 028 just
   introduced, completes a persisted setting, and touches exactly the three
   crates whose seams (layout width, hit testing, shell inset math) later
   features also need. Fold the chrome-role and save-ack work into it if the
   program wants one settings-completion unit instead.

If a Windows host appears, swap #2 for the **bring-up session** (or its
packet); if data fidelity is the priority, **config follow-ups** is the
highest-ratio small unit and pairs naturally with quick open.

---

## 6. Open questions

1. Is a Windows host available this cycle? It decides whether the next step is
   a headless feature, the packet, or a bring-up session.
2. Settings save: per step, coalesced on idle, or on close? (The apply stays
   immediate in all three.)
3. Font-size relayout on large documents: accept, apply on Enter, or idle
   debounce? The headless bench row can answer the cost part.
4. Readable width: pixels or ems? Pixels today; ems survive font-size changes
   better.
5. Should the sheet get mouse support before more rows, or stay keyboard-only?
6. Custom palette: persist first, editor first, or both in one unit?
7. Status line on by default? It changes every viewport golden.
8. Link activation: Ctrl+click only, or plain click on the label? Which
   schemes are allowed?
9. DWrite bindings: `windows` crate or hand-rolled vtables - after the compile
   timing and the first bring-up.
10. Are tabs in v1? If yes, the session refactor should be planned before
    more per-document features land.
11. Is the sheet global or per document? Today it survives opening a file.
