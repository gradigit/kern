# KU-win-031 refinement ideas - after quick open and the list overlay

Advisory brainstorm for what follows KU-win-031. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

What landed in 031 (per the build report): the generic list overlay
(`kern-shell/src/overlay.rs`), `Config.recent_files` with `recent_key` and
`remember_recent`, `OverlayPaint` in the paint plan, quick open with its events,
effects, modal stacking, GDI painting and 18 integration tests. The GDI overlay
paint is still type-checked only - there is no Windows host in this environment.

---

## 0. Facts found while reading (they shape every section below)

Paths are relative to `windows/crates/`.

1. **The overlay is a pure list state machine.** `ListOverlay` owns items, query,
   ranked indices, selection and an `open` flag; geometry and drawing live in the
   app (`overlay.rs:1-48, 96-268`). That split is what makes every follow-up below
   headless-testable.
2. **The matcher returns only the first match position.**
   `subsequence_match(query, haystack) -> Option<usize>` (`overlay.rs:299-317`);
   the matched character positions are discarded. Highlighting needs them back.
3. **The rank key ends with the id, not recency.** `filter` sorts by
   `(match start, label length, label, id)` (`overlay.rs:276-291`). Two rows with
   the same label (duplicate basenames) are ordered by path string, not by MRU.
4. **An empty query keeps input order.** Quick open feeds recents MRU-first, so
   the idle list is recency-ordered; a query re-ranks and recency is lost on ties.
5. **Recents are display strings, kept forever.** `Config.recent_files: Vec<String>`,
   MRU, deduped by `recent_key`, capped at 20 (`config.rs:80-115, 390-453`). Missing
   files are filtered from the overlay once, when it opens (`app.rs:2752-2781`), never
   from the config - an unmounted drive keeps its entries.
6. **Accepting the current file reloads it.** The current document is always in
   recents, so it is always a row. Accept emits `Effect::OpenPath`, and opening builds a
   fresh `EditorState` (`app.rs:785-827`): undo history and scroll position reset; a
   dirty document raises the discard prompt first.
7. **The overlay is keyboard-only despite the host sending mouse events.**
   `modal_captures` includes `Event::Mouse` and `Event::Wheel` (`app.rs:3596-3627`),
   and the quick-open branch handles only `Key` and `Text` (`app.rs:1168-1184`).
   `win32.rs` already dispatches `WM_LBUTTONDOWN/UP/MOUSEMOVE/WHEEL` (`win32.rs:395-481`),
   so adding row clicks needs no host change.
8. **Rows are plain strings in the plan.** `OverlayRowPaint { label, detail,
   selected, y, height }` (`paint.rs:281-294`) - no match spans, no per-character
   style. Elision is prefix plus `…` (`app.rs:3332-3360`), so highlight positions
   that survive elision are the ones before the cut.
9. **Geometry is recomputed every frame and reusable.** `overlay_layout` gives the
   panel rect, row height, capacity and visible rows; `window_start` maps a selection
   to the first visible row (`app.rs:2911-2950, 3629-3636`). A click handler can call
   the same functions - no stored geometry.
10. **The overlay has no scroll offset and no arbitrary selection.**
    `ListOverlay` exposes `select_first/select_last` and relative moves only; the row
    window follows the selection (`overlay.rs:223-231`).
11. **The settings sheet is bespoke, the list overlay is not shared with it.**
    `SettingsSheet` has four rows adjusted with Left/Right (`settings_sheet.rs:42-94`);
    the list overlay has accept/cancel. They are different interactions over the same
    modal slot discipline.
12. **`Config` has no palette storage.** `ThemeChoice::Custom` resolves to the light
    baseline (`theme.rs:11-13, 197-206`); custom colors are in-memory only.
13. **Outline prerequisites already exist.** `BlockKind::AtxHeading(u8)` and
    `SetextHeading(u8)` are in the block index (`block_index.rs:48-49`), and
    `EditorState::set_caret` / `Command::ScrollTo` exist (`state.rs:576-615`,
    `command.rs:144`). No new view command is needed for a heading jump.
14. **Shaping is style-blind and cached by text.** `TextMetrics::shape(text)` has no
    style parameter (`metrics.rs:107-145`); `ShapedRun` has UTF-8 cluster ranges and
    `is_valid_for` (`metrics.rs:170-245`); `CachingMetrics` keys shaped runs by
    `String` alone (`metrics.rs:585-586, 596-615`); `MetricsFixture` replay is
    dev-only and stores UTF-8 ranges (`replay.rs:1-53`).
15. **The benchmark harness is core-only.** `kern-bench` depends on `kern-core`,
    ropey, serde, serde_json, sha2 (`kern-bench/Cargo.toml:9-14`); there are no shell
    rows and no `windows/benchmarks/` packet.
16. **`KERN_LATENCY_LOG` exists only in prose.** `BRING-UP.md:68` cites a mechanism
    "documented in the bench crate"; a grep of `windows/` finds no code and no bench
    documentation for it.
17. **`BRING-UP.md` is stale.** Its known gaps still say "No settings UI, theme/dark
    mode, outline, or tabs" (`BRING-UP.md:70-75`) although settings, theming, links,
    the status line, readable width and quick open have shipped, and it does not
    mention any of them in the validation sequence.

## 0.1 What must not regress

- **Quick open stays one modal layer.** Sheet > quick open > find > editor; the
  sheet swallows Ctrl+P, quick open takes focus from the find bar, Ctrl+, opens the
  sheet above quick open.
- **Recents survive a missing file.** The config keeps an unmounted drive's entries;
  only the overlay hides them.
- **The filter stays total and deterministic.** Every tie-break is a documented key,
  and the seeded oracle test keeps it honest.
- **The overlay stays a pure list.** Geometry, elision and paint stay in the app;
  `overlay.rs` owns no pixels.
- **The config stays version-1 compatible** for additive fields; a schema change is
  a deliberate migration (a newer file loads read-only, so it is safe if done on
  purpose).
- **No claim without a run.** The GDI overlay paint, mouse rows (until shipped) and
  everything DWrite stay "type-checked" until a Windows session observes them.

---

## 1. Quick-open follow-ups

### 1.1 Mouse selection (Recommend)

The rows already carry window-space `y` and `height`, and the host already delivers
mouse events; the app just drops them under the overlay. The whole feature is
`app.rs` plus tests.

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Hover selects | Pointer movement changes the selection | Repaint per move, a new hover state, jumpy | **Reject** for now |
| B. Single click opens | Click a row = select + accept (the file-picker norm) | Small | **Recommend** |
| C. Click selects, double click opens | More conservative, two gestures | Small | **Option** if accidental opens are a worry |
| D. Click-away cancels | Click outside the panel closes it | Small | **Recommend** with B |

Implementation notes:

- Handle `Event::Mouse` inside the existing quick-open modal branch (before the
  generic swallow): on `MouseKind::Down` (and `DoubleClick`), compute
  `overlay_layout()`, return early if the point is outside the panel rect, then map
  `(y - rows_top) / row_height` to the visible row and `window_start` back to the
  filtered position. Reuse the paint's row window rather than duplicating it.
- Clicking the query row should do nothing (the query is always focused); clicking
  the footer or padding does nothing; outside the panel cancels under option D.
- `ListOverlay` needs one small method: `select(index)` (today only
  `select_first/select_last`).
- Wheel: currently swallowed. Cheap version: `overlay_move(±3)`. A real scroll
  offset decoupled from the selection is a bigger state change - **Option**, worth
  it only when the outline has hundreds of rows.
- No host change: `win32.rs` already sends the events. One integration test per
  region (row, query row, outside, double click) at two window sizes is enough.

### 1.2 Open vs reveal: accepting the current file (Recommend)

Today accepting the current file reloads it from disk: undo history and scroll are
lost, and a dirty document gets a discard prompt for what the user reads as a
navigation gesture. That is the wrong semantics for quick open.

| Option | Behavior | Verdict |
|---|---|---|
| A. Always open (today) | Reload the current file | **Reject** |
| B. Reveal the current file | If `recent_key(selected) == recent_key(current path)`, close the overlay and do nothing else | **Recommend** |
| C. Remove the current file from the list | Never show it | **Reject**: reloading the current file is a legitimate want |
| D. Enter reveals, Ctrl+Enter opens | Two gestures | **Option**, too clever for v1 |

Implementation: one comparison in `overlay_accept` before `OpenPath`; cancel the
overlay, repaint, done. Tests: accepting the current path emits no `OpenPath`, closes
the overlay and leaves undo history intact (assert an undo still works); accepting a
different path is unchanged; a dirty current document is revealed without a prompt.
Keep `Event::Open`/Ctrl+O as a real reload - an explicit open should re-read the disk.

### 1.3 Fuzzy highlighting of matched characters (Recommend)

The one visible quality gap: the query matches a subsequence but the row gives no
feedback about *which* characters matched. It needs the matcher to return positions.

| Option | Where positions are computed | Verdict |
|---|---|---|
| A. Recompute for visible rows in `overlay_paint` | One matcher call per painted row (≤10) | **Recommend** |
| B. Store positions in `filtered` rows | Grows the overlay state for rows nobody sees | **Reject** |
| C. Painter re-matches from the query | A second matcher that can disagree | **Reject** |

Design:

- Add `subsequence_positions(query, haystack) -> Option<Vec<usize>>` (character
  indices into the haystack) next to `subsequence_match`, or return a
  `Match { start, positions }` from one function and let `filter` use `.start`.
  One matcher, one oracle test, ranking and highlighting can never disagree.
- `OverlayRowPaint` gains highlight information. Two shapes:
  `highlight: Vec<Range<usize>>` (byte ranges into the already-elided label) or
  `label_spans: Vec<OverlaySpan { text, highlighted }>`. Ranges are less
  duplicative; spans keep the painter dumb. **Recommend ranges** while the painter
  draws one font, revisit if it ever draws per-span styles.
- Elision mapping: `elide` keeps a prefix plus `…`, so clamp each position to the
  kept character count and drop the rest. Do the same for the detail if detail
  matches are highlighted (nice-to-have; label first).
- GDI: split the label into runs and `TextOutW` each at its measured x (or draw
  normal then re-draw the highlighted chars in an accent color at their prefix x).
  Use the palette's link/accent role, not a hardcoded color; a bold font is not
  available while the host keeps one font.
- Tests: positions for case-insensitive/unicode/separator matches; highlight ranges
  after elision; a query matching only the detail; the paint plan's spans at a
  fixed width.

### 1.4 Ranking: one matcher, MRU as the final tie-break (Recommend)

Two small improvements, both in the documented policy:

- The final key is currently the id (path string). For duplicate basenames the
  user's recent order is a better tie-break than alphabetical path order. Sort by
  `(start, label_len, label, input_index)` instead; the id remains the identity for
  selection stickiness. The order stays total and deterministic (input order is
  deterministic). Update the module docs and the oracle test's expected key.
- If 1.3 introduces a `Match` struct, keep `filter`'s key identical to today plus
  the tie-break change, so the seeded randomized test keeps its independent oracle.

**Reject** for now: a full fuzzy score (gaps, word boundaries, camel case). The
current key is explainable in one paragraph and good enough for 20 recents; a score
needs a calibration corpus to be worth anything. Revisit when quick open scans a
directory or the command palette has hundreds of actions.

### 1.5 Frecency (Option, defer)

MRU is predictable and free. Frecency (use count with decay) needs a schema change
(`Vec<String>` -> per-entry `{ path, uses, last_used }`), a decay policy, and makes
the list order hard to explain.

| Option | Cost | Verdict |
|---|---|---|
| A. MRU only | zero | **Recommend v1** |
| B. Frecency score | config migration + tuning | **Option** if recents ever exceed ~20 |
| C. Access counts as a tie-break only | additive field | **Option**, only with B's data |

The cheap MRU tie-break in 1.4 captures most of the benefit.

### 1.6 Recents pruning and clearing

Missing files stay in config forever (by design). They are hidden in the overlay,
and a new entry pushes the oldest out, so the list self-heals eventually. The gap
that matters is privacy and reset: a shared machine keeps full paths in
`config.json` forever.

| Option | Behavior | Verdict |
|---|---|---|
| A. Keep forever (today) | An unmounted drive returns | **Recommend** |
| B. Prune on open time | I/O-driven config mutation from a read path; loses drive history | **Reject** |
| C. Prune only when over cap and a live file arrives | Keeps history but bounds dead entries | **Option** |
| D. A "Clear recent files" command | Explicit reset, privacy | **Recommend** (cheap, needs an action surface) |
| E. Recent folders list | For "open from this project" | **Option** after a directory picker exists |

D needs a command palette or a settings row; it is the first concrete reason the
palette is useful.

### 1.7 Command palette reuse (Option, strong after the outline)

The overlay is already generic; a palette is a second item source plus a dispatch
on accept. What is missing is a command registry.

- Add a picker kind rather than a second overlay field:
  `Picker { overlay: ListOverlay, kind: PickerKind }` with
  `PickerKind { Files, Outline, Commands }`. One modal slot keeps the stacking
  rules intact.
- First action set (small, honest): open file, quick open, toggle outline, settings,
  find, replace, save, save as, cycle theme, readable-width presets, clear recents.
- Ctrl+Shift+P opens it; Ctrl+P stays quick open.
- Keep the settings sheet bespoke: it adjusts values with Left/Right, it is not a
  list of actions.
- The app has no menu bar, so this is also the discoverability surface - a real
  product argument beyond the mechanical reuse.

### 1.8 Recent folders (Option, defer)

Only useful with a folder picker, a project mode or tabs; the open dialog covers
"open from somewhere else" today. Defer, and keep recents file-shaped.

### 1.9 Small items worth folding into a later polish unit

- **A vanished file on accept:** `OpenPath` fails in the open round trip; make sure
  the error is one status message, not a lost overlay with no explanation.
- **Overlay paint golden:** the report has none because recents depend on the
  machine. Build the overlay from synthetic `ListItem`s in a test and pin the plan
  (rows, counts, elision, selected window) as a golden - the same trick the sheet
  uses.
- **Query composition:** the query is a plain `String`; IME composition is
  cancelled while the overlay is open (documented limitation). If the IME ever
  composes into the query, it is the same work as the find fields.
- **Ctrl+Backspace/Delete word:** only Backspace-by-word exists; Delete is unused.
- **Home/End with a query:** Home selects the first *matched* row, not the first
  item - that is right, just document it.

---

## 2. The next v1 feature by value

Scores 1-5: value = product value; effort = cost (5 = most); risk = chance of subtle
bugs or rework. "Headless" = the part buildable and fully testable on this host.

| Feature | Value | Effort | Risk | Headless part | Host-only part | Call |
|---|---:|---:|---:|---|---|---|
| **Outline overlay** (heading picker) | 3.5 | 1 | 0.5 | headings, jump, paint plan | none | **Recommend first** |
| **DWrite pure half** | 3.5 | 2.5 | 1 | everything in section 3 | adapter, real glyphs | **Recommend second** |
| **Command palette** | 2.5 | 1 | 0.5 | actions, dispatch, paint | none | **Recommend third** |
| **Outline sidebar** (persistent) | 3 | 3 | 2 | inset math in layout | sidebar paint, mouse, asymmetric insets | **Open**: product decision |
| **Tabs / multi-document** | 4 | 4.5 | 3 | session model only | tab strip paint, per-window state | **Open**: product first |
| **Images** | 3 | 3.5 | 2 | decode/size | rendering (needs D2D or GDI image draw) | **Option** after a renderer |

Which are headless: the **outline overlay**, the **command palette** and the
**DWrite pure half** are fully headless. Tabs are mostly host/product; images split
decode (headless) from drawing (host).

Why the outline first: headings are a pure read of the block index, the jump is
`set_caret` + `ScrollTo`, and the overlay that does the list work already exists.
It is the cheapest real feature left, and it proves the overlay's second page.
Build it as an overlay page, not a sidebar: a persistent sidebar needs asymmetric
insets (030 ideas, 1.2), host paint and mouse, for the same navigation value.
Optionally accept a `#` prefix in quick open to jump straight to the outline.

---

## 3. DirectWrite pure half: the unit definition

One unit, headless, mostly `kern-layout`, no COM. Goal: everything about DWrite
shaping that can be decided and tested on Linux, so the adapter is a thin mapping
rather than a design exercise.

### 3.1 The style seam (Recommend before the adapter)

`shape(text)` cannot see bold/italic/code, so a DWrite backend would measure every
run with one format while the painter draws bold with another font.

```rust
// kern-layout, pure:
pub enum ShapeStyle { Regular, Bold, Italic, BoldItalic, Code }

impl ShapeStyle {
    pub fn from_set(set: StyleSet) -> Self; // emphasis/strong/code; others Regular
}

// TextMetrics, defaulted:
fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
    let _ = style;
    self.shape(text)
}
```

- `display_line_atoms` already has the entry's `StyleSet` when it pushes text
  atoms, so the style is passed with no new plumbing.
- **The sharp edge: the shaped cache key.** `CachingMetrics` keys shapes by text
  alone (`metrics.rs:585-586`); once bold and regular measure differently, the same
  text in two styles must not share an entry. Key by `(ShapeStyle, String)` (or
  bypass the cache for `shape_styled`). A stale shape after a style change is an
  S1-class wrong-placement bug - add a differential test that bold then regular of
  the same text do not hit the wrong entry.
- Tests: a mock whose bold advance differs proves wrapping, caret stops and hit
  testing consume the style; the default must reproduce `shape` exactly (A/B over
  the existing golden corpus).

### 3.2 `clusters_from_utf16` (Recommend)

DWrite reports clusters in UTF-16 units; the layout speaks UTF-8 byte ranges.

```rust
// kern-layout, pure:
pub fn clusters_from_utf16(
    text: &str,
    clusters: &[(Range<usize>, f32)], // UTF-16 unit ranges + advances, as DWrite reports
    total: f32,
) -> Result<ShapedRun, ShapeError>;
```

Rules, each tested:

- Map each UTF-16 boundary to a UTF-8 byte offset with one char pass over
  `text.encode_utf16()`; a boundary inside a surrogate pair snaps to the end of
  that char (a caret can never enter it).
- Sort by start (stable), merge overlaps, attach gaps to the preceding cluster
  (leading gaps to the next), drop empty ranges. Advances of merged clusters sum;
  define it once in the docs.
- Validate with `ShapedRun::is_valid_for(text)`; on failure return the error and
  let the adapter fall back to the default shape in release, assert in debug -
  the same contract as `TextMetrics::shape`.
- Never reorder: RTL input stays logical. If DWrite returns visual order, that is
  a declared v1 limitation and the adapter must not feed it here.

Test cases: ASCII, combining acute, `fi` ligature, kerning pair, ZWJ emoji,
surrogate pair, split surrogate (invalid), CJK, zero advance, gap, overlap,
empty text, non-finite advance, total smaller than the last cluster.

### 3.3 Replay fixtures (Recommend)

The existing `MetricsFixture` (UTF-8 ranges, version 1) replays layout, not the
converter. Keep it and add a converter fixture:

```json
{ "version": 1, "text": "a\u{301}b", "source": "synthetic",
  "clusters": [{"start": 0, "length": 2, "advance": 9.0},
               {"start": 2, "length": 1, "advance": 8.0}],
  "total": 17.0 }
```

`start`/`length` are UTF-16 units (what DWrite reports). Run it through
`clusters_from_utf16`, then through layout as the ordinary replay does. Cases: the
same list as 3.2 plus one RTL logical run. The `source` field (`synthetic` |
`recorded`) keeps claims honest: synthetic fixtures test the converter; recorded
ones require a Windows session and a small `#[cfg(windows)]` recorder that is
type-checked only.

### 3.4 Fallback table (Recommend)

A deterministic `Unicode range -> family` table used by `MockMetrics` and tests as
the oracle for the adapter's `IDWriteFontFallback`:

```rust
pub fn fallback_family(ch: char) -> Option<&'static str>;
```

Ordered, non-overlapping ranges for CJK, kana, Hangul, emoji, symbols and math;
tests assert sorted, non-overlapping, non-empty families, representative chars per
range and `None` outside. It is not the runtime source of truth - the adapter asks
DWrite - it is how the pure half simulates fallback.

### 3.5 Out of scope (declare in the unit)

COM interfaces, `IDWriteFactory`/font collections, real font files, glyph ids,
glyph runs, painting, bidi reordering, and the adapter itself. If the unit grows
past one reviewable diff, split it: (a) style seam + cache key, (b) converter +
fixtures + fallback table.

### 3.6 Gates

`cargo test --workspace`, clippy `-D warnings` (host and `x86_64-pc-windows-gnu`),
fmt. The pure half compiles everywhere; only the optional recorder is
`cfg(windows)`.

---

## 4. Benchmark packet and the first Windows bring-up

### 4.1 What is missing

- Shell rows in `kern-bench` (it depends only on `kern-core` today).
- A `windows/benchmarks/` packet with claim rules.
- `KERN_LATENCY_LOG`: cited by `BRING-UP.md`, implemented nowhere.
- A current `BRING-UP.md`.
- Any observation of the host at all: 017-031 are all type-checked-only on the
  Win32 side.

### 4.2 Shell rows to add now (all headless)

`kern-bench` can depend on `kern-shell` without a cycle (the shell does not depend
on the bench). On Linux `PlatformMetrics` is the mock, so the rows are honest for
the state machine and the plan, not for GDI.

| Row | What it answers |
|---|---|
| `app_open_ms` | open a fixture + first layout |
| `keystroke_to_plan_ms` p50/p95 | one text event + plan |
| `paint_plan_ms` | plan only |
| `quick_open_open_ms` | build the recents list + open |
| `quick_open_query_ms` | one keystroke over 20 items |
| `overlay_accept_ms` | accept through the effect |
| `readable_toggle_relayout_ms` | the inset rewrap on the 3.8 MB fixture |
| `resize_recenter_ms` | width change re-derives the inset |
| `status_info_ms` | status derivation |
| `find_query_ms`, `replace_all_ms` | find regressions |
| `settings_open_ms`, `sheet_paint_ms` | sheet cost |
| `font_change_relayout_ms` | the font debounce question |

Claim rules: a row names the fixture, machine and profile; report ranges, not a
single lucky point; never present a Linux mock number as a Windows claim.

### 4.3 `KERN_LATENCY_LOG`

Either implement it or remove the claim. The cheap honest version: a pure module
for the CSV line format and file lifecycle (unit-tested here), plus `cfg(windows)`
call sites around message handling and paint that are type-checked only. It logs
`ts,event,kind,ms`, never text or paths, flushes per line.

### 4.4 `BRING-UP.md` refresh

Rewrite before the session: quick open (and its recents file), the settings sheet
and themes, readable width, links and the status line, the overlay paints that are
still unverified, and the DWrite probe. Remove or implement the latency-log line
(fact 16). A stale checklist is worse than none because the session trusts it.

### 4.5 First bring-up session: what to validate now

1. MSVC release build + full test suite.
2. Launch `stress-test.md` and `native-editor-benchmark.md`; screenshot; caret,
   selection, scroll, resize.
3. **Quick open:** Ctrl+P, filter, wrap, Enter, Escape, toggle; the dirty guard;
   recents persist across a restart (`%APPDATA%\Kern\config.json`); a missing file
   is hidden but kept; long-path elision; overlay over the find strip; sheet over
   overlay; Ctrl+P under the sheet swallowed.
4. **Settings sheet:** all four rows, theme switch, font-step latency, readable
   width, coalesced save, a newer-version read-only file.
5. **Readable width at DPI:** off/640/800/1000, resize recenters, margin clicks
   clamp, 100/150/200%.
6. **Links + status:** Ctrl+click, hand cursor, refusal message, status fields.
7. **IME:** composition at the inset and near the bottom; quick open cancels a live
   composition and its commit never lands.
8. **DPI:** 100/150/200 and a monitor move.
9. File matrix, packaging, smoke script.
10. **GDI probe:** `GetCharacterPlacementW` on CJK/emoji/kerning to decide whether
    GDI shaping is worth a fallback path; `cargo check --timings` for the `windows`
    crate on MSVC (record next to the Linux number).
11. Run the bench rows and archive a report; write `claims.md` - every host claim
    gets a screenshot or a command.

### 4.6 What must not be claimed from the plan

GDI overlay painting, row clicks (until shipped), the latency log (until
implemented), DWrite shaping, `ShellExecuteW`, dark OS chrome, IME ordering, or
any readable-width/quick-open behavior on a real screen.

---

## 5. v1-complete definition and declared limitations

| Item | State | Call |
|---|---|---|
| Core editing (layout/view/shell/hit/undo) | done, headless-tested | v1 gate: keep green |
| File lifecycle (encodings, atomic save, dirty) | done | v1 gate |
| Find/replace | done | v1 gate |
| Settings/theme | done; custom palette not persisted | small fix, then v1 |
| Links + status line | done, host unverified | v1 gate after bring-up |
| Readable width | done, host unverified | v1 gate after bring-up |
| Quick open + recents | done headless; GDI overlay unverified | v1 gate after bring-up |
| IME/DPI | headless done | host-verify, then v1 |
| **Running on Windows at all** | **never run** | **the single biggest v1 gap** |
| DirectWrite shaping | pure half not done | v1 gate if native shaping is required; otherwise a declared limitation with the adapter next |
| R1b plan chrome (code bg, quote bars, table rules, task boxes, strikethrough) | partial; strikethrough not painted | v1 polish (headless plan + goldens) |
| Images | placeholder only | **limitation** until D2D |
| Math / Mermaid | none | **limitation** (declare in docs/UI) |
| Tabs / multi-document | one document per window | **limitation** for v1 |
| Outline / sidebar | none (overlay is the cheap version) | **later**, not v1 |
| Per-document readable width, ems, zoom | none | **limitation** (app-level px setting) |
| Bidi / RTL editing | logical order only | **limitation** |
| Accessibility (UIA) | none | **limitation** |
| Installer / code signing | portable zip only | **limitation** |
| Custom palette persistence | in-memory only | small fix |
| `cli_contract` timing flake | pre-existing | backlog |

The honest v1-complete definition: a Windows build that runs on Windows, opens,
edits and saves real files with real metrics, find/replaces, applies settings
(including readable width and themes), offers quick open, handles links and the
status line, survives IME and DPI changes, ships as a portable zip, and comes with
a claims file where every host claim has a screenshot or a command. Everything
else is declared. Without a Windows host the program cannot cross that line no
matter how many headless units land; DWrite's adapter is the other host-gated
half. If the product insists on native shaping for v1, the pure half (section 3)
is the last piece that can be finished before the session.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Config follow-ups** (custom palette persistence, clear recents) | 2 | 0.5 | 0.25 | 2.67 | Tiny; closes a data-loss gap and a privacy gap |
| 2 | **Outline overlay** | 3.5 | 1 | 0.5 | 2.33 | Nearly free after 031; second page proves the overlay |
| 3 | **Command palette** | 2.5 | 1 | 0.5 | 1.67 | Needs a small action registry; discoverability |
| 4 | **Quick-open polish bundle** (1.2 reveal, 1.3 highlight, 1.4 tie-break, 1.1 mouse) | 3 | 1.5 | 0.5 | 1.5 | Same overlay as the outline; can ride along |
| 5 | **Bring-up readiness packet** (bench rows, latency log, BRING-UP, claims template) | 4 | 2 | 1 | 1.33 | Multiplier for every host claim |
| 6 | **DWrite pure half** | 3.5 | 2.5 | 1 | 1.0 | De-risks the adapter; no visible change yet |
| 7 | **R1b plan chrome** | 3 | 3 | 1 | 0.75 | Most visible WYSIWYG gap |
| 8 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a renderer |
| 9 | **Tabs / multi-document** | 4 | 4.5 | 3 | 0.53 | Product decision first |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host exists |

The two I would actually pick:

1. **Outline overlay** (with the small quick-open polish items folded in where
   they touch the same code): the highest-value headless feature left, and it is
   the proof that the 031 overlay is reusable rather than quick-open-specific.
2. **DWrite pure half** (section 3): the only DWrite work that can be finished
   here, and the adapter stays impossible to write blind.

Swap rule: if a Windows host is expected this cycle, replace #2 with the
**bring-up readiness packet** and let the session outrank both. If the product
prefers visible polish, the **command palette** or the **quick-open polish bundle**
is the alternative #2; if native shaping is a v1 identity requirement, the DWrite
pure half stays.

---

## 7. Open questions

1. Does a click on a row open it (B) or only select it (C)? Does a click outside
   the panel cancel?
2. Should quick open reveal the current file instead of reloading it? (I recommend
   yes; it is a product behavior, not just a bug fix.)
3. Recents: keep missing files forever, prune when over cap, or add an explicit
   "clear recents"? Is a palette needed before the clear command?
4. Is the final rank tie-break MRU (input order) or the path id?
5. Does v1 require DirectWrite shaping, or is GDI monospace a declared limitation
   with the adapter as the first post-v1 unit?
6. Outline: overlay page first, or go straight to a persistent sidebar (which
   forces asymmetric insets and host paint)?
7. Command palette: what are the first ten actions, and does it replace the
   settings sheet or sit beside it?
8. Frecency: ever, or is MRU enough for 20 entries?
9. Should the find strip align with the readable column when quick open is over
   it? (Bring-up judgment, carried from 030.)
10. When is the first Windows host session? Every host-gated claim above waits on
    it.
