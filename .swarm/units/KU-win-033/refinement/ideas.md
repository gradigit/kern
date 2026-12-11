# KU-win-033 refinement ideas - after the command palette

Advisory brainstorm for what follows KU-win-033. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

What landed in 033 (per the build report): a pure `commands.rs` registry (`Action`,
`CommandContext`, `Command { action, label, detail, when }`, `COMMANDS`,
`command_for`, `available`, `rows`), `PickerKind::Commands` as the third page of the
one overlay slot, Ctrl+Shift+P, one exhaustive `run_command` dispatch that reuses
each shortcut's private entry point, `request_close` shared with `WM_CLOSE`, 5 unit
+ 10 integration tests (including a seeded randomized page driver), and a documented
snapshot limitation. The GDI palette paint and the Win32 chord are type-checked only:
this environment has no Windows host.

Paths below are relative to `windows/crates/` unless they start with `windows/`.

---

## 0. Facts found while reading (they shape every section below)

1. **The palette is a page, and it opens before its rows are built.**
   `open_commands` calls `open_picker(PickerKind::Commands, ...)` and then
   `rebuild_commands` (`kern-shell/src/app.rs:3000-3013`), so the context sees
   `picker_open: true` and `Close picker` is listable. `open_picker` is idempotent for an
   already-open page (same kind and open), which is why the dedicated event is
   idempotent and the shortcut toggles.
2. **`rebuild_commands` exists but runs only on open/page switch.** `set_items` keeps
   the query and the selected id (`overlay.rs:179-183`), so a rebuild is safe while the
   user types - it is just never called from the event loop today.
3. **Only one context field can change while the palette is open: `is_dirty`.**
   `has_document` is a constant `true`, `picker_open` is true by construction, and
   `read_only_config` is fixed at startup. Under the overlay, Ctrl+S / Ctrl+Shift+S /
   Ctrl+O stay live (`app.rs:3221-3232`); a save that completes through `Event::Saved`
   clears the dirty flag, and opening a file cancels the picker (`open_decoded`,
   `app.rs:956`). So the palette can list `Save` after the document became clean.
4. **Mouse and wheel under the picker are already swallowed, not leaked.**
   `modal_captures` includes `Event::Mouse`, `Event::Wheel`, `Event::ScrollBar`,
   clipboard and find events (`app.rs:4047-4071`); the Picker arm ignores them
   (`app.rs:1388-1399`). There is no click-through bug - there is also no mouse support.
5. **The overlay has no arbitrary selection.** Only `select_first`, `select_last`,
   `move_by`, `move_page` (`overlay.rs:223-271`). Mouse rows, preselect-at-caret and
   "reveal the current file" all need `select(index)` or `select_by_id`.
6. **The paint plan already carries row geometry.** `OverlayRowPaint { y, height }`
   (`paint.rs:287-299`) and `OverlayLayout { rect, header_height, row_height, ... }`
   (`app.rs:788-801`) are enough for a hit test; a mouse handler needs no new paint
   field.
7. **The shortcut details are still hand-written strings.** `Command.detail` is
   `Some("Ctrl+S")` in `commands.rs:146-218`; `ShellAction` (`app.rs:3788-3813`) has no
   label. `tests/commands.rs:138-180` parses each detail back into a key event and
   checks `shell_shortcut`, which catches drift but keeps two sources.
8. **`Action` is the app's command vocabulary, not the key table's.** It has actions
   no key produces (`ClearRecents`, `ClosePicker`, `Quit`) and `run_command` is the one
   exhaustive dispatch (`app.rs:3031-3045`). A menu bar, automation or tests could
   reuse it - if they had an event to reach it.
9. **There is still no `Event::New`.** A "New document" palette row has nothing to
   call; the app starts untitled and otherwise only opens files.
10. **The shaping seam is still style-blind.** `DisplayKind::Text { .. }` carries a
    `StyleSet` the layout throws away, and `CachingMetrics` keys shaped runs by
    `String` alone (`kern-layout/src/metrics.rs:584-592, 704+`). KU-win-032's
    refinement §3 is the standing draft; the facts it relied on are unchanged.
11. **`kern-bench` is still core-only.** 12 metrics in `Metric::ALL`
    (`kern-bench/src/bench.rs:175-243`), no `kern-shell` dependency, no
    `windows/benchmarks/` directory, no shell row.
12. **`KERN_LATENCY_LOG` is still prose.** It appears only in
    `windows/BRING-UP.md:68`; no code implements it.
13. **`BRING-UP.md` is stale in a way that matters.** Its known-gaps list still says
    "No settings UI, theme/dark mode, outline, or tabs" (`windows/BRING-UP.md:72`)
    although the settings sheet, themes, readable width, links, status line, quick
    open, the outline and now the palette all shipped. It never mentions the pickers.
14. **The palette's count means "matching / available", not "matching / all".**
    `overlay_paint` counts `overlay.items()` (`app.rs:3324-3326`), and the items are
    the context-filtered commands. A user who wonders where `Save` went gets no
    explanation from the count.
15. **The wiki stops at 032.** `wiki/windows-rewrite.md` has no KU-win-033 entry yet;
    the OKF contract's "ship = update" applies when this unit is accepted.

## 0.1 What must not regress

- **One overlay slot.** Quick open, the outline and the palette are pages, never
  stacked lists; switching pages replaces the query.
- **Accept closes first, then acts.** `ListOverlay::accept` sets `open = false`
  before `run_command` runs - the same order as the outline's jump.
- **One dispatch.** Every command goes through the same entry point as its shortcut;
  `Action` stays exhaustive over `ALL`, with unique ids and a round-trip
  `from_id`/`id`.
- **Quit never discards silently.** The palette's `Quit` is the `WM_CLOSE` path
  (prompt when dirty), not `Event::Quit`.
- **The filter policy.** Case-insensitive subsequence over `label detail`, the
  documented ranking key, the seeded oracle test.
- **Modal precedence.** Sheet > list overlay > find strip > editor; Escape unwinds
  one layer; the sheet swallows all three picker shortcuts.
- **Shortcut honesty.** A displayed chord is the chord the shell dispatches.
- **No claim without a run.** GDI paint, Win32 keys, DWrite, mouse rows and the
  latency log stay "type-checked" until a Windows session observes them.

---

## 1. Palette follow-ups

### 1.1 Mouse rows (shared overlay work)

The palette is keyboard-only, and so are quick open and the outline. This is the
single most noticeable "not finished" feel of the pickers, and it is one unit for all
three pages - the row model is the same `ListOverlay`.

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Keyboard only | Today | 0 | **Reject** as the final state: a user will click |
| B. Click selects, Up accepts the same row | Down on a row selects it, Up over the selected row accepts; click-away cancels; wheel moves | ~1 unit, 3 pages for free | **Recommend** |
| C. Click runs immediately on Down | One event, no Up pairing | tiny | **Reject**: an accidental drag-press runs `Quit` |
| D. Hover highlight | Needs `MouseKind::Move` (the host sends no move today) | host + app | **Option** after bring-up |
| E. Wheel scrolls the list | Needs `move_clamped`; the list is at most 10 rows | tiny | **Option**, fold into B |

Design for B:

- Add `ListOverlay::select(position)` (a position in the *filtered* order, clamped)
  and use it from a new `App::handle_overlay_mouse`.
- In the Picker arm of `handle`, route `Event::Mouse` and `Event::Wheel` there instead
  of dropping them (`app.rs:1388-1399`). The sheet keeps dropping them.
- Hit test with `overlay_layout()`: row index
  `((y - rect.y - OVERLAY_PADDING - header_height) / row_height).floor()`, valid only
  inside `[0, visible_rows)`; the filtered position is
  `window_start(selected, filtered, visible_rows) + row`. Clamp x to the panel.
- `Down` inside a row selects; `Up` accepts when the pointer is still over the
  selected row; `Down`/`Up` outside the panel cancels on Down only (click-away);
  header/footer clicks do nothing. `DoubleClick` accepts.
- Wheel: `move_clamped(±3)` (new) rather than `move_by` (wraps - disorienting at the
  ends) or `move_page` (no-op when the list fits one page).

Tests: click row 3 selects it; Down row 3 + Up elsewhere does not accept; Down+Up on
one row dispatches (use `Settings`, then close the sheet); click-away cancels; wheel
clamps; header click is a no-op; the document is never edited while the overlay is
open; the same tests run against quick open and the outline (a shared helper).

### 1.2 Live rebuild while the palette is open

The palette is a snapshot (report, limitations). Options:

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Snapshot | Today; reopen to refresh | 0 | **Reject** for the one field that can change |
| B. Rebuild when `is_dirty` changes | After the event, if the Commands page is open and the flag differs from before, `rebuild_commands` | ~20 lines + 2 tests | **Recommend** |
| C. Rebuild on every event while open | Always fresh | one allocation per keystroke | **Reject**: wasteful and can re-rank under a typing user |
| D. Rebuild on a timer | Pointless | - | **Reject** |

B is exact because `is_dirty` is the only context input that can change while the
page is open (fact 3). Implementation: capture `dirty_before` at the top of
`handle`, and after dispatch reconcile once; or call `rebuild_commands` in the
`Event::Saved` arm when the page is open - the reconcile is more robust with the same
cost. `set_items` keeps the query and the selected id; if the selected command
vanished (`Save` accepted... no, accepting closes; `Save` selected and a Ctrl+S clears
it), the selection clamps to the first row - test that.

Tests: open the palette on a dirty saved document, Ctrl+S, answer `Saved`; `Save` is
gone, the query survives, the selection is in range. Also: a save that fails keeps
`Save` listed (`SaveFailed` does not change the dirty flag).

### 1.3 Keybinding display: one source

| Option | Where the chord text lives | Verdict |
|---|---|---|
| A. Hand-written `detail` (today) + a parsing test | `commands.rs` | **Reject** as the final state: two sources that only a test couples |
| B. `ShellAction::label()` const fn, `detail = Some(ShellAction::Save.label())` | next to `shell_shortcut` | **Recommend** |
| C. Derive from the keymap (`KeyEvent -> label`) | inverted table, more code | **Reject**: no gain |
| D. Platform-adaptive labels (`Cmd` on macOS) | - | **Reject**: the Windows shell is the product; the macOS Kern is another codebase |

B has a module-layout consequence: `commands.rs` is documented as depending on no
`App`, and `ShellAction` lives in `app.rs`. Move `ShellAction` + `shell_shortcut`
into a small `kern-shell/src/shortcuts.rs` and re-export them from `lib.rs`; then
`commands.rs` can use the type without importing the app. `label` must be `const fn`
because `COMMANDS` is a `const`.

The reverse test then strengthens: every `Command` whose action has a shell chord
carries exactly `Some(label)`, labels are unique, and each label parses back through
`shell_shortcut`. `ClosePicker`'s `Esc` is not a `ShellAction` (Escape is handled by
the overlay key handler), so it stays a literal and is documented as the one exempt
detail.

### 1.4 Recent commands

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. None | Today | 0 | **Option**: the palette has 11 rows; MRU matters at 30+ |
| B. In-memory MRU | Last 5 actions first on an empty query | small | **Option** |
| C. Persisted MRU | New `Config` field, version/normalization | config schema decision | **Option** only with a product call |
| D. "Repeat last command" row | One row | tiny | **Reject**: the palette is a launcher, not a macro recorder |

B breaks the documented "empty query is `COMMANDS` order" contract and the 033 tests
that rely on it; that is the real cost, not the code. Defer until the list grows.

### 1.5 Nested menus / submenus

| Option | Behavior | Verdict |
|---|---|---|
| A. Flat list | Today | **Recommend** |
| B. Category prefix in the query (`file:`, `edit:`) | A parser in the query | **Option** when the list is large |
| C. Real submenu pages | A second overlay state, a stack, back navigation | **Reject** for v1 |
| D. Non-selectable group headers | The overlay has no disabled rows | **Reject** |

Flat with good labels and the detail column is the right shape at this size. If the
registry grows past ~40, add a `category` field for the prefix filter and a future
menu grouping - not nested pages.

### 1.6 Command arguments

| Option | Example | Cost | Verdict |
|---|---|---|---|
| A. One row per value | `Theme: Light`, `Theme: Dark`, ... | table grows; `from_id` needs an id per variant | **Option** |
| B. Cycling rows | `Cycle theme`, `Cycle readable width` | one `Action` each, dispatch reads live config | **Recommend first** |
| C. Inline syntax (`readable 640`) | Query parser | **Reject** for v1 |
| D. A second-stage argument prompt | Reuses the query field as an input | a unit of its own | **Option** later |

B is the cheapest useful step: `Action::CycleTheme` and `Action::CycleReadableWidth`
stay argument-free (`from_id` keeps working), the dispatch reads `self.config` and
applies through `apply_settings`, and a status message can say what was chosen
(`Theme: Dark`). A parametric `Action::SetTheme(ThemeChoice)` is Copy today but
forces `Action::ALL` to enumerate every value and `id()` to encode it - do that only
if direct selection is a product requirement. A free-form prompt (D) is worth it
only for values with many choices (font size), after bring-up.

### 1.7 Disabled commands and reasons

| Option | Behavior | Verdict |
|---|---|---|
| A. Hidden when unavailable | Today | **Recommend** for v1 |
| B. Dimmed row with a reason | Needs `ListItem` disabled state, accept skipping, paint | **Option** |
| C. Queryable hidden set (`?save`) | A UI mode in a query string | **Reject** |
| D. "Show all commands" toggle row | One row that changes the context | **Reject**: a mode for a mode |

The `when` predicates encode real reasons (`nothing to save`, `no document`,
`settings file is read-only`), but a palette full of greyed rows is noise and B is
shared overlay work with a tricky accept rule. If B ever happens, unify the data
first: replace `when: fn(&CommandContext) -> bool` with
`availability: fn(&CommandContext) -> Availability` where `Availability` is
`Enabled` or `Disabled(&'static str)`, and derive `when` from it - one predicate,
no drift between what is hidden and what the reason says.

### 1.8 Menu bar reuse

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Native Win32 menu | Host-owned `HMENU`, `WM_COMMAND` -> `Event::RunCommand(Action)` | small app change, host work | **Option** after bring-up |
| B. Painted in-window menu | New chrome, mouse, paint | large | **Reject** |
| C. No menu; palette is the surface | Today | 0 | **Recommend** for v1 |

The registry is already the menu vocabulary: A needs one public event
(`Event::RunCommand(Action) -> run_command`) and a host mapping. Do not add the event
now - it would be dead API until a second caller exists. If A happens, generate the
accelerator table from the same `ShellAction::label()` source (1.3) or the menu will
drift from the key table, and no Linux test can see the `.rc` accelerators.

### 1.9 Page switching and small items

- **Page switch replaces the query** (`open_with`) - keep it; a file filter is not a
  command filter. Documented in 032 §1.8, unchanged.
- **Ctrl+Delete** (delete word forward) is missing while Ctrl+Backspace exists -
  tiny symmetry fix in `ListOverlay`.
- **The count is "matching/available"** (fact 14). Fine while unavailable rows are
  hidden by design; if 1.7 B lands, the count can become "matching/all".
- **`Close picker` is a no-op when accepted from the palette** (accept already
  closed the overlay, then `overlay_cancel` finds it closed). Harmless; document it
  or drop the row from the palette and keep it for a future menu.
- **`Home`/`End` with no rows** set the selection to 0; `selected()` still returns
  `None` because the filtered list is empty. Total, no fix needed.
- **Duplicate `Repaint`** after accepting (the palette pushes one, some commands
  push another) - harmless; dedupe only if effects ever get expensive.

---

## 2. DirectWrite pure half - the exact unit

KU-win-032's refinement §3 drafted this split. It has not been built, and none of
its facts changed with 033. This section pins it as a unit card: scope, API,
acceptance tests and what Linux can prove.

### 2.1 Why this is a unit and not "the adapter"

DirectWrite is COM on Windows, but its *decisions* are pure: how a style maps to a
shape request, how UTF-16 cluster metrics become the layout's UTF-8 clusters, what a
recorded fixture looks like, how a mock simulates fallback. Building those on Linux
means the eventual adapter is a thin mapping written in one Windows session, not a
design done blind. `GdiMetrics` has no shaper at all, so this is also the first real
shaping seam in the product.

### 2.2 Unit card

```
Unit:      KU-win-034 - DirectWrite pure half (number is the orchestrator's call)
OWN:       windows/crates/kern-layout/**
DENY:      everything else (no Cargo.toml/Cargo.lock change)
Depends:   nothing new (kern-core and serde-dev already exist)
Windows:   none - no COM, no `windows` crate, no cfg(windows) code in this unit
```

Two reviewable halves, split if the diff grows:

- **(a) Style-aware shape seam + cache key** - `kern-layout/src/metrics.rs`,
  `kern-layout/src/layout.rs`.
- **(b) UTF-16 converter + fixtures + fallback table** - new
  `kern-layout/src/dwrite.rs`, `kern-layout/src/fallback.rs`, and a converter type in
  `kern-layout/src/replay.rs`.

### 2.3 Half (a): the style-aware shape seam

Today `shape(text)` cannot see bold/italic/code, so a DWrite backend would measure
every run with one format while the painter draws several.

```rust
// kern-layout, pure:
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShapeStyle {
    #[default]
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Code,
}

impl ShapeStyle {
    /// CODE wins; then STRONG|EMPHASIS; LINK, AUTOLINK, STRIKETHROUGH and MARKER
    /// do not change advances (they are paint, not metrics).
    pub fn from_set(styles: StyleSet) -> Self;
}

pub trait TextMetrics {
    // ... existing hooks unchanged ...
    /// Shape one run with a style. The default ignores the style and is exactly
    /// `shape`, so every existing backend keeps its behavior.
    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        let _ = style;
        self.shape(text)
    }
}
```

Layout already has the style: `display_line_atoms` matches `DisplayKind::Text { styles }`
and calls `push_text_atoms`; pass `ShapeStyle::from_set(*styles)` through and call
`shape_styled`. Hidden runs and widgets are unchanged; break opportunities stay
style-independent.

`CachingMetrics` is the sharp edge (fact 10): key `shapes` and the FIFO `order` by
`(ShapeStyle, String)`, make `shape(text)` delegate to
`shape_styled(text, ShapeStyle::Regular)`, and on a miss call
`self.inner.shape_styled(text, style)` - never `inner.shape` directly, or a backend
that overrides only the styled hook is bypassed. Counters keep their shape; the
docs that say "keyed by text" must say "(style, text)".

Acceptance tests:

- `from_set`: EMPTY -> Regular, STRONG -> Bold, EMPHASIS -> Italic, both ->
  BoldItalic, CODE -> Code (alone and unioned), LINK/AUTOLINK/STRIKE/MARKER ->
  Regular.
- A `StyledMockMetrics` whose Bold advance is 2x: wrapping, caret stops and hit
  testing consume the style (a bold word wraps earlier, its caret x grows).
- `CachingMetrics` differential: same text Bold then Regular -> two misses, two
  entries, different values; repeat -> two hits; capacity 1 evicts the older key.
- **The default path is byte-identical**: the whole existing golden/layout corpus
  passes unchanged with Regular. This is the regression gate for an S1 class change.

### 2.4 Half (b): `clusters_from_utf16`

DWrite reports clusters in UTF-16 code units; the layout speaks UTF-8 byte ranges.

```rust
// kern-layout/src/dwrite.rs, pure:
pub struct Utf16Cluster {
    pub start: usize,   // UTF-16 code units
    pub length: usize,  // UTF-16 code units
    pub advance: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShapeError {
    EmptyText { total: f32 },
    InvalidCluster { index: usize, start: usize, end: usize },
    InvalidAdvance { index: Option<usize>, advance: f32 },
    NoClusters,
    TotalTooSmall { total: f32, minimum: f32 },
    InvalidRun,
}

pub fn clusters_from_utf16(
    text: &str,
    clusters: &[Utf16Cluster],
    total: f32,
) -> Result<ShapedRun, ShapeError>;
```

Rules (each tested):

1. **Boundary map.** Map every UTF-16 boundary to a UTF-8 byte offset. A boundary
   inside a multi-unit char snaps to the char's end - a caret can never enter a
   char. The map has `text.encode_utf16().count() + 1` entries.
2. **Convert and drop.** `start..start+length` in units becomes bytes; empty ranges
   are dropped; inverted or past-the-end ranges are `InvalidCluster` (loud, not
   clamped).
3. **Sort and merge.** Stable sort by start; merge only overlaps (`start < prev.end`),
   never touching ranges (normal clusters tile). A merged cluster's advance is the
   sum of its parts - a documented total-input policy, since DWrite does not overlap.
4. **Gaps.** Attach a gap to the preceding cluster; a leading gap extends the first
   cluster back to 0, a trailing gap extends the last to `text.len()`. The result
   tiles the text.
5. **Validate.** Advances and total finite and non-negative; no clusters for a
   non-empty text is `NoClusters`; `total < sum - last.advance` is `TotalTooSmall`
   (layout would derive a negative last atom); finally `ShapedRun::is_valid_for(text)`
   else `InvalidRun` (a converter bug).
6. **Empty text.** Accept only no clusters and `total == 0`; anything else is
   `EmptyText`.
7. **Order.** Never reorder: RTL stays logical. DWrite's RTL placements are visual
   order; feeding them here is the adapter's bug, and visual RTL is a declared v1
   limitation.

Test cases: ASCII; combining acute (one cluster over two chars); `fi` ligature;
kerning pair (total < cluster sum); ZWJ emoji; astral surrogate pair; a boundary
split inside a surrogate; CJK; zero advance; gap; overlap; unsorted input; duplicate
range; empty text (ok and with clusters); non-finite advance; total below the last
cluster; cluster past the end; Hebrew/Arabic logical run.

### 2.5 Converter fixtures (replay)

The existing `MetricsFixture` v1 is layout replay in UTF-8 byte ranges
(`replay.rs:58-95`) - keep it. Add a separate converter fixture, also version 1:

```json
{
  "version": 1,
  "text": "a\u0301b",
  "source": "synthetic",
  "clusters": [
    { "start": 0, "length": 2, "advance": 9.0 },
    { "start": 2, "length": 1, "advance": 8.0 }
  ],
  "total": 17.0
}
```

- `start`/`length` are UTF-16 code units (what DWrite reports); `text` is UTF-8;
  `source` is `synthetic` or `recorded` (a serde enum, lowercase).
- `deny_unknown_fields`, version check (only 1), and `shaped() -> Result<ShapedRun,
  ShapeError>` that runs the converter.
- Same gating as today: `cfg(test)` or the `testkit` feature, serde optional.
- Synthetic fixtures are hand-written; recorded ones need a Windows recorder
  (`#[cfg(windows)]`, type-checked only) - out of scope, but the `source` field keeps
  the claim honest from day one.
- Inline JSON in unit tests is enough; recorded files can live under
  `kern-layout/tests/fixtures/` when they exist.

### 2.6 Fallback table

A deterministic oracle for what the adapter's `IDWriteFontFallback` should do, used
by tests and a mock - never the runtime source of truth:

```rust
/// Test oracle, NOT the runtime source of truth: the adapter asks DWrite.
pub fn fallback_family(ch: char) -> Option<&'static str>;
/// (start inclusive, end exclusive, family), sorted, non-overlapping.
pub const FALLBACK_RANGES: &[(u32, u32, &'static str)];
```

Cover CJK (incl. ext A/B), Hiragana/Katakana, Hangul, emoji, symbols, math, Arabic,
Hebrew, Thai, Devanagari. Tests: sorted, non-overlapping, non-empty families, a
representative char per range at both ends, `None` for ASCII/Latin-1. Keep it in a
dev-only module (`cfg(any(test, feature = "testkit"))`) so it never ships as truth.

### 2.7 What Linux can prove

| Deliverable | Testable on Linux | How |
|---|---|---|
| `ShapeStyle::from_set` + layout threading | yes | `StyledMockMetrics` differential + the existing corpus |
| `CachingMetrics` style key | yes | counters and `shaped_len` |
| `clusters_from_utf16` | yes | pure unit tests + inline fixtures |
| Converter fixture loading | yes | serde round-trip, unknown-field rejection |
| Fallback table | yes | range oracle tests |
| DWrite adapter, COM, glyph runs, recorder | **no** | a Windows host, later |

### 2.8 Gates, non-goals and split rule

Gates: `cargo test --workspace`; clippy `-D warnings` on the host **and**
`--target x86_64-pc-windows-gnu`; `cargo fmt --all -- --check`; no new dependency;
no `cfg(windows)` line.

Non-goals: COM interfaces, `IDWriteFactory`, font files, glyph ids/runs, painting,
bidi reordering, the adapter, the recorder.

Split rule: if the diff exceeds ~600 lines or the cache-key review raises doubt,
land (a) first - it is independently valuable (the painter's style variants) - then
(b). Both are pure and independently reviewable.

---

## 3. Benchmark packet, latency log and BRING-UP refresh

### 3.1 What exists and what is missing

Exists: `kern-bench` (core workloads, SHA-256 fixture identity, environment capture,
warmup, batch means, type-7 percentiles, CV gate, JSON report, `--baseline`
regression mode), `windows/BRING-UP.md`, the smoke script.
Missing (facts 11-13): shell rows, `windows/benchmarks/`, `KERN_LATENCY_LOG`, a
current BRING-UP, and any host observation.

### 3.2 The packet to build now

```
windows/benchmarks/
  README.md      # claim rules, row catalog, how to run, baseline policy
  claims.md      # template: claim | evidence (command/screenshot) | machine | date | status
```

README: purpose; the headless-vs-host split; each row's unit and the question it
answers; how to run (`cargo run -p kern-bench --release`); where reports go (not
committed by default; a local baseline only); the rule that every host claim in
`claims.md` needs a screenshot or a command and starts `unverified`.

### 3.3 Shell rows (all headless, `App<MockMetrics>`)

`kern-bench` can depend on `kern-shell` without a cycle. On Linux these rows are
honest for the state machine and the paint plan, **not** for GDI/DWrite. Keep the
12 core rows unchanged.

| Row | What it measures | Fixture | Notes |
|---|---|---|---|
| `app_open_ms` | `App::from_text` + first layout | 3.8 MB | Not I/O |
| `keystroke_roundtrip_ms` | insert one char + `paint_plan` + Backspace | small | Same document every sample |
| `paint_plan_ms` | `paint_plan` only, fixed viewport | 3.8 MB | No state change |
| `quick_open_open_ms` | recents list + page open | pre-created temp files | `recent_items` does `path.exists()`: create files outside the timed region |
| `outline_open_ms` | heading extraction + rows + open | 3.8 MB | |
| `outline_accept_ms` | accept a middle heading (`set_caret` + follow) | 3.8 MB | |
| `palette_open_ms` | `Event::CommandPaletteRequested` | 3.8 MB | The new feature |
| `palette_query_ms` | open + type two chars | 3.8 MB | Filter over 11 rows |
| `palette_accept_ms` | open + query `close` + Enter (`ClosePicker`) | 3.8 MB | Repeatable: the page closes |
| `find_query_ms` | open find, set a query, find next | 3.8 MB | Regression guard |

Wiring: add `kern-shell.workspace = true`, a `Metric` variant per row (the `ALL`
array length changes; `cli_contract` and the `ALL`-enumerating tests need updating),
and a shell workload that owns one `App<MockMetrics>` per row, built outside the
timed region where the row is about an action.

### 3.4 Row design rules

- **No I/O in the timed region** (quick open is the trap).
- **Reset between samples**: a keystroke row inserts then deletes; a picker row opens a
  fresh page.
- **Batch means, warmup, CV gate** - the harness already does this; no single lucky
  point.
- **One fixture, machine and profile per report**; the packet says a Linux
  MockMetrics number is not a Windows claim.
- **Do not gate noisy rows.** A regression gate needs a same-machine baseline; ship
  no committed baseline.

### 3.5 `KERN_LATENCY_LOG`

It is still prose (fact 12). Implement the pure half now:

```rust
// kern-shell/src/latency.rs, compiled on every platform
pub enum Phase { Message, Handle, Plan, Paint, Present }
pub struct LatencyLog { /* File, Instant, header_written */ }
impl LatencyLog {
    pub fn from_env() -> Option<Self>;              // KERN_LATENCY_LOG=<path>
    pub fn open(path: &Path) -> std::io::Result<Self>;
    pub fn record(&mut self, event: &'static str, phase: Phase, elapsed: Duration);
}
```

- Format: a header line `# kern-latency v1`, then one CSV line per record
  `monotonic_us,event,phase,dur_us` (the timestamp is relative to the log's creation,
  not wall clock). Append mode, header only when the file is empty, flush per line.
- Privacy by construction: `event` is `&'static str`, `phase` is an enum, durations
  are numbers - no text, query, path or title can be logged.
- Overhead: one `Option<LatencyLog>` at startup; disabled costs a branch.
- Call sites (Windows-only, type-checked here): around the `WndProc` dispatch
  (`Message`), `App::handle` (`Handle`), `paint_plan` (`Plan`), the GDI paint
  (`Paint`) and the present/`BitBlt` (`Present`).
- Headless tests: exact line format, header once across reopen, append + flush (read
  back), phase names, a record around a real `App::handle` call, and `open` over a
  temp path. Do **not** test `from_env` by mutating the process environment in a
  parallel test runner (`set_var` is unsafe in edition 2024 and global): keep the
  env read a thin wrapper and test the pure path.

### 3.6 `BRING-UP.md` refresh

Rewrite it - a stale checklist is worse than none because the session trusts it.

- Remove the latency-log sentence at line 68 (or point it at 3.5) and the stale gap
  at line 72.
- Add a "what shipped" paragraph: quick open + recents, outline, command palette,
  settings sheet, themes, readable width, links + status line, IME, DPI.
- Restructure the validation sequence: build/test/clippy; launch both fixtures;
  editing matrix; file/encoding matrix; find/replace; **pickers** (quick open,
  outline, command palette: open/filter by label and chord/page switch/Enter/Escape/
  stacking with find and sheet/Quit prompt/clear recents/settings command); settings
  sheet; readable width at DPI; links/status; IME; DPI; packaging; smoke + bench +
  latency log.
- Palette-specific host checks: the Ctrl+Shift+P chord actually reaches the app
  (`WM_KEYDOWN` Shift handling), the GDI overlay paints rows/details/footer, the
  accept of every command does what its shortcut does, and the quit prompt appears.
- Add claims discipline (3.2) and both known flakes: the pid-dependent quick-open
  test and the `cli_contract` timing test (only the latter is listed today).
- Add the GNU cross-check next to the MSVC build.

### 3.7 What is host-only

The Windows numbers, the recorded fixtures, the packaged zip, the screenshots and
every claim in `claims.md`. The packet, the rows, the latency module and the
BRING-UP rewrite are all buildable now.

---

## 4. Usable vs v1-complete, and what to declare

### 4.1 The two bars

**Usable** (a person can do real work): the Windows build launches, opens a Markdown
file, edits with keyboard/mouse/IME, saves without data loss, finds/replaces,
navigates with quick open and the outline, runs commands from the palette, changes
settings, survives DPI changes and a 3.8 MB document.

**v1-complete** (shippable): usable, plus a portable zip, a command surface (the
palette now exists headless), and a claims file where every host claim is observed
with a screenshot or a command - plus an explicit limitations list. **A Windows
bring-up is the gate**: without a host the project cannot cross either bar no matter
how many headless units land.

### 4.2 The gap table (updated from 032)

| Item | State | Call |
|---|---|---|
| Core editing (layout/view/shell/hit/undo) | done, headless-tested | v1 gate: keep green |
| File lifecycle (encodings, atomic save, dirty) | done | v1 gate |
| Find/replace | done | v1 gate |
| Settings/theme | done; custom palette not persisted | small fix, then v1 |
| Links + status line | done, host unverified | v1 gate after bring-up |
| Readable width | done, host unverified | v1 gate after bring-up |
| Quick open + recents | done headless; GDI overlay unverified | v1 gate after bring-up |
| Outline overlay | done headless; GDI overlay unverified | v1 gate after bring-up |
| **Command palette** | done headless; GDI overlay unverified | v1 gate after bring-up |
| **Menu bar** | none | not required if the palette is the surface |
| **Running on Windows at all** | never run | **the single biggest v1 gap** |
| DirectWrite shaping | pure half not done; GDI monospace | v1 gate if shaping is identity, else a declared limitation |
| Mouse in overlay rows | not done (keyboard-only) | usable-polish |
| New document | no `Event::New` | small v1 gap |
| Custom palette persistence | in-memory only | small fix |
| IME/DPI | headless done | host-verify |
| R1b plan chrome | partial; strikethrough not painted | v1 polish |
| Images / math / Mermaid | placeholder / none | declared limitation |
| Tabs / multi-document | one document per window | declared limitation |
| Accessibility (UIA) | none | declared limitation |
| Installer / signing | portable zip only | declared limitation |

### 4.3 What remains before "usable", in order

1. **A Windows bring-up session** - build, launch, paint, input, dialogs, IME, DPI,
   packaging. Nothing headless substitutes.
2. **Overlay mouse rows** (§1.1) - the pickers are keyboard-only; a user will click.
3. **New document** - a small file-lifecycle unit (`Event::New`, dirty guard, reset
   path/save point/meta/undo/title), the prerequisite for a File > New command.
4. **A shaping decision** - the DWrite adapter (§2) or an explicit "GDI monospace"
   limitation accepted by the product.
5. **Custom palette persistence** - closes a real data-loss surprise.
6. **Claims + limitations in the docs** - the honest final step.

### 4.4 Declared v1 limitations (candidate list)

- One document per window (no tabs).
- Images render as placeholders; math and Mermaid are not rendered.
- GDI monospace with one font unless the DirectWrite adapter lands (and even then,
  no font picker).
- Bidi/RTL editing is logical order only; no visual RTL caret movement.
- No accessibility tree (UIA), no screen-reader support.
- Portable zip only; no installer or code signing.
- No persistent outline sidebar - the overlay is the navigation surface.
- No multi-caret editing, no extensions/plugins.
- The find strip has no native edit control (keyboard-only fields).
- Latin-1 is a fallback decode: saving a Latin-1 file may upgrade it to UTF-8.
- Custom themes are not persisted.
- The palette (until the follow-ups land): no mouse rows, no submenus, no command
  arguments, no recent commands, no disabled-with-reason rows; labels are English;
  shortcut details are display strings tied to the key table by tests.

### 4.5 The bring-up is the gate

Every row above marked "host unverified" is a claim with no observation. The
program's own rule - no claim without a run - means the bring-up session is not one
unit among many; it is the only thing that can turn the Windows side from
"type-checked" into "works". Do not spend another cycle on visible features before
scheduling it.

---

## 5. Stop adding features and focus on bring-up readiness?

**Recommend: yes**, with a short, explicit exception list. Every new feature adds
host surface that has never run; the marginal value of another headless unit is now
below the value of making the one Windows session efficient, complete and honest.
The palette was the last cheap visible feature that completed a family (files /
outline / commands) and gave `ClearRecentFiles` a home.

What the readiness packet contains (in order):

| Deliverable | Why now | Effort |
|---|---|---|
| `BRING-UP.md` rewrite (§3.6) | It is currently wrong; the session trusts it | 0.5 |
| `windows/benchmarks/` packet + claims template (§3.2) | Makes every later claim evidence-backed | 0.5 |
| Shell bench rows (§3.3) | Quantifies the newest surfaces headless | 1 |
| `KERN_LATENCY_LOG` pure module (§3.5) | The only host timing instrument | 0.5 |
| `windows/LIMITATIONS.md` (or a section in BRING-UP) | v1-complete needs an explicit list | 0.25 |

Exceptions worth doing before or alongside it:

- **Overlay mouse rows** (§1.1) - a first bring-up session will try to click; it is
  small, shared by three pages and fully headless-testable.
- **Custom palette persistence** - a one-hour config fix for a real data-loss
  surprise.
- **The DWrite pure half** (§2) - only if shaping is a v1 identity requirement.

Not now: menu bar, submenus, argument prompts, recent commands, disabled rows,
images, tabs, R1b plan chrome, a11y. Each is real, none is on the path to the first
working Windows session.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Bring-up readiness packet** (bench rows + latency log + BRING-UP + claims + limitations) | 3 | 2 | 0.5 | 1.2 | A multiplier for every host claim; BRING-UP is currently wrong |
| 2 | **Overlay completion bundle** (mouse rows + wheel + live rebuild + preselect) | 3 | 1.5 | 0.5 | 1.5 | Finishes all three pickers; one shared unit |
| 3 | **DWrite pure half** | 3.5 | 2.5 | 1 | 1.0 | De-risks the adapter; no visible change yet |
| 4 | **Config + file basics** (custom palette persistence, New document) | 2 | 1 | 0.5 | 1.33 | Small, closes real gaps |
| 5 | **Menu bar** (native, reuse `run_command`) | 1.5 | 2 | 0.5 | 0.6 | Only after bring-up; palette covers v1 |
| 6 | **R1b plan chrome** (code bg, quote bars, table rules, task boxes, strikethrough) | 2.5 | 2.5 | 1 | 0.71 | Most visible WYSIWYG gap |
| 7 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a renderer |
| 8 | **Tabs / multi-document** | 4 | 4.5 | 3 | 0.53 | Product decision first |
| 9 | **Accessibility (UIA)** | 2 | 4 | 2 | 0.33 | Large, v1 limitation |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host exists |

The two I would pick now:

1. **Bring-up readiness packet.** With no host, this is the highest-leverage
   preparation: it makes the eventual session complete and every claim honest, and
   it is entirely headless.
2. **Overlay completion bundle.** The three pickers are the main navigation surface
   and the palette just made the family complete; mouse rows plus the live rebuild
   finish them in one shared, well-testable unit.

Swap rules: if a Windows host is expected this cycle, the **bring-up session**
replaces both; if shaping is a v1 identity requirement, the **DWrite pure half**
replaces #2; if visible polish matters more, **R1b plan chrome** is the alternative.

---

## 7. Open questions

1. Is native shaping a v1 identity requirement, or a declared limitation with the
   adapter first after bring-up? (It decides §2's rank.)
2. Do we want mouse in the overlay before the first host session, or is keyboard
   enough for a bring-up?
3. Should the palette persist recent commands - and does that justify a config
   version bump?
4. Are view commands (theme, readable width) wanted in the palette, and as cycling
   rows or one row per value?
5. Is a native menu bar wanted after bring-up, or is the palette the only command
   surface?
6. When is the first Windows host session? Every host-gated item waits on it.
7. Should unavailable commands ever be visible with a reason, or stay hidden?
8. Which limitations in §4.4 are acceptable to ship, and which are blockers?
9. Should `Save` stay hidden on a clean document (today) or be shown disabled? If
   disabled rows never land, hidden is the answer.
10. When tabs land, does `has_document` derive from the active document (it is a
    constant today)?
