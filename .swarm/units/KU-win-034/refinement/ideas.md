# KU-win-034 refinement ideas - after the bring-up readiness packet

Advisory brainstorm for what follows the readiness packet. Nothing here is
committed scope; line numbers are from the tree at the time of reading.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject**
(do not do this), **Open** (needs evidence or a product decision).

What 034 built (per the build report): an opt-in `LatencyLog` with a closed
phase enum and bounded rotation, app-phase instrumentation with a differential
test, a headless `shell-bench` with four rows and full environment provenance, a
benchmark packet (`README.md` + `CLAIMS-TEMPLATE.md`) with claim rules, and a
rewritten `BRING-UP.md`. The tree is uncommitted as of this reading
(`git status`: 034's files are still untracked/modified; the last commit is
KU-win-033).

Paths below are relative to `windows/crates/` unless they start with `windows/`.

---

## 0. Facts found while reading (they shape every section below)

1. **Windows CI already runs the code on Windows.** `.github/workflows/windows.yml`
   does `cargo fmt`, clippy, `cargo test --workspace --exclude kern-bench`,
   the GNU cross-check, a release build and packaging on `windows-latest`.
   "The Win32 host has never run on Windows" means the **interactive host** -
   window creation, GDI paint, input, IME, DPI, clipboard, dialogs - not the
   crate: unit tests and the release build do run on a real Windows kernel.
   Claims must keep that distinction: CI is not an observation of the GUI.
2. **The latency log stops at the app boundary.** The host attaches it at
   startup (`win32.rs:755-759`), and `App::paint_plan` records the plan as
   `decoration` (`app.rs:3603-3608`), but `paint_frame` (`win32.rs:701-731`) -
   `FillRect`, `GdiPainter::paint`, `BitBlt` - carries no timing.
3. **`Phase` is a closed enum of seven variants** (`latency.rs:66-107`). Adding
   `paint`/`present` touches `ALL`, `name`, the docs, the enum test and the
   phase list in `windows/BRING-UP.md` section 14. The CSV column is a string,
   so the file format itself does not change.
4. **The DirectWrite pure half does not exist.** `kern-layout` has only
   `shape` (`metrics.rs:128`) and `ShapedRun` (`metrics.rs:173`); there is no
   `shape_styled`, `ShapeStyle`, `clusters_from_utf16`, `dwrite.rs` or
   `fallback.rs` (grep over `windows/crates` finds none of them).
5. **The overlay has no arbitrary selection and drops the mouse.** `ListOverlay`
   has `select_first`/`select_last` only (`overlay.rs:269-277`); `move_by`
   wraps, `move_page` clamps. In the Picker arm of `handle_event`
   (`app.rs:1526-1548`) `Event::Mouse`, `Event::Wheel` and `Event::ScrollBar`
   fall into `_ => {}` even though the modal router sends them there. The
   geometry the hit test needs already exists: `overlay_layout`
   (`app.rs:3469`) and `window_start` (used by the painter at `app.rs:3535`).
6. **There is no `Event::New`.** `Action::ALL` is 11 commands
   (`commands.rs:75-85`) - open, save, save as, find, replace, quick open,
   outline, settings, clear recents, close picker, quit - and no key produces a
   new-document action.
7. **Config v1 has no custom colors.** Fields are `version`, `theme`,
   `font_size`, `tab_width`, `readable_width`, `recent_files`
   (`config.rs:86-107`); `ThemeChoice::Custom` resolves to the light palette
   (`theme.rs:197-206`) and nothing stores custom colors.
8. **`shell-bench` is headless by construction** (`MEASUREMENT_MODE` =
   `headless-mock-metrics`, four rows), with no reader for the latency CSV.
9. **The release exe has no console.** `main.rs:7` sets
   `windows_subsystem = "windows"` outside debug builds, and there is no panic
   hook in `win32.rs`: a panic in a release bring-up would vanish. The debug
   build keeps the console.
10. **The packet's open questions are still open** (build report, "Open
    questions"): GDI paint/present instrumentation now or in-session; a shared
    canonical probe script; a host latency-backed bench row; and whether
    `shell-bench` should refuse to call a run claim-safe below 50 samples.

## 0.1 What must not regress

- **Latency privacy and overhead.** Static names and a closed phase enum only;
  the disabled path is one branch and reads no clock (`app.rs:1487-1489`); the
  file stays bounded by rotation; the differential test keeps log-on and
  log-off behavior identical.
- **Headless numbers are never Windows claims.** `shell-bench`/`kern-bench`
  reports carry their fixture hash, machine and mode; the packet's claim rules
  are the gate.
- **One overlay slot.** Quick open, the outline and the palette stay pages, and
  modal precedence (sheet > overlay > find > editor) stays.
- **Accept closes first, then acts** (`ListOverlay::accept`).
- **One paint window.** If a hit test is added, it must use the same
  `window_start` as the painter, or clicks and rows drift.
- **One command dispatch.** `Action` stays exhaustive with unique round-trip
  ids, and a displayed chord stays the dispatched chord.
- **No data-loss regressions** in save, close, encoding or the save-point dirty
  flag while any of this lands.

---

## 1. The remaining v1 work, item by item

### 1.1 DirectWrite pure half

The split is unchanged from KU-win-033's refinement section 2; none of its
facts moved. Restated as a decision rather than a repeat:

| Option | Scope | Linux-provable | Verdict |
|---|---|---|---|
| A. Both halves now | style seam + UTF-16 converter + fixtures + fallback | yes, with synthetic fixtures | **Option** if the session is far away |
| B. (a) now, (b) after the session | style seam; converter once real clusters are recorded | (a) fully | **Recommend** |
| C. Wait for the bring-up | nothing now | - | **Option** if a host is imminent |
| D. Skip, declare GDI monospace | update the limitation list | - | **Recommend** if shaping is not a v1 identity requirement |

Why B rather than A: half (b)'s fixture has a `source: synthetic | recorded`
field precisely because synthetic fixtures encode our assumptions about
DirectWrite's cluster output. The first Windows session can record real
clusters (a `#[cfg(windows)]` recorder, type-checked here) - building the
converter before that means guessing the input contract. Half (a) has no such
dependency.

Half (a), the exact change: a `ShapeStyle { Regular, Bold, Italic, BoldItalic,
Code }` with `from_set` (CODE wins, then STRONG|EMPHASIS; LINK/AUTOLINK/
STRIKETHROUGH/MARKER are paint, not metrics); a defaulted
`TextMetrics::shape_styled(text, style)` whose default ignores the style and is
exactly `shape`; layout threading the `StyleSet` it already has through
`push_text_atoms`; and `CachingMetrics` keyed by `(ShapeStyle, String)` - the
sharp edge - with `shape(text)` delegating to `shape_styled(text, Regular)` and
a miss calling `inner.shape_styled`, never `inner.shape` (or a styled-only
backend is bypassed).

Half (b): `clusters_from_utf16(text, &[Utf16Cluster], total) -> Result<ShapedRun,
ShapeError>` with the boundary map (a boundary inside a multi-unit char snaps to
its end), drop-empty/sort/merge-overlap, gap attachment, full validation
(`NoClusters`, `TotalTooSmall`, `InvalidRun`, ...), and no reordering (RTL stays
logical). Converter fixtures are a separate version-1 JSON document from the
layout `MetricsFixture`; the fallback table is a **test oracle**, never runtime
truth.

Acceptance: the whole existing layout/golden corpus passes unchanged with
`Regular` (the regression gate); a `StyledMockMetrics` proves wrapping, caret
stops and hit testing consume the style; the cache differential proves two keys,
two hits, capacity eviction; the converter passes the 033 matrix (ASCII,
combining, ligature, kerning, ZWJ, astral, split surrogate, CJK, zero advance,
gap, overlap, unsorted, duplicate, empty, non-finite, past-end, Hebrew/Arabic);
the fixture loader rejects unknown fields and other versions; the fallback
ranges are sorted, non-overlapping and non-empty.

What Linux still cannot prove: DWrite's real cluster semantics, glyph
advances, COM, the recorder. That is one Windows session's work, not a design
unit.

### 1.2 Overlay mouse rows (shared across the three pages)

The pickers are the main navigation surface and they are keyboard-only. This
is one unit for quick open, the outline and the palette because the row model
is the same `ListOverlay`.

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Keyboard only | Today | 0 | **Reject** as the final state: a user will click |
| B. Click selects, release accepts | Down on a row selects, Up over the same row accepts, click-away cancels, wheel moves clamped | ~1 unit for 3 pages | **Recommend** |
| C. Down runs immediately | One event, no pairing | tiny | **Reject**: an accidental press runs `Quit` |
| D. Hover highlight | Needs `MouseKind::Move`, which the host never sends | host + app | **Option** after bring-up |
| E. Wheel scrolls | Needs clamped movement; the list is at most 10 rows | tiny | **Option**, fold into B |

Design for B, grounded in the current code:

- Add `ListOverlay::select(position)` (clamped into `filtered`, no-op when
  empty) and `move_clamped(delta)`; `move_by` keeps wrapping for keys.
- In the Picker arm (`app.rs:1532-1543`), route `Event::Mouse` and
  `Event::Wheel` to a new `handle_overlay_mouse`; the sheet keeps dropping them
  (modal precedence unchanged).
- Hit test with `overlay_layout()`: row index
  `((y - rect.y - OVERLAY_PADDING - header_height) / row_height).floor()`, valid
  only in `[0, visible_rows)`; the filtered position is
  `window_start(selected, filtered, visible_rows) + row` - the **same**
  `window_start` the painter uses (`app.rs:3535`), so a scrolled list maps
  correctly and can never drift.
- `Down` inside a row selects; `Up` accepts only when the pointer is still over
  the selected row; `Down`/`Up` outside the panel cancels on Down only;
  header/footer clicks are no-ops; `DoubleClick` accepts.
- Wheel: `move_clamped(±3)` (not wrapping, not a page step).

Tests: click row 3 selects it; Down row 3 + Up elsewhere does not accept;
Down+Up on one row dispatches (use `Settings`, then close the sheet);
click-away cancels; wheel clamps; header click is a no-op; the document is
never edited while the overlay is open; the same suite runs against all three
pages through one helper. The find strip's fields are app-drawn and stay
keyboard-only - a separate gap, not this unit.

### 1.3 Custom palette persistence

The gap named "custom palettes are not persisted" is really "there is no
custom palette editor". Persistence without a producer is dead config.

| Option | What lands | Verdict |
|---|---|---|
| A. Leave it; declare "no custom theme editor" | one honest limitation line | **Recommend** for v1 |
| B. Persist colors with no producer | config field nothing writes | **Reject**: dead until an editor exists |
| C. Persist + document hand-editing `config.json` | additive `theme_colors: Option<ThemeColors>`, applied by `SettingsChanged` | **Option** only if a user asks |
| D. Theme editor in the settings sheet | color rows, per-role editing, apply/persist | **Reject** for v1; post-bring-up |
| E. Cycle built-in themes from the palette | `Action::CycleTheme`, no custom colors | **Option**: a small win, independent |

Also remove the current surprise: cycling the theme reaches `Custom`, which
paints light. Either hide `Custom` from the cycle until an editor exists or
document it in the sheet. If C is ever done: additive field with `serde(default)`
(no version bump - the `recent_files` precedent), per-field fallback on invalid
colors, normalization before save, and the read-only newer-version rule stays.
Tests: round-trip, partial colors, invalid colors, an older build ignoring the
key, a newer build staying read-only.

### 1.4 New document command

Today the app starts untitled and opening replaces the buffer; there is no way
back to a blank document without restarting. This is a small file-lifecycle
unit, not a limitation worth shipping.

Design:

- `Event::New`; `Discard::New` (the `Discard` enum has only `Open(PathBuf)`
  today); the confirmed answer `Event::NewDiscarding`, mirroring
  `OpenDiscarding`. Alternative: generalize `Discard`/confirmation into one
  "pending action" - more churn, decide in the unit.
- `Action::New` + `ShellAction::New` + Ctrl+N in the keymap + a palette row
  (always available; not gated on read-only config).
- Reset: `path = None`, default `FileMeta` (UTF-8/LF), `original_bytes = None`,
  `repaired`/`repair_warned` false, `saved_text = ""`, `dirty = false`,
  `pending_save = None`, `close_after_save = false`, find closes, picker
  cancels, `drag_anchor = None`, Latin-1 cache cleared, status message cleared,
  title and scrollbar effects reported, fresh undo history, config and recents
  untouched.
- **Refactor `open_decoded` into `install_document(path: Option<PathBuf>, ...)`**
  so New and Open share one install path - the dirty/save-point invariants then
  live in one place instead of two.
- One real design decision: New while a save is in flight. `open_decoded`
  currently clears `pending_save`; silently dropping a write is worse than the
  Save As queue (`next_path`). Either queue New behind the pending save or
  refuse it with a message - and test whichever is chosen.

Tests: dirty → `ConfirmDiscard(New)`; discard → clean untitled; save → New only
after `Saved`; cancel keeps the document; New from a saved file resets
title/status/meta; undo after New does not cross documents; New under the
sheet and under a picker behaves like Open (document shortcuts stay live);
recents unchanged; a save after New writes UTF-8/LF.

Scope note: Ctrl+N clears the buffer in this one-document-per-window app. A new
window is host work (and would be the tab unit's problem); document that.

### 1.5 GDI paint/present instrumentation (and a latency report reader)

| Option | Rows | Verdict |
|---|---|---|
| A. Leave it | plan is already `decoration` | **Reject** as the final state: the host cost is the one number Linux cannot get |
| B. `Phase::Paint` + `Phase::Present` | around `GdiPainter::paint` (+`FillRect`) and `BitBlt` | **Recommend** |
| C. One `Phase::Frame` total | plan+paint+present | **Option**: derivable by summing B |
| D. `Phase::Message` around WndProc | every message | **Reject**: noise; `event` already covers the dispatch |

Mechanics: extend `Phase` (`latency.rs:66-107`) with `Paint`/`Present`,
`ALL`, names and the enum test; record in `paint_frame` (`win32.rs:701-731`)
around the painter and the blit. The log lives inside `App` (private), so either
a narrow `pub fn record_latency(&self, event: &'static str, phase: Phase,
start: Option<Instant>)` is exposed for the host, or the host owns the log and
passes it to the app - decide in the unit; both keep the static-only privacy
guarantee. Update `BRING-UP.md` section 14's phase list and `latency.rs`'s
module docs. Header stays `# kern-latency v1` (the phase column is a string
vocabulary, not schema) - or bump to v2 if strictness is preferred; either is
defensible, document it.

The Linux-proof part is only the enum/format; the host rows are type-checked
until the session. That is the same status as the rest of the host - the
argument for doing it now is that the session should be spent observing, not
writing its own instrument.

**Latency report reader.** A CSV alone is not usable evidence. Add
`shell-bench --latency <path>` (or a `latency-report` bin) that reads
`<path>.1` then `<path>` (rotation order = chronological), validates the
header, groups rows by `(event, phase)` and prints the same
`n/min/p50/p95/p99/mean/sd/cv` table, plus `--json`. Malformed rows are skipped
and counted, never fatal; non-monotonic timestamps warn. Pure, fully testable
on Linux, and it turns the first session's log into a table someone can attach
to a claim.

**Claim-safety marker (034 open question 4).** Do not refuse runs below 50;
smoke runs are useful. Print one stderr line when `--runs < 50`: "diagnostic
only: N < 50, not claim-safe", and leave the JSON schema alone. The packet's
rule plus the claims template remains the gate.

**Canonical probe script (034 open question 2).** Extract the command-mix
script into one shared module used by `shell-bench` and the tests; if the keymap
changes, the probe follows it in one place. Cheap; do it inside whichever unit
touches the bench next.

### 1.6 Images / math / Mermaid

| Option | Scope | Verdict |
|---|---|---|
| A. Keep placeholders, declare | today | **Recommend** for v1 |
| B. Images only | decode (WIC/GDI), aspect-ratio layout, paint, cache by path+mtime, error placeholder | **Option** after bring-up |
| C. Math | a LaTeX/MathML renderer, layout, paint | **Reject** for v1 |
| D. Mermaid | a JS engine or a reimplementation | **Reject**: contradicts the native/no-WebView decision (`wiki/windows-rewrite.md`) |

The decisive fact: painting is the host-side unknown that has never run. Image
layout also touches the layout engine (widget sizing), which is exactly the kind
of change that needs a host to validate. Math and Mermaid are platforms of
their own. All three stay declared limitations for v1; images is the only one
worth revisiting after the session.

---

## 2. The next unit: DWrite vs bring-up vs images

| Situation | Next unit | Why |
|---|---|---|
| A Windows host is available this cycle | **Bring-up session** | It is the only thing that can move any host claim; every other unit is preparation |
| No host; shaping is a v1 identity requirement | **DWrite pure half (a)** | Highest technical de-risking that needs no host; (b) waits for recorded fixtures |
| No host; shaping is a declared limitation | **Overlay mouse rows** | Most user-visible host-free gap; finishes all three pickers |
| No host; maximum session readiness | **Latency phases + CSV reader** (fold into session prep) | Small, and the session gets paint/present rows and a readable log on day one |
| Any time before the session | **Images / math / Mermaid** | **Reject**: host-painting unknowns, declared limitation, large |

My read: no host is on the horizon and shaping is not yet decided, so the next
unit should be **overlay mouse rows**, then **New document**. If the product
decides shaping is identity, DWrite (a) takes the second slot. If a host
appears, everything above is replaced by the session.

---

## 3. The first Windows session

### 3.1 Shape and exit criteria

An interactive Windows 10/11 x64 machine with the MSVC toolchain, one focused
day plus a follow-up fix pass. CI already proves the crate builds and its unit
tests pass on Windows; this session is about the **GUI host**: window, GDI,
input, IME, DPI, clipboard, dialogs, packaging.

Exit criteria (all must be true before the session is "done"):

- Every bullet under "What shipped" in `BRING-UP.md` has been observed at
  least once, or has a filed issue.
- Every failure is filed with a probe folder.
- `claims.md` exists locally with a row per claim, each `verified` or
  `refuted` (or explicitly deferred with a reason).
- The latency CSVs are collected per scenario and summarized.
- The limitation list has been re-decided (each entry: accept, fix, or new).

### 3.2 Deliverables

```
.swarm/units/<session-unit>/bring-up/
  environment.md        # winver, CPU/RAM/GPU, DPI, monitors, keyboard/IME
  session-log.md        # step, expected, actual, verdict
  triage.md             # issue -> severity -> follow-up unit
  claims.md             # copy of CLAIMS-TEMPLATE.md, filled
  probes/<issue>/
    repro.md            # exact command, file bytes, steps
    screenshot-*.png
    latency.csv (and .1)
    config.json
    console.txt
```

Plus on the machine: `kern-bench.json`, `shell-bench.json` (headless, machine
recorded - not claims), and the packaged zip + its `.sha256`.

### 3.3 Order of work (data loss first)

1. Launch both fixtures (3.8 MB must open without a visible stall and scroll).
2. File fidelity: open/save unmodified for UTF-8, BOM, UTF-16 LE/BE, Latin-1,
   LF/CRLF/CR, mixed, malformed - hash before/after.
3. Dirty lifecycle and close prompts (Save/Discard/Cancel,
   `WM_QUERYENDSESSION`, open-while-dirty, Save As during a save).
4. Editing matrix, undo/redo across an open, IME composition.
5. Mouse, clipboard, scrollbar, drag-autoscroll.
6. Find/replace, including capped replace-all.
7. Pickers, settings sheet, links, status line.
8. DPI: 100/150/200, multi-monitor move, readable width across DPI.
9. Packaging: zip from a clean folder, icon/version, SmartScreen.
10. Benchmarks and the latency log.

### 3.4 Triage back into units

Rules for turning observations into work:

- **One issue per distinct failure.** Title = the observable symptom;
  environment, steps, expected vs actual, screenshot/log attached.
- **Label it `headless-expressible` or `host-only`.** Every headless-expressible
  failure gets a regression test in the same fix (AGENTS.md's testing
  philosophy); host-only failures get their fix plus a manual re-check entry.
- **Severity:** crash / data loss / launch blocker first; wrong behavior
  second; cosmetic third. A failed save or a lost byte outranks any paint bug.
- **Batch by area, do not fix live.** The session observes; fixes land in
  follow-up units with tests. The exception is a launch blocker that prevents
  the rest of the session.
- **A surprise is not a limitation until it is decided.** Either fix it, or add
  it to the limitation list with a written reason - never explain it away
  ("known" is a decision, not a shrug).
- **Feed the future units:** recorded DWrite clusters → converter fixtures;
  latency rows → the bench packet; a picker input bug → the mouse-rows unit;
  a settings bug → the palette unit.
- **Claims discipline:** a row moves to `verified` only with a command or
  screenshot; `refuted` rows keep the corrected sentence. N ≥ 50 and a quiet
  machine for any performance claim; otherwise the number is a diagnostic.

### 3.5 Host-specific notes for the session

- **Use the debug build for the interactive pass** (console attached, panics
  visible); use release only for performance rows. The release exe is
  `windows_subsystem = "windows"` (`main.rs:7`) and has no panic hook - a
  panic there is invisible. Alternatively add a panic hook before the session
  (small, worth it).
- Start from PowerShell so stderr is visible.
- Watch memory on the 3.8 MB fixture (Task Manager, peak working set) - record
  it as a probe, not a claim; the packet has no memory row.
- One latency CSV per scenario, copied before rotation; note when the `.1`
  generation was involved.
- Copy `config.json` after each settings scenario (and once after a corrupt
  file test).
- Name screenshots `<area>-<yyyy-mm-dd>-<n>.png` and say what they show in the
  log.
- Same machine, session and DPI for any comparison; no number from the CI VM
  or this Linux host ever appears in a Windows claim.

---

## 4. v1-complete vs usable

### 4.1 The two bars

**Usable** - a person can do a day of real Markdown work: launch, open, edit
with keyboard/mouse/IME, save losslessly, find/replace, navigate with quick
open/outline/palette, change settings, survive DPI changes and a 3.8 MB file -
on the first machine, without losing data.

**v1-complete** - usable, plus: the portable zip runs from a clean folder; every
claim in `claims.md` has a status backed by evidence; every limitation is a
written decision; no known data-loss or launch-blocker bugs. Shaping, fonts,
images, tabs and a11y can be declared limitations - being unobserved cannot.

The honest bar today: the project is **headless-complete, host-unobserved**.
Without a Windows session neither bar is reachable, no matter how many pure
units land. That is not a limitation to declare; it is the absence of evidence
for the core product.

### 4.2 Gap table

| Item | State | Call |
|---|---|---|
| Core editing / layout / undo | done, headless-tested | keep green |
| File lifecycle, encodings, dirty flag | done headless; host-unobserved | session gate |
| Find/replace | done headless; host-unobserved | session gate |
| Settings / themes | done; no custom color editor | declare or small fix |
| Links + status line | done; host-unobserved | session gate |
| Readable width | done; host-unobserved | session gate |
| Quick open / outline / palette | done headless; GDI overlay unobserved | session gate |
| Overlay mouse rows | missing | small unit (recommend) |
| New document | missing | small unit (recommend) |
| GDI paint/present rows | missing | small unit, session prep |
| DirectWrite shaping | pure half not done; GDI monospace | product decision |
| Running on Windows at all | **never observed** | **the v1 gap** |
| Claims log | template only | filled by the session |
| IME / DPI | headless done | session gate |
| R1b plan chrome (strikethrough, ...) | partial | polish after |
| Images / math / Mermaid | placeholders | declared limitation |
| Tabs / multi-document | one document per window | declared limitation |
| Accessibility (UIA) | none | declared limitation |
| Installer / signing | portable zip only | declared limitation |

### 4.3 What may be a limitation, and what may not

May be declared (with a decision): GDI monospace/one font (if shaping is not
identity), images/math/Mermaid, tabs/split, UIA, unsigned zip without an
installer, bidi logical order only, Latin-1 save upgrade, no menu bar, no
cross-editor numbers, English-only labels, no custom theme editor.

May **not** be declared - these are bugs or the gate itself: never ran on a
Windows host; data loss on save/close; a broken dirty prompt; a crash or stall
on the 3.8 MB fixture; pickers that cannot be reached or accepted; DPI
misalignment; IME double-insert; encoding corruption; a claim with no evidence.

### 4.4 The honest limitation list (candidate, for v1)

Keep the current `BRING-UP.md` list, minus the items that are really fixable
gaps, plus the missing ones:

- Renderer is GDI monospace: one font, no shaping beyond code-unit advances, no
  font picker (unless the DWrite adapter lands; even then no font picker).
- Images render as placeholders; math and Mermaid are not rendered.
- One document per window: no tabs, split view or drag-and-drop open.
- No session restore.
- The find fields and the picker rows are keyboard-only *until the mouse-rows
  unit lands* - remove this line after it does.
- No menu bar; the command palette is the command surface.
- No custom theme editor (built-in themes only).
- Bidi/RTL is logical order only; no visual RTL caret movement.
- No accessibility tree (UIA) or screen-reader support.
- Portable zip only: no installer, no code signing (SmartScreen warns).
- Latin-1 is a fallback decode: a save can upgrade it to UTF-8.
- No multi-caret editing, extensions or plugins.
- No auto-update, crash reporting or telemetry.
- English-only UI labels.
- No cross-editor benchmark numbers on Windows.
- Remove "no new document command" after the New unit.

### 4.5 Definition of done

`Kern-<version>-windows-x64.zip` runs from a clean folder on a machine nobody
configured for it, `claims.md` has no `unverified` rows that are still needed,
and `LIMITATIONS.md` (or the BRING-UP section) contains only decisions. The
session report is the evidence the program points at.

---

## 5. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Overlay mouse rows** (shared, 3 pages) | 3 | 1 | 0.5 | 2.0 | Most visible host-free gap; fully testable |
| 2 | **New document** (`Event::New`, guard, palette row, Ctrl+N) | 2.5 | 1 | 0.5 | 1.67 | Small; closes a real lifecycle gap |
| 3 | **DWrite (a) style seam** | 3 | 1.5 | 0.5 | 1.5 | Only if shaping is v1 identity |
| 4 | **Latency phases + CSV reader** (session prep) | 2 | 1 | 0.5 | 1.33 | Small; pays off exactly at the session |
| 5 | **Custom palette** (hand-edit producer) | 1 | 0.5 | 0.25 | 1.33 | Only with a producer; else declare |
| 6 | **DWrite (b) converter + fixtures + fallback** | 2.5 | 2 | 1 | 0.83 | Better after recorded clusters |
| 7 | **R1b plan chrome** | 2 | 2 | 1 | 0.67 | Most visible WYSIWYG gap |
| 8 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a paint path and a host |
| 9 | **Tabs / multi-document** | 4 | 4.5 | 3 | 0.53 | Product decision first |
| 10 | **Accessibility (UIA)** | 2 | 4 | 2 | 0.33 | v1 limitation |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | **#1 whenever a host exists** |

The two I would pick now (no host):

1. **Overlay mouse rows** - finishes all three pickers in one shared,
   well-testable unit and removes the most likely "this feels unfinished" in
   the first session.
2. **New document** - the smallest real file-lifecycle gap, it adds a palette
   row and Ctrl+N, and its only hard question (New during a pending save) is a
   good one to settle with tests.

Swap rules: a Windows host → the **bring-up session** replaces both; shaping
declared v1 identity → **DWrite (a)** replaces #2; session scheduled soon →
**latency phases + CSV reader** replaces #2. Not now: menu bar, submenus,
argument prompts, recent commands, disabled rows, images, tabs, R1b chrome,
a11y - none is on the path to the first working Windows session.

---

## 6. Open questions

1. Is native shaping a v1 identity requirement, or a declared GDI-monospace
   limitation? It decides whether DWrite (a) is rank 3 or "not now".
2. When and where is the first Windows session? Every host-gated item waits on
   it, and it is the only unit that can move a claim.
3. Does New replace the buffer (recommended for one window) or open a window?
4. New during a pending save: queue it, or refuse with a message?
5. Is a custom theme editor ever wanted, or is "built-in themes only" the v1
   answer?
6. Should the find strip get mouse support, or is keyboard-only a limitation?
7. Should `shell-bench` grow picker rows (palette/outline/quick-open open and
   accept) now that the palette is the navigation surface, or stay at four?
8. A `claim_safe` marker in the JSON, or the one-line stderr warning?
9. Should the latency reader live in `shell-bench --latency`, or in its own
   small bin?
10. Separate `windows/LIMITATIONS.md` for the zip and release notes, or keep
    the list in `BRING-UP.md`?
11. Should the session record peak working set (memory) even though the packet
    has no row for it?
