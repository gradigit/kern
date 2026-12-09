# KU-win-023 refinement ideas - after IME composition + DPI seam

Advisory brainstorm for the unit after IME composition and the DPI metrics seam. Nothing here is
committed scope. Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do
not do this), **Open** (needs evidence or a product decision).

What landed in KU-win-023: a source-anchored `Composition { range, text }` in `kern-view` with
set/update/commit/cancel commands, an underlined overlay paint piece (`CompositionPaint`), a
`composition_changed` flag on `EditOutcome`, `LayoutEngine::set_metrics` + `EditorState::set_metrics`
(caret source offset preserved, selection clamped, scroll re-clamped), `App::set_metrics` /
`Event::DpiChanged` / `Event::Composition`, and Win32 arms for `WM_IME_STARTCOMPOSITION` /
`WM_IME_COMPOSITION` / `WM_IME_ENDCOMPOSITION` / `WM_DPICHANGED` plus `WM_CHAR` swallowing while a
composition is live.

Still true after it:

- The Win32 host has **never run on a real Windows box**. Every `WM_IME_*` and `WM_DPICHANGED` path
  is type-checked for `x86_64-pc-windows-gnu`, never executed; no IME, no second monitor.
- Composition paints **one underlined run**: no per-clause attributes, no in-composition caret,
  no candidate-window placement policy, first visual line only.
- The find/replace fields still **cancel IME composition**: a CJK query cannot be typed there.
- `WM_CHAR` is guarded only while `state().composition().is_some()`; the guard ends at commit.
- DPI: font recreated and view re-laid out, but no manifest, no `WM_GETMINMAXINFO`, no
  multi-monitor validation, and the DPI change re-lays out the document twice (see §2.2).
- No packaging (manifest/icon/version/zip), no shell benchmark packet, no menu/status bar, no
  external-change watch, no autosave. Renderer is still GDI M0.

---

## 0. What must not regress

1. **Composition is an overlay, never a document edit.** The provisional string does not enter
   the buffer or the history; only commit edits, once, over the anchored range; cancel drops it;
   any document edit (including undo/redo) clears it. The seeded random test in
   `kern-view/tests/composition.rs` against a `String` reference model is the oracle.
2. **One undo step per commit**, restoring the pre-composition text and selection; a second
   commit is a no-op.
3. **Overlay geometry is derived, never stored.** `composition_paint()` recomputes from the
   current layout, so a wrap or metrics change moves it without touching the composition.
4. **The metrics seam is not an edit.** `set_metrics` keeps the caret's source offset (re-
   normalized against new wrap points/widgets), clamps the selection, re-clamps scroll, leaves
   history untouched, and always reports `layout_rebuilt` (an empty document repaints too).
5. **Per-monitor V2 awareness stays on**, and `WM_DPICHANGED` applies the suggested rectangle.
6. **`kern-view` stays `#![forbid(unsafe_code)]`.** IME/DPI host logic stays in `kern-shell`; app
   policy stays headless and tested.
7. **Both targets stay green**: host tests, `cargo check --workspace --target
   x86_64-pc-windows-gnu`, clippy `-D warnings` for both, fmt.

---

## 1. IME completeness

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Double-insert / key routing guard (1.1) | High | S-M | M | host message model | **Recommend first** |
| Composition over find fields (1.5) | High (CJK find) | M | M | child `EDIT` or strip overlay | **Recommend** |
| Per-clause underline `GCS_COMPATTR` (1.2) | Med | M | M | view paint segment model | **Option, after 1.1** |
| In-composition caret `GCS_CURSORPOS` (1.3) | Med | M | M | 1.2's segment model | **Option** |
| Candidate/composition window placement (1.4) | Med | S-M | M | real IME | **Option, bring-up** |
| `WM_IME_CHAR` / `WM_IME_SETCONTEXT` / `WM_IME_REQUEST` (1.6) | Med | S | M | real IME | **Recommend as part of 1.1** |
| TSF (1.7) | High long-term | L | H | bring-up evidence IMM32 is not enough | **Reject for v1** |

### 1.1 Double-insert and key routing (the landmine)

The current guard in `win32.rs`:

```rust
WM_CHAR => {
    if composition().is_some() { return 0; }
    ...
}
```

It is correct only while the composition is live. On `WM_IME_COMPOSITION` with `GCS_RESULTSTR`,
`App` commits the text and **clears** the composition; the IME then commonly delivers the same
text again through `WM_IME_CHAR` (which `DefWindowProcW` converts to `WM_CHAR`) or directly
`WM_CHAR`. The guard is now false and the text is inserted a second time. This is the classic
IME double-insert and it is exactly the case the 023 report lists as unverified.

The same gap exists for keys: only `WM_CHAR` is guarded, not `WM_KEYDOWN`/`WM_SYSKEYDOWN`. Keys
the IME does not consume still reach the editor keymap while composing. Enter is the dangerous
one: it inserts a newline, which is an edit, which clears the composition - then the IME result
string commits on top. Backspace can delete document text behind the overlay; arrows move the
caret away from the anchored composition. (Whether a given IME consumes these keys first is
**Open** until a real IME is in front of it; the guard should not depend on that answer.)

Recommended shape:

- A host-level `ime` state machine, not ad-hoc checks: `Idle`, `Composing`, `SwallowResult(n)`.
  On a result-string commit, enter `SwallowResult` for the next text message(s); a
  `WM_IME_CHAR`/`WM_CHAR` in that state is dropped and the state returns to `Idle`.
- Handle `WM_IME_CHAR` explicitly and return 0, so `DefWindowProcW` never converts it to
  `WM_CHAR` behind the app's back.
- While `Composing`, route `WM_KEYDOWN`/`WM_SYSKEYDOWN` to `DefWindowProc` (the IME's business)
  rather than to the editor keymap, except keys the app must own (`Ctrl+F`, `Ctrl+S`, `Esc` to
  cancel is debatable - the IME usually owns Esc).
- Keep it a pure, headless-testable translator: a function from `(message kind, payload, state)
  -> (dispatch: Option<Event>, swallow: bool, next_state)`, unit-tested with sequences such as
  `[Start, Update("あ"), Result("あ"), IMEChar('あ')]` and the same with `WM_CHAR`, asserting
  exactly one insert. That is the same design that made the keymap testable.

### 1.2 Per-clause underline (`GCS_COMPATTR`)

`WM_IME_COMPOSITION` can carry `GCS_COMPATTR`: one byte per UTF-16 unit of the composition
string (`ATTR_INPUT`, `ATTR_CONVERTED`, `ATTR_TARGET_CONVERTED`, `ATTR_TARGET_NOTCONVERTED`,
`ATTR_INPUT_ERROR`, `ATTR_FIXEDCONVERTED`). A Japanese IME shows the input clause, the converted
clause and the selected candidate clause differently; today all of it is one thin underline.

- Extend the view's paint model from one `CompositionPaint` to a list of segments
  (`text`, `x`, `width`, `clause: Input | Converted | Target | Error`), each mapped to a
  `Style::Composition { clause }`; the GDI painter draws a thin underline for input, a thick or
  double underline for converted/target, and the target clause with an inverted/selected
  background.
- Keep the attribute bytes in the **host translation**, not the view: the view takes semantic
  clauses, so a TSF backend can feed the same model later.
- Do not forget `GCS_COMPREADSTR` vs `GCS_COMPSTR`: paint `COMPSTR` (the display string); the
  reading string is only for the IME's own window.
- Headless tests: synthetic clause arrays -> expected segments and x/width; commit still
  inserts the whole final string once.

### 1.3 In-composition caret (`GCS_CURSORPOS`)

`GCS_CURSORPOS` is the caret position inside the composition string, in UTF-16 units. The IME
moves it with arrows while composing. Today the document caret stays wherever it was (the
selection head at composition start) while the overlay is painted at `range.start`, so the caret
can be far from the text it is supposedly editing.

- Add `cursor: Option<usize>` (UTF-16 offset) to `Composition`, updated from `GCS_CURSORPOS`.
- Paint the composition caret inside the overlay at `x + advance(text[..cursor])`, and hide or
  park the document caret while a composition is live (the overlay owns the caret).
- Clamp the offset to the composition length and to a char boundary (a UTF-16 offset can split a
  surrogate pair; the display map's surrogate-safe clamping is the precedent).
- Headless test: cursor offsets 0..len map to monotone x; commit/cancel restores the document
  caret.

### 1.4 Candidate and composition window placement

`position_composition_window` uses `ImmSetCompositionWindow` with `CFS_POINT` at the caret,
called only on `WM_IME_STARTCOMPOSITION` and `WM_IME_COMPOSITION`. Gaps:

- The **candidate window** is a separate object: `ImmSetCandidateWindow` with a `CANDIDATEFORM`
  (`CFS_CANDIDATEPOS` and/or `CFS_EXCLUDE` with `rcArea` = the caret line) is the explicit way to
  keep the candidate list next to the caret and off the line. Many IMEs follow the composition
  window automatically, but not all.
- Reposition on more than IME messages: scroll, resize, find-strip open, font/DPI change while
  composing all move the caret. A cheap policy is to reposition whenever a paint happens with a
  live composition (or on the events that can move the caret).
- Use `CFS_POINT | CFS_EXCLUDE` so the IME knows the line rectangle, not just a point.
- Coordinates are client coordinates and must subtract scroll (already done); the IME window's
  own DPI scaling after a monitor move is **Open**.

### 1.5 Composition over the find fields

`App::handle_composition` cancels composition whenever the find bar has focus, because the fields
are plain strings. Consequence: a CJK user cannot type a CJK query or replacement at all - the
find bar works only for text they can produce without an IME. That is a real v1 defect, not a
detail.

Options:

- **A. Route composition into the find field string (Recommended interim).** `FindBar` already
  owns `state.query().text` and `replace`; keep a provisional composition overlay for the focused
  field, paint it in the strip (the strip painter already draws plain text), commit by inserting
  into that string. Reuses the view's composition model as policy, no child window.
- **B. Child `EDIT` control for the find fields (the real fix).** Native IME, caret, clipboard,
  selection and context menu for free; costs focus routing, subclassing for Enter/Escape/Tab, and
  a Windows box to validate. The 022 ideas already ranked it as a later unit.
- **C. Keep cancelling until B.** Honest but leaves CJK find broken for the whole interim.
- **Call:** A now if the next find work happens before bring-up; otherwise fold it into B. Do
  not ship v1 with C.

### 1.6 The rest of the IME message set

- `WM_IME_SETCONTEXT`: when the app draws its own composition, mask
  `ISC_SHOWUICOMPOSITIONWINDOW` out of `lParam` (keep the candidate UI). Today the IME's own
  composition window and the app's underline can both show.
- `WM_IME_REQUEST`: some IMEs ask `IMR_CARET` for the caret rectangle (screen coordinates) to
  place their UI. Returning the caret rect is the documented contract; today it falls to
  `DefWindowProc`.
- `WM_IME_NOTIFY`: `IMN_SETOPENSTATUS` / `IMN_OPENCANDIDATE` etc. for a future language/IME
  status indicator; no action needed now.
- `WM_UNICHAR`: not handled; tools that send it would be dropped. Rare - **Open**.
- Dead keys: `WM_DEADCHAR` is not handled, but the composed character normally arrives as
  `WM_CHAR` afterwards, so German/French dead keys probably work; AltGr is already the reason
  `key_from_vk` only maps Ctrl/Alt chords. Verify in bring-up.
- Focus loss: `handle_focus` seals history but leaves a composition live. Decide the policy -
  cancel on focus loss (simple, matches "the IME context is gone") or let the IME's
  `WM_IME_ENDCOMPOSITION` decide. Leaving a stale composition that can commit later is the worst
  option.

### 1.7 TSF later

IMM32 is enough for a v1 if a real IME behaves. TSF (`ITfThreadMgr`, `ITfDocumentMgr`,
`ITfContext`, edit sessions) is the modern path and some IMEs/TIPs expect it, but it is a large
unit that would touch app composition, key handling and candidate UI. Keep the semantic model
(`range`, `text`, clauses, cursor) backend-neutral so a TSF feed is an adapter, and **Reject TSF
for v1** unless bring-up shows a mainstream IME failing under IMM32.

---

## 2. DPI

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Manifest + awareness fallback (2.1) | Med-High | S | S | packaging | **Recommend with packaging** |
| Coalesce `WM_SIZE` + `WM_DPICHANGED` (2.2) | Med | S | S | - | **Recommend** |
| `WM_GETMINMAXINFO` scaling (2.3) | Low-Med | S | S | - | **Ride along** |
| Font/DCT lifetime + `MulDiv` (2.4) | Med | S | M | - | **Ride along** |
| Fractional scaling + multi-monitor validation (2.5) | Med | M | M | Windows hardware | **Bring-up** |
| IME window under DPI (2.6) | Med | S | M | real IME | **Bring-up** |

### 2.1 Manifest and awareness

`run()` calls `SetProcessDpiAwarenessContext(PerMonitorV2)` and ignores the result. That works on
Windows 10 1703+, but a manifest is still the right home for it:

- `dpiAwareness` = `PerMonitorV2` (with `dpiAware` = `true/pm` as the fallback for older builds);
- `longPathAware` (the open/save dialogs and std fs paths benefit);
- `supportedOS` GUIDs (affects version checks and common dialogs);
- no dependency on the first line of `main` running before any window is created.

If the call fails (awareness already set by a manifest, or an old OS), the process stays
DPI-unaware/system-aware and `GetDpiForWindow` returns the wrong scale - every font, caret and
hit-test silently wrong at 150%. At minimum check the result and fall back to
`SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE)` / `SetProcessDPIAware`, or surface a
one-time warning. The manifest itself belongs to packaging (§3.2).

### 2.2 `WM_DPICHANGED`: one re-layout, not two

The arm calls `SetWindowPos` first. That synchronously sends `WM_SIZE`, which dispatches
`Event::Resize` and re-lays out the whole document with the **old** metrics. Then the font is
recreated and `App::set_metrics` re-lays out again with the new metrics. On the 3.8 MB fixture a
full layout is ~230 ms (wiki S12/S14), so a monitor move can cost two of those before the first
paint.

Options:

- Apply font + metrics first (the new DPI is already in `wParam`), then `SetWindowPos`, so the
  resize re-wrap is the only full pass after metrics - still two passes, but the second is the
  width change.
- Or stash `pending_dpi` and `pending_resize` exactly like `in_size_move`, and settle once at
  the end (one metrics pass + one width pass, or a combined "set metrics and size" command).
- Add `GdiFont::new_at(hwnd, dpi)` using the authoritative `wParam` instead of re-querying
  `GetDpiForWindow` - one less assumption to validate.
- Headless test: model `[DpiChanged, Resize]` at the app level and assert the final layout is
  fresh and the caret preserved; count layout syncs in the host adapter if the coalescing lives
  there.

### 2.3 `WM_GETMINMAXINFO`

Not handled at all. There is no minimum window size today, so nothing is broken yet - but the
first minimum size added for UX will be in physical pixels and must be scaled by the window DPI
(or the window becomes unusable at 200%). Add the arm now with a DIP-defined minimum
(`MulDiv(dip, dpi, 96)`) and a unit test for the scaling helper. Cheap, and it prevents a
classic DPI bug.

### 2.4 Font and GDI object lifetime

The lifetime itself is sound: `GdiFont` owns one memory DC and three `HFONT`s through
`Rc<FontInner>`, `Drop` restores the previous object and deletes everything, and `GdiMetrics`
clones keep the DC alive. On `WM_DPICHANGED` the host replaces `host.font` and the app's metrics,
so the old inner drops when the last clone goes. Two small holes:

- `GetTextMetricsW`'s return value is ignored; a failure leaves line height 0 and an invisible
  editor. Check it and fall back (or report).
- `FONT_HEIGHT * dpi / 96` is integer truncation; use `MulDiv(FONT_HEIGHT, dpi, 96)` for the
  Win32 rounding idiom. At the common scales (125/150/175/200%) 16 px happens to divide evenly,
  but a user font size later will not.
- The find strip text uses the editor font; a separate UI font from
  `SPI_GETNONCLIENTMETRICS` is the eventual polish.

### 2.5 Fractional scaling and multi-monitor

GDI metrics are integer-ish (`TEXTMETRICW` heights are integers), so at 125/150% the layout is
correct but the glyphs are GDI-hinted; DirectWrite is where fractional quality comes from.
Multi-monitor is the real unknown: per-monitor V2 + `WM_DPICHANGED` should be enough, but nothing
has been run with two monitors. Bring-up matrix: drag across 100% <-> 150% <-> 200% monitors with
(a) a long wrapped document, (b) the find strip open, (c) a selection and a composition live,
(d) the scrollbar thumb mid-document; check caret, strip rows, hit testing, IME window and
scrollbar after each move.

### 2.6 IME window under DPI

The IME composition/candidate windows are positioned in client coordinates from the caret. After
a DPI change the caret moves and the IME window can stay at the old physical position until the
next composition message. Reposition on `DpiChanged` while composing (and on scroll/resize, §1.4).
Real-IME validation only.

---

## 3. The remaining big units

### 3.1 Renderer R1 (GDI) and DirectWrite/D2D R2

The paint plan is renderer-neutral, which is the right seam; the GDI backend is the weak part.

R1 (GDI, executable here, judged on Windows):
- Cache the back buffer (`CreateCompatibleDC` + bitmap are recreated on **every** `WM_PAINT` in
  `paint_frame`); recreate only on client-size change.
- Cache brushes and the selected font instead of creating/deleting solid brushes per frame.
- Advance cache for non-ASCII: `GdiMetrics::advance` calls `GetTextExtentPoint32W` per char, and
  `line_runs` measures every visible char per paint. A per-font `HashMap<char, f32>` (or a
  per-codepoint array) cuts both layout and paint cost.
- Paint plan chrome as plan data, not painter branches: code-span backgrounds, quote bars,
  table rules, list bullets if they are not already text. Today only text, selection, hits,
  caret, composition and the find strip are painted.
- Baseline-correct text placement: the plan carries `baseline`, but the painter draws at the
  line top; fine for one font, wrong once runs have different fonts.
- Clip runs to the viewport and the find strip, and draw composition segments (§1.2).

R2 (DirectWrite/D2D, the stack decision in `wiki/windows-rewrite.md`):
- Shaping (clusters, font fallback, itemization) belongs in the layout/plan builder, never the
  painter. Split it: (a) DWrite metrics + fallback in `kern-layout`, (b) D2D painter over the
  same plan, (c) swap chain / dirty rects / glyph atlas for the performance claim.
- Do it after one Windows session judges the GDI output: the GDI M0 is good enough to find real
  bugs, and a D2D rewrite before that risks fixing the wrong things.

### 3.2 Packaging

The release is a raw `cargo` binary: no `build.rs`, no `.rc`, no manifest, no icon, no version
info, `WNDCLASSW.hIcon` is null. Concretely:

- `windows/crates/kern-shell/build.rs` embedding a `kern.rc`: icon, `VERSIONINFO` from
  `CARGO_PKG_VERSION`, and `kern.manifest` (PerMonitorV2 + longPathAware + supportedOS).
- Gate resource compilation on `CARGO_CFG_TARGET_ENV == "msvc"`: this Linux box has no
  `windres`, so the GNU cross-check must stay resource-free while CI's MSVC release build embeds
  it. (`embed-resource`/`winresource` is a dependency-policy decision; a hand-rolled `.rc` is
  enough.)
- Icon: the repo has `KernApp/Resources/Assets.xcassets/AppIcon.appiconset/icon_{16,32,64,128,256,512,1024}.png`
  but no `.ico`. Generate a multi-size `.ico` (16/32/48/64/128/256) once, check it in under
  `windows/assets/`, and document the command; do not add an image dependency to the build.
- `windows.yml` builds the release exe but uploads nothing: add a portable zip artifact
  (`Kern.exe` + README + LICENSE) and a SHA-256 line. WinGet after the first release; Inno Setup
  when associations/start menu matter; MSIX only when auto-update is real. Unsigned until a
  certificate exists - say SmartScreen will warn in the release notes.
- Write `windows/README.md` (build, run, test, smoke, bench) and `windows/benchmarks/README.md`.

### 3.3 Benchmark harness + artifact packet

`kern-bench` is already the claim-safe harness over the portable core, but the shell has no
benchmark and there is no archive.

- Add shell-level rows: `set_metrics` full re-measure on the 3.8 MB fixture, composition paint
  with a long CJK string, paint-plan build with the find strip open, find/replace rows from 022.
- `KERN_LATENCY_LOG=<path>` in the host: timestamp at input dispatch -> `EndPaint`, one CSV row
  (`input_to_paint_us, paint_us, lines, bytes, dpi`), off by default.
- `windows/scripts/bench-windows.ps1`: release build, `kern-bench --json --save-baseline`, then
  `--baseline`; record OS build, CPU, RAM, DPI, power plan, VM/battery; write
  `windows/benchmarks/<timestamp>-<host>/{MANIFEST.md, environment.json, core.json, shell.csv,
  console.log}`.
- Claim rules: never compare across machines/sessions/DPI; pin commit + fixture hash + release
  profile; p50/p95/p99 with N >= 50 for published numbers; no CI perf gating on shared runners.
- Fix the known flaky `kern-bench cli_contract` test with a huge `--threshold` in a small
  harness-maintenance change (documented in `.swarm/program.md`).

### 3.4 Bring-up validation checklist

`windows/scripts/smoke-windows.ps1` launches, sleeps 3 s and closes; CI never runs it. Improve it
to wait for `MainWindowHandle != 0`, assert the title `stress-test.md - Kern`, close, expect exit
0; add an opt-in `-UiSmoke` (AppActivate + SendKeys + clipboard round-trip + Ctrl+S + clean
title) and a `-Matrix` checklist mode. The first run must be the **release** binary (debug opens a
console by design).

The first-session matrix (extends 022 §3):

- Launch: dialog vs argv, title, resize/maximize, wheel/scrollbar, focus caret, Alt+Tab.
- Editing: ASCII, astral surrogate pair, Backspace/Delete/Enter, AltGr layout (German).
- Selection/clipboard: click/drag/double/triple, drag autoscroll, copy/cut/paste vs Notepad.
- Files: UTF-16 LE and CRLF round-trip, dirty title, close save/discard/cancel, Ctrl+S untitled.
- Find/replace: Ctrl+F/H, Tab between fields, Enter, Alt+R/Alt+A, truncation refusal, one undo,
  resize with one and two rows at 100% and 150%.
- IME (per installed IME - Japanese MS-IME, Korean, Chinese Pinyin, Vietnamese if available):
  type, convert, per-clause display, candidate window position, commit, cancel, Esc, Backspace,
  Enter, arrow inside composition, composition over a selection, composition at a wrap boundary,
  composition while scrolled, focus loss, and typing a CJK query into find.
- DPI: 100/150/200% monitors, cross-monitor drags with the find strip open and a composition
  live; `WM_GETMINMAXINFO` after a minimum size exists.
- Scale: 3.8 MB fixture open/type/find/replace times.
- Packaging: icon in taskbar/Explorer, version info, manifest (`mt.exe -inputresource:Kern.exe`),
  zip contents and hash.

Record results (pass/fail + screenshot/log) in the unit report. Nothing host-side can be trusted
before this runs.

---

## 4. Genuinely usable Windows v1: settings, theme, outline, images, math, mermaid

| Feature | Where the Windows build stands after 023 | v1 call |
|---|---|---|
| IME | Composition model exists; double-insert unguarded; no clauses/caret/candidate policy; find fields cancel | **v1 blocker**: fix §1.1 + §1.5, validate on real IMEs |
| DPI | `WM_DPICHANGED` re-lays out; no manifest/minmax/multi-monitor proof | **v1 blocker**: manifest + bring-up matrix |
| Data safety | No external-change watch, no autosave/crash recovery | **v1 blocker**: an editor that loses work is not usable |
| Menu/status | No menu at all; find is Ctrl+F only | **Near v1**: discoverability of Open/Save/Find/Undo |
| Theme/dark mode | Fixed light `Theme` in `gdi.rs` | **Near v1, cheap**: dark mode is expected on Windows |
| Settings | Nothing persists | **Defer the dialog**; a minimal `%APPDATA%\Kern\config.toml` (font size, theme) once a second setting exists |
| Find strip | Painted rows, no child `EDIT`, no IME | **Near v1**: child `EDIT` (or §1.5 A) |
| Outline | No panel | **Not v1**: needs a panel/splitter and a heading model |
| Images | Widgets paint `U+FFFC`; no decode/paint | **Not v1 as rendering**: decide the placeholder policy (alt text) now so pasted images are not silent boxes |
| Math | No math engine | **Not v1**: paint source/placeholder; a TeX-subset engine or image fallback is a separate project |
| Mermaid | Needs a JS runtime or a Mermaid renderer | **Reject for v1**: contradicts the no-WebView identity or drags in a huge dependency |

The features users touch every minute are typing (IME), text size (DPI), file safety and a
find bar they can click. Decorative rendering is where the Windows build can be honestly behind.

---

## 5. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance of subtle bugs or
rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Packaging + manifest** (icon, version, zip, CI artifact) | 4 | 2 | 1 | 1.33 | Executable this cycle; declares PerMonitorV2; makes bring-up real |
| 2 | **Bring-up validation** (smoke matrix + checklist + fixes) | 5 | 2 | 2 | 1.25 | The top risk; needs Windows hardware |
| 3 | **Benchmark harness + artifact packet + flaky fix** | 3 | 2 | 1 | 1.00 | Backs every claim; script + docs |
| 4 | **Dark theme + minimal settings file** | 3 | 2 | 1 | 1.00 | Cheap user-visible polish |
| 5 | **IME/DPI host hardening** (§1.1, §1.5, §2.2, §2.3) | 4 | 2 | 3 | 0.80 | Fixes the double-insert landmine and CJK find; partly headless |
| 6 | **Renderer R1 (GDI)** - back buffer, advance cache, chrome | 4 | 3 | 2 | 0.80 | Needs a Windows screen to judge |
| 7 | **Data safety** - external change watch + autosave/crash recovery | 4 | 3 | 2 | 0.80 | v1 blocker; mostly headless |
| 8 | **Menu bar + status bar** | 3 | 3 | 1 | 0.75 | Discoverability |
| 9 | **Child `EDIT` find strip** | 3 | 2 | 3 | 0.60 | Focus routing; do it on Windows |
| 10 | **IME completion** - clauses, cursor, candidate window | 3 | 3 | 3 | 0.50 | After bring-up evidence |
| 11 | **DirectWrite/D2D renderer R2** | 4 | 5 | 4 | 0.44 | The stack decision, but a big rewrite; after GDI judgement |
| 12 | **Regex + templates** | 2 | 3 | 3 | 0.33 | New dependency; product call |

### Recommended next 2

1. **Packaging + manifest.** It is the highest-ratio unit that can be finished without Windows
   hardware: icon from the existing appiconset PNGs, `build.rs` gated to MSVC, version info,
   PerMonitorV2/longPathAware manifest, zip + SHA-256 artifact in `windows.yml`, and
   `windows/README.md`. It turns every later bring-up from "run a cargo binary" into "run the
   app" and is the natural home for the DPI manifest.
2. **Bring-up validation** the moment a Windows box or VM is available. It has never happened,
   and 023 added more unrun host code (`WM_IME_*`, `WM_DPICHANGED`). If no Windows hardware can
   be had this cycle, substitute **IME/DPI host hardening** - the double-insert guard, find-field
   composition and DPI re-layout coalescing are the parts of bring-up that can be designed and
   tested headlessly now.

The benchmark packet and dark theme are good small units after those; data safety should not slip
past v1.

---

## 6. Open questions

1. Which IMEs will be validated (Japanese MS-IME, Korean, Chinese Pinyin, Vietnamese Telex), and
   is a Windows box/VM with a CJK IME available?
2. Does a real IME send `WM_IME_CHAR`, `WM_CHAR`, or both after `GCS_RESULTSTR`? (The guard must
   not depend on the answer; the test should pin all three sequences.)
3. Should Enter/Backspace/Escape during composition be left entirely to the IME, or does the app
   need any of them (Escape to cancel)?
4. Composition on focus loss: cancel or let the IME finish?
5. Find-field IME: interim in-strip composition (A) or wait for the child `EDIT` (B)?
6. Manifest now, or keep the runtime `SetProcessDpiAwarenessContext` call and only add the
   manifest with packaging? (Packaging is the recommended home.)
7. DPI validation: real second monitor, VM with two virtual monitors, or only simulated
   `WM_DPICHANGED` in tests?
8. DirectWrite timing: is GDI good enough until a Windows session judges it, or does CJK fallback
   force DWrite earlier?
9. v1 scope: is dark mode required? Is a menu bar required, or are keyboard shortcuts enough?
10. Does any of §1.1's key-routing change need a view-level policy (e.g., "composition blocks all
    editing commands") rather than host-side swallowing?
