# KU-win-027 refinement ideas - after the settings + theme model

Advisory brainstorm for the units after KU-win-027. Nothing here is committed
scope. Tags: **Recommend** (do this), **Option** (viable, decide later),
**Reject** (do not do this), **Open** (needs evidence or a product decision).

What landed in 027: a versioned `Config` (theme, font size, tab width, readable
width) with warnings-instead-of-failures loading and atomic saving; a
`ThemeChoice`/`Role`/`Palette` color model (light, dark, high-contrast, custom
baseline); `Event::SettingsChanged` applying font size through the metrics seam
and switching the palette; `Effect::SaveConfig`; and a `PaintPlan` that carries
the palette. The Win32 host loads the file at startup and rebuilds its font and
brushes on a settings change. No settings UI and no Win32 dark-mode plumbing
(the brief's non-goals).

## 0. Facts found while reading (they shape every section below)

1. **Runtime settings are unreachable from the host.** `Event::SettingsChanged`
   (`app.rs:940`) has no producer in `win32.rs`: no menu, no dialog, no
   shortcut, no command line. The whole runtime path (palette switch,
   font/brush rebuild, `SaveConfig`) is type-checked but cannot be exercised in
   a bring-up session; only startup application of `config.json` can.
2. **`readable_width` is persisted and validated but does nothing.**
   `kern-layout` has no margin/inset concept at all (a grep for
   `margin|inset` finds nothing), and `LineBox.x` is documented as "0 until
   block indentation is modelled" (`kern-layout/src/layout.rs:29`).
3. **Hit testing would break with a nonzero left margin.** `caret_rect_with`
   adds `line.x` (`kern-layout/src/engine.rs:1650`) but
   `offset_at_point_with` clamps `point.x` to `0..line.width` without
   subtracting `line.x` (`kern-layout/src/hit.rs:87-90`). A readable-width
   margin needs both halves fixed in the same unit.
4. **`Custom` at startup always resolves to light.** The host builds
   `Palette::for_choice(config.theme)` *before* `App::with_config` (`win32.rs:689-690`),
   `for_choice(Custom)` is `LIGHT` (`theme.rs:193-199`), and `with_config` keeps
   the current palette for `Custom`. Custom colors are not persisted anyway.
5. **A UTF-8 BOM makes the whole config "malformed".** `Config::load` feeds raw
   bytes to `serde_json::from_slice` (`config.rs:237`); a BOM (common from
   Windows editors and PowerShell redirection) is a parse error, so every
   setting silently resets to defaults with one warning.
6. **One bad field discards all settings.** `#[serde(default)]` covers missing
   fields, not invalid values: `"theme": "system"` written by a newer build (or
   any typo) fails the entire document, not just that field. This is also the
   forward-compatibility hole for adding new enum variants.
7. **A newer-version config is written back with its newer version while
   unknown fields are dropped.** `version` loads as-is (`config.rs:250-255`) and
   `SaveConfig` serializes the in-memory `Config`, so the next settings change
   rewrites a v2 file as v2-shaped JSON without v2's fields - silent loss.
8. **A font-size change is a full relayout.** `App::set_metrics` ->
   `EditorState::set_metrics` -> `LayoutEngine::set_metrics` + `rebuild_layout`
   (`kern-view/src/state.rs:538-544`). On the 3.8 MB fixture that is the
   ~230-250 ms full build class, per change, before the host even repaints.
9. **The settings path creates two font families.** `SettingsChanged` rebuilds
   metrics via `GdiMetrics::with_config` (`gdi.rs:390-398`), then `SaveConfig`
   creates a second `GdiFont` for painting (`win32.rs:860-862`). They agree
   today (same size/DPI) but are duplicated GDI objects that can drift; the
   `WM_DPICHANGED` path (`win32.rs:346-360`) correctly keeps one owner.
10. **Only the editor surface is themed.** No `DwmSetWindowAttribute`, no
    `SetWindowTheme` anywhere in the host; title bar, scrollbar, menus (none
    yet), `MessageBoxW` dialogs and file dialogs are all OS-default light.
11. **`MockMetrics` cannot see font size in the horizontal axis**
    (`metrics.rs:39-48`): its advance table is fixed, so 027's font-size tests
    prove line height/baseline only, never re-wrapping. Tab width is covered
    only through `TabbedMetrics`.
12. **The benchmark gaps from 026 are unchanged:** `kern-bench` has no shell
    rows, `KERN_LATENCY_LOG` does not exist, `windows/benchmarks/` does not
    exist, and the `cli_contract` timing flake is still open.

## 0.1 What must not regress

- **Load never fails**: a missing file is defaults; an unreadable/malformed one
  is defaults plus warnings. Warnings stay data, not errors.
- **Unknown fields ignored, missing fields defaulted** (today's forward
  compatibility) - and ideally extended to *invalid* fields (fact 6).
- **Atomic save**: a failed write leaves the old config byte-identical.
- **Palette totality**: every `Style` maps to a `Role`, every palette defines
  every role, built-in themes keep WCAG AA text contrast.
- **Renderer neutrality**: `PaintPlan` carries no Win32 types, no palette logic
  in a painter, `kern-view` stays `#![forbid(unsafe_code)]`.
- **One geometry walk** and the tab-width-aware metrics fingerprint.
- **No claim without a run**: dark mode, themed chrome and shaped text stay
  "type-checked" until a Windows session observes them.

---

## 1. Settings follow-ups

### 1.1 A settings surface (Recommend, next unit)

The model is done and nothing can reach it. Options:

| Surface | Headless | Dark-mode friendly | Notes |
|---|---|---|---|
| **Painted in-window sheet** (app-owned rows, host draws) | **yes, fully** | yes, palette by construction | reuses the find-bar focus/typing pattern; no child controls, no UI Automation |
| Native modal dialog (child controls) | no | only with uxtheme hacks | Windows-only, untestable here, but accessible |
| Menu bar + submenus | model only | menus stay light in dark mode | adds a whole menu surface; owner-draw needed |
| Command line / env overrides (`--theme`, `--font-size`) | yes | n/a | **cheap bring-up enabler**, not a user surface |

**Recommend** the painted sheet now: it is the only surface that is dark in dark
mode for free and fully testable on Linux. Keep the native dialog (or a menu) as
a later accessibility polish once a host judges the look.

Sketch:

```rust
pub struct SettingsSheet {
    pub rows: Vec<SettingsRow>,   // Theme, Font size, Tab width, Readable
                                 // width, Line endings, Status line,
                                 // Custom colors, Keybindings
    pub focus: usize,
    pub dirty: bool,             // draft differs from the applied config
}
pub struct SettingsRow { pub id: SettingId, pub label: &'static str,
                         pub value: String, pub hint: Option<String> }
```

- Events: `SettingsOpen`, `SettingsClose { apply: bool }`, and key handling
  while focused (reuse `Event::Key` with a `settings_focused` flag, like
  `find_focused`). `Ctrl+,` opens (`VK_OEM_COMMA` must join `key_from_vk`).
- **Split preview from save first.** Today `SettingsChanged` applies *and*
  saves. Add `apply_config(config, save: bool)`: row changes preview (palette,
  metrics, repaint) with no write; Enter/close applies + emits `SaveConfig`;
  Escape re-applies the config captured on open and saves nothing. Otherwise
  Escape is a save and every arrow key rewrites `config.json`.
- Interaction: Up/Down rows, Left/Right cycles values, Enter applies, Esc
  cancels, Tab/Shift+Tab. Text rows (hex colors) reuse the find-bar
  append/pop/word editing.
- Paint: `PaintPlan.settings: Option<SettingsSheet>`; the GDI painter draws
  rows with existing roles (a full-client sheet is simplest - no alpha dimming,
  which GDI cannot do cleanly). Extend `Role`/`Palette` with the few chrome
  roles a sheet needs (`panel`, `border`, `focus`, `disabled`) - see §2.
- Cycle order must skip `Custom` unless a custom palette exists (§1.2), or the
  user lands on a theme with no editor.
- Tests: open/close focus restoration; row cycling clamps and normalizes;
  theme preview switches the plan palette; font preview changes line height;
  Escape restores; apply emits exactly one `SaveConfig`; find-bar interaction
  (opening settings while find is open); seeded random walk over rows asserting
  the draft is always a valid `Config`.
- Bring-up enabler (**Recommend** as part of this unit): the sheet is the
  trigger the first Windows session needs to test `SaveConfig`, brush rebuild
  and dark-mode switching. Until it exists, a `--theme/--font-size` startup
  override is the only way to see a non-default theme on Windows.

### 1.2 Custom palette: persist, resolve, edit (persist first)

The `Custom` choice currently loses its colors across restarts (facts 4, §0).
Three separable pieces:

1. **Persist (Recommend, small).** `custom_palette: Option<CustomPalette>` in
   the config where `CustomPalette` is a partial `BTreeMap<Role, String>` of
   `#rrggbb` values (Role gains serde). Missing roles fall back to a documented
   base (Light). Put resolution in `Config::palette() -> (Palette, Vec<Warning>)`
   so the host and app cannot disagree: `App::with_config` and
   `create_host` both consume it, which fixes fact 4 for free.
   Tests: round trip; partial overrides; invalid hex -> warning + base color;
   `theme: custom` survives restart; contrast warnings.
2. **Editor (Option, medium).** A sub-page of the settings sheet: 12 role rows,
   hex text field each, a live sample line ("The quick brown fox" plus a
   selection and a find hit), "reset to Light/Dark". Hex entry is ASCII, the
   find-bar editing pattern fits. A native color picker (`ChooseColorW`) is
   light-themed and Windows-only - reject for now.
3. **Import/export (Option).** A theme is a small JSON document; paste/export
   through the settings sheet text field makes sharing possible without a file
   dialog. Low priority.

Contrast policy: **warn, never refuse** for user colors (mark the row), keep
the built-ins strictly tested. Accessibility is the user's call, but a
"low contrast" hint is honest.

### 1.3 Readable width needs a layout inset (Recommend, small cross-crate)

Facts 2-3 make this a real unit, not a one-line change:

- `kern-layout`: add `LayoutInsets { left, right }` (or `LayoutEngine::set_margin`)
  with `content_width = width - left - right` (clamped >= 0) and
  `LineBox.x = insets.left`.
- `kern-layout/src/hit.rs`: `x = (point.x - line.x).clamp(0.0, line.width)` -
  the missing subtraction is the bug that would make clicks land `margin`
  pixels off.
- `kern-view`: expose `Command::SetInsets`/`EditorState::set_insets` (or fold
  into the existing width command) and re-sync on resize and settings changes.
- `kern-shell`: a pure `layout_insets(width, readable_width) -> LayoutInsets`
  used by `Event::Resize` and `Event::SettingsChanged`; the empty-document
  synthetic caret (`app.rs:1956-1980`) must sit at `insets.left`, not x=0; the
  find strip stays full width.
- Tests: inset math (None, wider/narrower window, NaN, window narrower than the
  column); wrap width shrinks; `line.x == margin`; hit-test round trip at
  `line.x + k` equals `k` un-inset; caret/selection/find spans shift by the
  margin; empty-doc caret; golden plan; resize re-centers.

Also decide the semantic: `readable_width` is pixels today. Keeping pixels is
fine, but a font-size change then re-wraps differently at the same column
width; document it (or store ems later - **Open**).

### 1.4 Line-ending display policy (Option, couple with a status line)

The brief named it, the plan dropped it. Three honest interpretations:

- **Markers** (`¶` / `␍␊` at line ends): needs a widget at the line break in
  the decoration/display map - a `kern-core` change, not a shell one. Not this
  area.
- **Status** (show the file's EOL style and encoding): needs a surface. A
  one-line **status line** in the paint plan is the useful, cheap surface and
  pays for itself (position, encoding, EOL, modified, readable width).
- **New-file policy** (`default_line_ending: lf | crlf | platform`): a save
  policy, not a display policy; cheap in the shell (`FileMeta` default for
  untitled documents), no UI needed.

**Recommend** the status line + `line_ending_display: Hidden | Status`
(default `Status`) as one small unit, and `default_line_ending` as an Option.
Sketch:

```rust
pub struct StatusLine { pub y: f32, pub height: f32,
                        pub segments: Vec<StatusSegment> }
pub struct StatusSegment { pub text: String, pub role: Role }
```

The app builds it; the host paints it; the viewport shrinks by its height like
the find strip. A `status_line: bool` setting (default true) means every
viewport test and golden changes - deliberate, and worth it. `Markers` stays a
documented "later" value.

### 1.5 Config migration, tolerance and save policy (Recommend, small)

- **Strip a UTF-8 BOM** before parsing (fact 5).
- **Tolerant per-field parsing** (fact 6): parse to `serde_json::Value`, extract
  each known field with its own type check, keep the default plus a
  `ConfigWarning::InvalidField { field, value }` on failure, and keep unknown
  keys in an `extra: Map<String, Value>` that is written back on save. This
  makes a newer enum value (`"system"`) a one-field fallback, not a full reset,
  and stops unknown-field loss (fact 7).
- **Migration function**: `fn migrate(config) -> (Config, Vec<Warning>)` keyed
  by version; bump `CONFIG_VERSION` in the same PR as the first schema change.
  Write tests for v1 -> v2 (and for a future v3 file).
- **One backup generation**: before replacing an existing config, keep the old
  bytes as `config.json.bak` (bounded, cheap, rescues a hand-edited file).
- **Save only on change**: `apply_config` compares against the last applied
  config and skips `SaveConfig` when equal (today toggling back and forth
  writes twice).
- **Window placement + recent files** belong in the same schema bump
  (`window: { x, y, width, height, maximized }`, `recent: [path]`): serialization
  and validation are headless, applying placement is one `SetWindowPlacement`
  call for the Windows session, and recent files feed quick open (§4).

### 1.6 Per-document overrides (Reject for v1, Option later)

The per-document facts that matter are already per-document: encoding and line
endings live in `FileMeta` and save in the file's own form. Visual overrides
(tab width for Makefiles, a wider column for prose) need an identity, a storage
location and a merge layer on every settings read. If the need is real, a
per-project `.kern.json` found by walking up from the file is the better shape
than per-document state - **Option**, not now.

### 1.7 Configurable keybindings (Option, separate unit)

Current bindings are hardcoded in two places: the pure `keymap` in `kern-view`
and `shell_shortcut` in `app.rs` (and the host's `key_from_vk` gate consults
both). A clean unit:

- `KeyChord { key, modifiers }` with `parse("ctrl+shift+s")`/`Display`, stable
  action names (`shell.save`, `shell.save_as`, `shell.find`, `editor.undo`, ...).
- `Keymap` built from defaults + user overrides, with conflict detection and
  unknown-action warnings.
- Config: `keybindings: BTreeMap<String, String>` (chord -> action).
- The host consults the resolved map instead of the two match statements.
- Tests: parse/format round trip, conflicts, overrides, unknown entries,
  defaults unchanged.

Effort ~2. It is a good standalone unit but not urgent; fold it into the
settings sheet only when the sheet exists.

---

## 2. Dark mode on Windows

### 2.1 The surfaces and who themes them

| Surface | Owner | Today | Headless prep possible | Needs Windows |
|---|---|---|---|---|
| Editor bg/text/caret/selection/find hits/composition | ours | palette, done | yes (done) | look |
| Find strip | ours | palette, text-only | yes | look |
| Title bar | DWM | light | `is_dark()`/attribute decision | `DwmSetWindowAttribute(20/19)`, Win11 caption/text color |
| Scrollbar | OS | light | none | `SetWindowTheme(hwnd, "DarkMode_Explorer", ..)` + uxtheme ordinals |
| Menu bar | none yet | n/a | menu model/roles | owner-draw or `FlushMenuThemes` |
| `MessageBoxW` dialogs | OS | light | replace with our sheet where it matters | TaskDialog behavior |
| File dialogs | OS | light | none | may stay light; document |
| IME candidate window | IME/OS | OS | none | cannot theme |

The honest framing: our own surfaces are already themed; the rest is OS chrome
that needs a host to judge. The highest-leverage headless work is making our
own future surfaces (settings sheet, status line, outline) palette-driven from
day one.

### 2.3 What to prepare headlessly (Recommend)

1. **`ThemeChoice::System` + a pure resolution.** `SystemAppearance { dark,
   high_contrast }`, `ThemeChoice::resolve(system) -> ThemeChoice`, serde
   `"system"`. The host reads the registry (`AppsUseLightTheme`) and
   `SPI_GETHIGHCONTRAST`; the decision is tested here. Note: adding an enum
   value re-exposes fact 6 - harden config parsing first or old builds reset.
2. **Chrome roles for our own UI.** The settings sheet/status line need more
   than the 12 editor roles: `panel`, `border`, `focus`, `disabled`,
   `input_background`, `button`, `button_text`. Either extend `Role`/`Palette`
   (goldens change deliberately) or add a separate `UiPalette`; the sheet is
   painted by us, so its dark mode is guaranteed.
3. **`Palette::is_dark()`** from background luminance, and a pure
   `WindowChrome { dark_title_bar, dark_scrollbar }` derived from it.
4. **`Event::SystemAppearanceChanged(SystemAppearance)`**: re-resolve and
   re-apply the palette *without* saving when the choice is `System` (or when
   high contrast overrides). The host sends it on `WM_SETTINGCHANGE`
   ("ImmersiveColorSet" / `WM_THEMECHANGED`).
5. **Contrast tests for every new role** in every built-in theme, like the
   existing text/caret checks.

### 2.4 What waits for a Windows host

- Whether `DWMWA_USE_IMMERSIVE_DARK_MODE` (20, or 19 on 1809-1909) is honored,
  and the Win11 caption/text color attributes.
- Scrollbar theming (`SetWindowTheme` plus undocumented uxtheme ordinals 135
  `SetPreferredAppMode`, 104 `AllowDarkModeForWindow`, 136 `FlushMenuThemes`).
  These are undocumented: isolate them in one module, load by
  `GetProcAddress`, fall back silently, never crash.
- Menu/dialog appearance, high-contrast interaction, IME candidate window, and
  whether the OS dark setting follows the app or is global.
- The look itself: dark palette readability, caret/selection on a real panel.

**Policy note**: dark mode on Windows is partly undocumented APIs. Keep it
best-effort chrome over an editor that is already correctly themed, and never
let a missing uxtheme export break startup.

---

## 3. The remaining renderer path

### 3.1 Where it stands

GDI paints plan text only (`TextOutW` per run, baseline corrected, one HFONT per
variant); shaping is in the model but the GDI metrics is style-blind and
regular-only; fallback relies on whatever GDI does at draw time, which
measurement does not model; plan chrome (code backgrounds, quote bars, table
rules, bullets, task boxes, strikethrough) is not painted.

### 3.2 DWrite bindings: the fork

`windows-sys` exposes no DirectWrite (026 fact, still true). The two paths:

| Path | Cost | Risk |
|---|---|---|
| `windows` crate, shell Windows target only, feature-scoped (`Win32_Graphics_DirectWrite`, later D2D/DXGI) | large compile surface; dependency policy decision | low unsafe surface |
| Hand-rolled COM vtables over `dwrite.dll` | ~6 interfaces for a first shaper; no dependency | high: layout of vtables must be exact, untestable here |

**Recommend**: decide after the first Windows session, with compile time
measured (`cargo check --target x86_64-pc-windows-gnu --timings`). **Reject**
writing the COM backend before then: it cannot run here, the binding fork is
undecided, and the metrics seam is still style-blind.

### 3.3 Smallest real-text wins, ranked

1. **R1b plan chrome (Recommend now).** Code backgrounds, quote bars, table
   rules, bullets, task boxes, strikethrough. Backend-neutral `PaintPlan`
   fields + GDI painting + goldens; fully testable on Linux. It is the largest
   visible WYSIWYG gap and a future D2D painter consumes the same plan.
2. **Style-aware metrics (Option, part of the DWrite pure half).** Add a
   `shape_styled(text, style)`/`variant_advance` hook (default delegates to the
   current methods) so a backend can measure bold/italic correctly. Today
   `GdiMetrics` measures regular but paints bold/italic (`gdi.rs` header), so
   the two can disagree. Mock tests prove layout/paint agreement; real
   advances need a Windows probe.
3. **GDI `GetCharacterPlacementW` adapter (Option, probe first).** GDI can
   return glyph indices, advances and caret positions with kerning/ligature
   flags. A pure `ShapedRun::from_gcp(glyphs, advances, caret_positions)` is
   testable with recorded arrays; the call itself is Windows-only. It is a
   dependency-free way to get real clusters/kerning through the existing
   shaped model, but complex-script coverage is GDI's and must be probed
   against CJK/emoji before believing it.
4. **Fallback decision table (Option).** A pure `FontFallback` (codepoint
   ranges -> face) plus `GetGlyphIndicesW` missing-glyph (0xFFFF) detection;
   the painter selects a fallback HFONT per run and the metrics must agree.
   Testable table, Windows-only payoff.
5. **DWrite pure half (Option).** `Shaper` trait, UTF-16<->UTF-8 cluster map,
   per-scalar aggregation, fixture v2 (vertical metrics, identity, DPI),
   strict replay, fallback table. No COM, no dependency decision, durable
   regardless of which backend wins.
6. **DWrite COM backend (Reject before bring-up).**

### 3.4 What must wait for Windows

Real glyph runs and clusters, antialiasing, baseline/clip pixels, font
fallback behavior, shaped widths under bold/italic, and performance. The
`Shaper` seam + fake shaper is the trick that keeps the adapter testable until
then (same approach as 025/026).

---

## 4. v1 parity

| Feature | Value | Effort | Risk | Headless testable | Call |
|---|---|---|---|---|---|
| Link handling (Ctrl+click opens; paint underline) | 3 | 1.5 | 0.5 | yes (event -> effect) | **Recommend now**: the decoration already carries link targets; add `Effect::OpenLink`, `ShellExecuteW` in the host |
| Status line (+ line-ending display) | 2.5 | 1.5 | 0.5 | yes | **Recommend** (§1.4) |
| Quick open / recent files | 3 | 2 | 1 | yes (model), host listing | **Option**: start with recent-files popup over the settings-sheet pattern |
| Outline panel | 2.5 | 2 | 1 | yes | **Option**: headings already in the block index; a side panel + jump |
| Tabs / multi-document | 4 | 4 | 2.5 | model yes, strip paint no | **Open product decision**: biggest v1 expectation, biggest refactor (App owns one document) |
| Images (local) | 3.5 | 3.5 | 2 | decode/size only | **Option**: payoff needs a Windows renderer; after R1b |
| Math | 2 | 4 | 3 | no | **Reject for v1** unless product says otherwise: declare a limitation |
| Mermaid | 1.5 | 4.5 | 3 | no | **Reject for v1**: draw the code block, declare a limitation |
| Native find edit control | 1.5 | 1.5 | 1 | no | later, with the Windows polish |

Reading: the cheap honest wins are link handling and the status line, then
quick open and outline; tabs are the valuable expensive one; images wait for a
renderer; math/Mermaid should be documented limitations, not silent gaps.

---

## 5. Benchmark packet and bring-up

### 5.1 Still missing (unchanged from 026)

- Shell rows in `kern-bench` (`app_open_ms`, `first_layout_ms`,
  `keystroke_to_plan_ms` p50/p95, `paint_plan_ms`, `find_query_ms`,
  `replace_all_ms`, `composition_paint_ms`).
- `KERN_LATENCY_LOG` in the host (BRING-UP.md promises it; it does not exist).
- `windows/benchmarks/` packet directory and claim rules.
- The `cli_contract` timing flake fix.

New with settings: `config_load_ms`, `settings_apply_ms` (handle
`SettingsChanged` to plan), and `font_change_relayout_ms` on the 3.8 MB
fixture - fact 8 says a font-size change is a full relayout, so this row is the
one that decides whether font-size keys need debouncing.

### 5.2 The settings bring-up matrix

| Case | Setup | Expected |
|---|---|---|
| No config | delete `%APPDATA%\Kern\config.json` | defaults, no warning box |
| Each built-in theme | `"theme": "light"/"dark"/"high-contrast"` | correct palette on startup; screenshot |
| Malformed JSON | truncate the file | defaults + one warning box, app runs, file untouched until a change |
| UTF-8 BOM | prepend BOM | currently defaults + warning (fact 5); after the fix it loads |
| Newer version | `"version": 2` + unknown key | warning, known fields applied |
| Out-of-range | `font_size: 1000`, `tab_width: 0` | clamped + warnings listed |
| Read-only config | deny write | a settings change shows the save warning; file intact |
| `%APPDATA%` unset | clear env | defaults, never saves |
| Runtime change | settings sheet (or a dev chord) | `SaveConfig` writes, font/brushes rebuild, repaint, scrollbar updates |

Appearance matrix: 3 themes x {100%, 150%} screenshots with caret, selection,
a find hit, the active hit, and an open find strip. Font matrix:
{12, 16, 24, 32} px at 100% and 150%: wrap, caret, find strip height, clipping.
On the 3.8 MB fixture: open with a configured font size and time the settings
change (fact 8) before deciding on debounce.

Dark chrome observation list: title bar, scrollbar, `MessageBoxW`, open/save
dialog, IME candidate. Record which stay light in `claims.md` rather than
calling them bugs.

### 5.3 First Windows session script (settings-aware)

1. Build + test + launch as BRING-UP.md says; screenshot with `stress-test.md`.
2. Run the settings matrix by editing `config.json` and restarting (runtime
   switching does not exist yet). If the settings sheet ships first, do it live
   instead.
3. Font/DPI matrix + monitor move with a non-default font size (the
   `WM_DPICHANGED` path must keep the configured size and tab width).
4. Open the 3.8 MB fixture, change font size, record the felt latency and the
   `font_change_relayout_ms` row.
5. Verify `%APPDATA%\Kern\config.json` content after a change; verify the
   read-only failure warning.
6. Capture the dark-chrome observations and update BRING-UP.md (its "known
   gaps" section still says "no settings UI, theme/dark mode" - now half
   outdated: a settings model exists, dark mode plumbing still does not).

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Settings surface + runtime switching** (painted sheet, preview/apply, Ctrl+,, dev trigger) | 4 | 2.5 | 1 | 1.14 | Makes 027 reachable; enabler for dark-mode bring-up; fully headless |
| 2 | **Bring-up readiness packet** (shell bench rows, latency log, settings matrix, flake fix) | 4 | 2.5 | 1 | 1.14 | Still multiplies the scarce Windows session |
| 3 | **Link handling + status line** | 3 | 1.5 | 0.5 | 1.5 | Best quick win; link targets already exist |
| 4 | **Config v2 hardening** (BOM, tolerant fields, migration, backup, custom palette persist, save-on-change) | 3 | 1.5 | 0.5 | 1.5 | Small, fixes facts 5-7 and 4 |
| 5 | **Readable width layout inset** | 2.5 | 2 | 1 | 0.83 | Completes a persisted setting; touches layout + hit test |
| 6 | **R1b plan chrome** (+ strikethrough) | 3 | 3 | 1 | 0.75 | Fully plan-testable; visible WYSIWYG progress |
| 7 | **Outline panel** | 2.5 | 2 | 1 | 0.83 | Cheap headless feature |
| 8 | **Quick open / recent files** | 3 | 2 | 1 | 1.0 | Needs recent-files config; host listing |
| 9 | **DWrite pure half** (`Shaper`, UTF-16 map, fixture v2, style-aware metrics) | 3 | 3 | 1.5 | 0.67 | De-risks the real adapter |
| 10 | **Tabs / multi-document** | 4 | 4 | 2.5 | 0.62 | Big `App` refactor; product decision |
| 11 | **Images (local)** | 3.5 | 3.5 | 2 | 0.64 | Payoff needs a renderer |
| 12 | **Math / Mermaid** | 1.5 | 4 | 2.5 | 0.23 | Declare limitations |
| - | **Bring-up session** (needs a host) | 5 | 3 | 3 | 0.83 | Outranks everything when unblocked |

Ranked by ratio, #3 and #4 win; ranked by absolute impact, #1 and #2 do. Since
the program just spent a unit on settings, the two I would actually pick are:

1. **Settings surface + runtime switching** - without it, 027's runtime half
   (theme switch, `SaveConfig`, brush/font rebuild, dark mode) stays
   unobservable on Windows and every later settings feature waits on it.
2. **Bring-up readiness packet** - still the cheapest way to make the first
   Windows session produce data instead of surprises; the settings matrix in
   §5.2 slots straight into it.

If the program wants small wins instead of a UI unit, the pair **#3 + #4**
(link handling + status line, config v2 hardening) is the highest-ratio
sequence and leaves the settings sheet for after bring-up.

---

## 7. Open questions

1. Is a Windows host available this cycle? It decides whether the next step is
   the settings sheet, the packet, or a bring-up session.
2. Should `theme` default to `system` (follow the OS) or stay `light`?
3. Status line on by default? It changes every viewport test and golden.
4. Settings surface: painted sheet (testable, not accessible) vs native dialog
   (accessible, Windows-only, light in dark mode) - or both eventually?
5. Custom palette scope: import-only, a 12-role hex editor, or a full picker?
6. Is tabs in v1, or is one document per window enough for the first release?
7. Per-project config: needed, or is per-user enough?
8. DWrite bindings: `windows` crate vs hand-rolled vtables (after bring-up).
9. Font-size changes on large documents: debounce, or accept the full
   relayout?
10. Does `GetCharacterPlacementW` actually improve CJK/emoji/kerning over the
    current per-char GDI path? Probe before building the adapter.
