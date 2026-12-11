# KU-win-032 refinement ideas - after the outline overlay

Advisory brainstorm for what follows KU-win-032. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

What landed in 032 (per the build report): `outline.rs` (`OutlineItem`,
`outline_items`, `outline_rows`, `EMPTY_HEADING`), one picker slot with
`PickerKind::{Files, Outline}`, Ctrl+Shift+O, outline accept = caret jump + follow
scroll, kind-specific overlay paint, the extended modal table, 10 unit + 14
integration tests (including a seeded randomized one), and a documented
pre-existing quick-open flake. The GDI outline paint and the Win32 shortcut are
type-checked only: this environment has no Windows host.

---

## 0. Facts found while reading (they shape every section below)

Paths are relative to `windows/crates/`.

1. **The overlay slot is one picker with a page enum.** `Picker { kind, overlay }`
   and the private `PickerKind::{Files, Outline}` (`kern-shell/src/app.rs:685-728`).
   A third page is one enum variant plus the exhaustive matches - there is no
   second overlay to stack.
2. **Opening a page resets the query; `set_items` does not.** `ListOverlay::open_with`
   clears the query and rebuilds (`overlay.rs:117-125`); `set_items` keeps the
   query and the selected id (`overlay.rs:179-183`). Page switches currently go
   through `open_with`, so a query never survives a Ctrl+P / Ctrl+Shift+O switch.
3. **The overlay has no arbitrary selection.** Only `select_first`, `select_last`,
   `move_by` and `move_page` (`overlay.rs:223-271`). Preselecting the heading at
   the caret, or clicking a row, needs a `select(index)` / `select_by_id`.
4. **Accept closes first, then acts.** `overlay_accept` calls
   `ListOverlay::accept` (which sets `open = false`) and then matches the kind:
   files emit `Effect::OpenPath`, the outline parses the row id back to a source
   offset and calls `EditorState::set_caret` (`app.rs:2990-3003`). `set_caret`
   normalizes, seals the undo run, settles the layout and follows the caret
   (`kern-view/src/state.rs:576-585`) - one call does the jump and the scroll.
5. **The row id is the heading block start.** `outline_rows` uses
   `source.to_string()` as the id; the label is `"  ".repeat(level-1) + text`
   (`outline.rs:96-101`). The source is the first byte of the block line, i.e.
   **before** container markers and the ATX hash run (documented in the module
   docs and the 032 report).
6. **The filter haystack is `label + " " + detail`.** Level indentation is in the
   label today, and `detail` is `None` for outline rows (`overlay.rs:82-88`,
   `outline.rs:96-101`). Adding `H2` as detail would therefore also make `h2` a
   filter term, and it would take width from the label (the detail is elided to
   `OVERLAY_DETAIL_SHARE` of the content width).
7. **Ctrl+Shift+P is currently quick open.** `shell_shortcut` matches
   `Key::Char('p' | 'P')` without looking at Shift (`app.rs:3614-3632`), so a
   command-palette binding must add a Shift arm **before** the plain one.
   Ctrl+Shift+O works only because its Shift arm is first.
8. **`ShellAction` has no shortcut labels.** The display strings ("Ctrl+S")
   live in docs and tests; a palette that shows shortcuts would introduce a
   second source unless a tested reverse table is added.
9. **`Event::ClearRecentFiles` exists but nothing in the host triggers it.**
   It is handled (`app.rs:1497`) and there is no Win32 menu at all (no
   `CreateMenu`/`AppendMenu` in `win32.rs`). A command palette is the first
   surface that could expose it.
10. **`Config` is the settings state:** `theme`, `font_size`, `tab_width`,
    `readable_width`, `recent_files` (`config.rs:88-128`). A palette command
    changes it through the same `apply_settings` path as the sheet, including
    the coalesced/immediate save policy.
11. **Shaping is style-blind and `GdiMetrics` has no shaper.** Layout matches
    `DisplayKind::Text { .. }` and throws the `StyleSet` away
    (`kern-layout/src/layout.rs:839-848`); `push_text_atoms` calls
    `metrics.shape(text)` (`layout.rs:925-946`). `GdiMetrics` and `MockMetrics`
    override only `advance`/height/etc., so they get the default per-char shape.
    `CachingMetrics` keys shaped runs by `String` alone
    (`kern-layout/src/metrics.rs`, `CacheInner.shapes`).
12. **The existing replay fixture is layout replay, in UTF-8 bytes.**
    `MetricsFixture` v1 stores `{start, end}` byte ranges (`replay.rs:19-80`).
    A DirectWrite converter needs a separate UTF-16-unit fixture.
13. **`kern-bench` is core-only.** Its dependencies are `kern-core`, ropey,
    serde, serde_json and sha2 (`kern-bench/Cargo.toml`); there are no shell
    rows and no `windows/benchmarks/` packet.
14. **`KERN_LATENCY_LOG` is still prose.** It appears only in
    `BRING-UP.md:68` ("documented in the bench crate"); no code implements it.
15. **`BRING-UP.md` is stale and misleading.** Its known-gaps list still says
    "No settings UI, theme/dark mode, outline, or tabs" (`BRING-UP.md:72`)
    although the settings sheet, themes, readable width, links, the status line,
    quick open and the outline all shipped.
16. **There is no "New document" event.** `Event` has open/save/close but no
    New (`app.rs:129-255`); the app starts untitled and otherwise only opens
    files. A command palette would expose the gap immediately.
17. **The outline is a snapshot, and that is safe.** The overlay is modal, any
    document open closes it, and settings changes cannot change headings, so the
    list cannot go stale while it is open (032 report, limitations).

## 0.1 What must not regress

- **One overlay slot.** Quick open, the outline (and later the palette) are
  pages, never stacked lists. Switching pages keeps exactly one visible list.
- **The extraction contract.** Leaf level, marker-stripped display text,
  block-start source, document order, unique ids, empty headings kept.
- **Modal precedence.** Sheet > list overlay > find strip > editor; the sheet
  swallows both picker shortcuts, the overlay takes focus from the find strip
  (which stays open), Escape unwinds one layer.
- **The filter policy.** Case-insensitive subsequence over `label detail`,
  the documented ranking key, and the seeded oracle test.
- **Jump and scroll.** Accept never edits the document; `set_caret` is the one
  path and the viewport follows.
- **No claim without a run.** GDI paint, Win32 keys, DWrite, mouse rows and the
  latency log stay "type-checked" until a Windows session observes them.

---

## 1. Outline follow-ups

### 1.1 Level detail (`H2`)

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Keep indentation only | Today | 0 | **Reject** as the final state: once a filter hides parents, level is invisible |
| B. `detail = "H{level}"` | Right-aligned badge; also a filter term | 1 line + tests | **Recommend** |
| C. `H2` inside the label | Visible before the text; pollutes the label | small | **Reject**: the detail column exists for exactly this |
| D. A paint-only level column | New `OverlayRowPaint` field | paint plan + GDI | **Option** only if `h2` matching proves noisy |

B is one line in `outline_rows` (`ListItem::new(id, label).with_detail(...)`), but
it changes three things that need tests: the badge counts as filter haystack
(`h2` matches every level-2 heading), it shrinks the label budget (long-heading
elision test), and the detail is elided separately. It is worth it: the outline
is the one picker where a level is structural information and a filtered list
loses its indentation context. Empty headings get `H2` for free, which makes two
otherwise identical `(empty heading)` rows distinguishable.

### 1.2 Where the caret lands on accept (the block start is before the marker)

**Recommend** changing the jump target, not the extraction. `source` stays the
block start (the row identity and the documented contract), but
`Caret::before(source)` puts the caret **before** `> ` or `- ` of a container
heading. Typing there inserts before the container marker and can destroy the
heading: at `> ### Quoted`, one typed char changes the line to a paragraph.
For an empty heading (`#` alone) it is also before the hash run.

| Option | Target | Verdict |
|---|---|---|
| A. Block start (today) | Before every marker | **Reject**: the first keystroke can unmake the heading |
| B. First visible text offset | After container markers and the hash run | **Recommend** |
| C. Select the heading text | B plus a selection | **Option**, see 1.3 |
| D. After the whole heading line | End of line | **Reject**: jumps past the text |

Implementation: a `heading_content_start(index, block) -> usize` in `outline.rs`
walks the display map entries and returns the source start of the first non-empty
`DisplayKind::Text` entry; for an empty heading it returns the end of the last
non-line-break entry (after the hash run, before the line break). Store it on
`OutlineItem` as `content` (keep `source`), and on accept look the item up by
source (or make the row id the content offset - see below). Tests: quoted,
listed, ATX with closing hashes, setext, empty heading; jump into a quoted
heading, type one char, assert the heading is still a heading and the char landed
in its text.

The id question: today the id is `source`. Keeping it and re-finding the item on
accept is one linear scan over the headings (cheap, and the extraction is pure);
making the id the content offset is simpler but changes the established identity
and the seeded test's "accept lands on the row's source" invariant. I would keep
`source` as the id and add the lookup, because the source is also what a future
"select section" needs.

### 1.3 Section selection on accept

| Option | Gesture | Behavior | Verdict |
|---|---|---|---|
| A. Jump only | Enter | Today (with 1.2) | **Recommend v1** |
| B. Select the heading text | Shift+Enter | Heading content range | **Option** |
| C. Select the whole section | Shift+Enter | Heading start .. before the next heading of level <= current | **Option**, the useful one |
| D. Two-step (jump, then expand) | - | Needs extra state | **Reject** |

C is cheap to compute from the block index: `section_end(index, block)` scans
forward to the first heading with `level <= level` and takes its source, else the
document end, then trims trailing whitespace/line breaks. It gives "copy/delete/
move this section" in one gesture, which is the actual product value of an
outline. Risks: a heading inside a container can select across containers (the
range is still exact; document it), and Shift+Enter must be handled before the
plain Enter arm in `handle_overlay_key`. Define the exact range in tests: nested
subsections included, next same-level heading excluded, last section to document
end, trailing blanks trimmed.

### 1.4 Preselect the heading at the caret (new, small)

**Recommend.** Today the outline always opens on the first row, even when the
caret is in section 40. On open, select the last heading with
`source <= caret.offset` (first row when there is none), so Ctrl+Shift+O lands
near where you are and then the arrow keys move from there. Needs
`ListOverlay::select_by_id` (or `select(index)`), which 1.6 and the mouse work
also want. Tests: caret inside a section selects its heading; caret exactly at a
heading start selects it; caret before the first heading selects the first;
empty outline stays empty.

### 1.5 Breadcrumb (current heading path)

A `heading_path(index, offset) -> Vec<(level, text)>` is a small stack walk
over `outline_items`: pop while `top.level >= next.level`, push. It is pure and
worth having even if nothing paints it yet.

Placement options:

| Option | Where | Verdict |
|---|---|---|
| A. Status line segment | `H1 > H2 > H3`, elided from the left | **Option**: the status row is already crowded; needs a priority model |
| B. Outline query row | Above the list while open | **Reject**: the query row is for the query |
| C. Window title | Native chrome | **Reject**: the title is the file and dirty state |
| D. No paint, helper only | Tests and a future use | **Recommend now** |

I would land the helper with tests and defer the paint until the status line gets
a width-priority policy. A left-elided breadcrumb (`… > H2 > H3`) is the shape I
would use: the deepest heading is the useful one.

### 1.6 Outline of the current selection

| Option | Content | Verdict |
|---|---|---|
| A. Whole document always | Today | **Recommend v1** |
| B. Headings inside a non-empty selection | Cheap filter | **Reject**: the list silently changes content |
| C. A query mode (`@selection`) | Explicit | **Option** |
| D. Preselect at caret | 1.4 | **Recommend instead** |

B is a one-line filter but surprising: the same shortcut shows different content
depending on an invisible editor state, and the empty message ("No headings")
would lie. D captures the intent ("show me where I am") without changing what the
outline is. If selection-scoped navigation is wanted later, C makes it explicit
and testable.

### 1.7 Empty-heading policy

**Recommend keeping** the `(empty heading)` placeholder and the row. An empty
heading is a real, jumpable position; skipping it makes it unreachable from the
outline and a blank label is unselectable. Follow-ups: with 1.1 it gets an `H2`
badge; with 1.2 its caret lands after the hash run, not before it. If empty
headings ever become noise, the right toggle is a filter (e.g. hide rows whose
text is the placeholder), not silent skipping.

### 1.8 Picker page switching

**Recommend keeping today's behavior** (page switch replaces the query) and
documenting it in the palette unit. Options: per-page query memory (two saved
strings) is small but surprising; carrying the query across pages is meaningless
(a file filter is not a heading filter). Reject carrying, Option on memory.
A `#` (outline) or `>` (commands) prefix in quick open is a cute "go to anything"
Option, but it duplicates the three shortcuts and makes the query parser
stateful - defer until the palette has real usage.

### 1.9 Persistent outline sidebar (product decision)

| Option | Value | Effort | Risk | Verdict |
|---|---|---|---|---|
| A. Overlay only | Navigation on demand | done | 0 | **Recommend v1** |
| B. Persistent sidebar | Always-visible structure, click/scroll sync | 3 | 2 | **Open**: product call |
| C. Sticky heading breadcrumb at the top | Cheap context | 1 | 0.5 | **Option** |

B needs asymmetric insets (the readable-width inset code from 030 is the seam),
host paint, mouse, scroll sync, selection sync and a collapse state - it is a
unit of its own, and it competes with tabs for the same "window chrome" budget.
The brief's non-goal is right for v1. If the product wants persistent structure,
do B after the palette and bring-up, not before.

### 1.10 Small items worth folding into an overlay-polish unit

- **Mouse rows (Recommend).** The host already sends mouse events and the paint
  rows carry window-space `y`/`height`; a click maps to a row and to the
  filtered index through `window_start`. Handle it once for both pages, with
  click-away = cancel. Needs `ListOverlay::select`.
- **Match highlighting (Option).** The matcher returns only the first position;
  visible rows would need positions. This is the same work for quick open and
  the outline, so it belongs to a shared overlay unit, not to the outline.
- **IME into the query (Option).** A composition is cancelled when the overlay
  opens; composing into the query is the same work as the find fields.
- **Ctrl+Backspace exists; Ctrl+Delete does not.** Small symmetry fix in
  `ListOverlay`.
- **Outline paint golden.** Synthetic headings at a fixed width pin rows,
  indentation, the `H2` badge and the selected window - recents made the quick
  open golden machine-dependent, headings do not have that problem.

---

## 2. Command palette

### 2.1 Where it lives

**Recommend** a third page of the same picker: `PickerKind::Commands`, opened by
Ctrl+Shift+P, with `Event::CommandPaletteRequested` for symmetry with the other
two. The footer is `Up/Down | Enter run | Esc close`, the empty messages are
`No commands` / `No matching commands`, and accept closes the overlay before the
command runs (the same order as the outline). Ctrl+P and Ctrl+Shift+O switch
pages from it; the settings sheet swallows all three.

This is not a replacement for the settings sheet: the sheet adjusts a value with
Left/Right, the palette runs an action. A "Settings" command opens the sheet.

### 2.2 Registry shape

The registry should be pure data plus an action enum, in a new
`kern-shell/src/commands.rs` (no `App` dependency):

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Save, SaveAs, OpenFile,
    QuickOpen, Outline, Commands,
    Find, Replace,
    Settings, CycleTheme,
    SetReadableWidth(Option<f32>),
    ClearRecents,
    Undo, Redo, SelectAll,
}

pub struct Command {
    pub action: Action,
    /// Stable identity for selection stickiness and tests: "file.save".
    pub id: &'static str,
    /// Primary text, what the filter matches first.
    pub label: &'static str,
    /// Right-aligned shortcut, also matched after the label: "Ctrl+S".
    pub detail: Option<&'static str>,
    /// Whether the command is listed in the current context.
    pub when: When,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CommandContext {
    pub has_recents: bool,
    pub on_commands_page: bool,
}

pub const COMMANDS: &[Command] = &[/* input order = empty-query order */];

pub fn available(context: CommandContext) -> Vec<&'static Command>;
pub fn rows(commands: &[&'static Command]) -> Vec<ListItem>; // id, label, detail
```

Why an `Action` enum instead of storing `Event`s: several commands need current
state (`CycleTheme` reads the live theme, `SetReadableWidth` compares to it) and
some are not events (`Undo`). Why not reuse `ShellAction`: it is the key table's
vocabulary (it has no Settings-open, no theme, no clear-recents), and widening it
would make `shell_shortcut`'s match cover actions no key produces.

Dispatch in `app.rs`:

```rust
fn run_command(&mut self, action: Action, effects: &mut Vec<Effect>) {
    match action {
        Action::Save => self.save(effects),
        Action::QuickOpen => self.open_quick_open(effects),
        Action::CycleTheme => { /* clone config, next theme, apply_settings */ }
        // ... one arm per action, exhaustive by the compiler
    }
}
```

### 2.3 The first command set

| Group | Commands | Notes |
|---|---|---|
| File | Open file, Save, Save as | Save on untitled already asks for a path |
| Navigate | Quick open, Outline, Find, Replace | Opening find from the palette closes it first |
| View | Settings, Cycle theme, Readable width off/640/800/1000 | Width presets are four rows or one cycling row |
| Privacy | Clear recent files | The first surface for an existing event |
| Edit | Undo, Redo, Select all | Optional; harmless, but keyboard-native |

Deliberately **not** in v1: font size/tab width (the sheet owns them and a font
change is a full re-layout), copy/cut/paste (need editor focus), close/quit
(destructive, needs the save prompt), and "New document" (no `Event::New` yet -
see 5.5).

### 2.4 Shortcut labels: one source

`detail` is display text and filter text, so it must not drift from
`shell_shortcut`. **Recommend** `ShellAction::label() -> &'static str`
("Ctrl+S", ...) and a table-driven test that parses each label back into a
`KeyEvent` and asserts `shell_shortcut(key) == Some(action)`. Commands with no
shell shortcut (theme, width, clear recents) carry `None` or a non-shell label
and are exempt. This keeps one authority for the chord and makes the palette's
hint honest.

### 2.5 Keybinding details

- Add `Key::Char('p' | 'P') if shift => ShellAction::Commands` **before** the
  plain Ctrl+P arm (`app.rs:3628`), otherwise Ctrl+Shift+P stays quick open.
- Every `match shell_shortcut` site (editor, find, sheet, overlay - `app.rs`
  has four) gets the new arm; the compiler enforces it.
- Under the overlay: same-page toggles closed, other-page switches, with the
  Commands page being just another page.

### 2.6 Tests

- Registry: ids unique; every `Action` appears exactly once; `available`
  filters by `when`; rows carry label + detail.
- Dispatch: one test per action (exhaustive match is compile-checked; the test
  asserts the visible outcome - effect, config change, caret, page).
- Shortcut labels: the reverse-table test.
- Palette page: open/filter/accept/close; page switching; sheet stacking;
  paint rows and footer.
- Extend the seeded randomized outline test with a palette page (or a sibling
  test with the same model): random shortcuts/keys/queries, assert the page and
  query state, no document edits under the modal, and that accepting a command
  never leaves the palette open.

---

## 3. DirectWrite pure half: the unit definition

### 3.1 Why this split

DirectWrite is COM on Windows, but almost all of its *decisions* are pure: how
styles map to shape requests, how UTF-16 cluster metrics become the layout's
UTF-8 clusters, what a recorded fixture looks like, and how a mock simulates
fallback. Defining those on Linux means the eventual adapter is a thin mapping
written in one sitting on a Windows host, not a design exercise done blind.
`GdiMetrics` has no shaper at all (fact 11), so this is also the first real
shaping seam in the product.

### 3.2 Unit boundary and deliverables

One unit, no COM, no `windows` crate, no new dependency. Two reviewable halves;
split into two units if the diff grows:

- **(a) Style seam + cache key** - `kern-layout/src/metrics.rs`,
  `kern-layout/src/layout.rs`.
- **(b) UTF-16 converter + fixtures + fallback table** -
  `kern-layout/src/dwrite.rs` (new), `kern-layout/src/replay.rs`,
  `kern-layout/src/fallback.rs` (new, test-only).

HEADLESS: everything above, fully tested with `MockMetrics`. WINDOWS-ONLY: none
in this unit (the recorder for `recorded` fixtures is a later host unit).

### 3.3 Style seam and cache key

Today `shape(text)` cannot see bold/italic/code, so a DWrite backend would
measure every run with one format while the painter draws several.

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
    /// CODE wins, then the bold/italic combination; LINK, AUTOLINK,
    /// STRIKETHROUGH and MARKER do not change advances.
    pub fn from_set(set: StyleSet) -> Self;
}

pub trait TextMetrics {
    // ... existing hooks unchanged ...
    /// Shape one run with a style. The default ignores the style and is
    /// exactly `shape`, so every existing backend keeps its behavior.
    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        let _ = style;
        self.shape(text)
    }
}
```

`CachingMetrics` is the sharp edge: its shaped cache is keyed by `String` alone,
so after this change bold and regular of the same text must not share an entry
(a stale shape is an S1 wrong-placement bug).

- Key `(ShapeStyle, String)` for both the map and the FIFO order queue.
- `shape(text)` delegates to `shape_styled(text, ShapeStyle::Regular)`; on a
  miss `shape_styled` calls `self.inner.shape_styled(text, style)` (never
  `inner.shape` directly, so an inner backend that overrides only the styled
  hook is still reached).
- Counters stay the same shape (`shape_hits`/`shape_misses`); update the docs
  that say "keyed by text".
- `fingerprint` is unchanged: style is an input, not a property of the metrics.

Layout passes the style it already has: `DisplayKind::Text { styles }`
(`kern-core/src/display.rs:100`) carries the `StyleSet`, so
`display_line_atoms` calls `push_text_atoms(..., ShapeStyle::from_set(*styles),
metrics)` and `push_text_atoms` calls `shape_styled`. Widgets and hidden runs are
unchanged; break opportunities stay style-independent.

Acceptance tests for (a):

- `from_set`: EMPTY -> Regular, STRONG -> Bold, EMPHASIS -> Italic, both ->
  BoldItalic, CODE -> Code (alone and unioned), LINK/AUTOLINK/STRIKE/MARKER ->
  Regular.
- A `StyledMockMetrics` whose Bold advance is 2x: wrapping, caret stops and hit
  testing consume the style (a bold word wraps earlier and its caret x grows).
- `CachingMetrics` differential: shape the same text Bold then Regular - two
  misses, different values; repeat - two hits; the FIFO evicts the right key.
- The default path is byte-identical: the existing golden/layout corpus passes
  unchanged with Regular.

### 3.4 `clusters_from_utf16`

DWrite reports cluster positions and advances in UTF-16 code units; the layout speaks
UTF-8 byte ranges.

```rust
// kern-layout/src/dwrite.rs, pure:
pub struct Utf16Cluster {
    /// Start in UTF-16 code units.
    pub start: usize,
    /// Length in UTF-16 code units.
    pub length: usize,
    /// Advance of the cluster in pixels.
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

Rules, each tested:

1. **Boundary map.** Walk `text` once; map every UTF-16 boundary to a UTF-8 byte
   offset. A boundary at a char start is its byte start; a boundary **inside** a
   surrogate pair (or any multi-unit char) snaps to the char's end - a caret can
   never enter a char. The map is `Vec<usize>` of `text.encode_utf16().count()+1`
   entries.
2. **Convert and drop.** A cluster is `start..start+length` in units, mapped to
   bytes. Empty ranges (start == end) are dropped. An inverted range or one past
   the text's UTF-16 length is `InvalidCluster` (a host bug should be loud, not
   clamped).
3. **Sort and merge.** Sort stably by start (input order breaks ties). Merge
   only **overlaps** (`start < previous.end`), never touching ranges - touching
   is how normal clusters tile. A merged cluster's advance is the **sum** of its
   parts' advances (defined once in the docs; DWrite never overlaps, this is the
   total-input policy).
4. **Gaps.** Attach a gap to the preceding cluster; a leading gap extends the
   first cluster back to 0; a trailing gap extends the last to `text.len()`.
   The result tiles the text.
5. **Validate.** Advances and total must be finite and non-negative
   (`InvalidAdvance`). If no clusters remain for a non-empty text: `NoClusters`.
   If `total < sum - last.advance`: `TotalTooSmall` (layout would derive a
   negative last-atom advance). Finally require `ShapedRun::is_valid_for(text)`
   (`InvalidRun` - a converter bug, asserted in debug).
6. **Empty text.** Accept only no clusters and `total == 0`; anything else is
   `EmptyText` (a run with no text has no advance).
7. **Order.** Never reorder: RTL input stays in logical order. DWrite's glyph
   placements for RTL are in visual order; the adapter must not feed them here.
   That is a declared v1 limitation, not a converter feature.

Test cases: ASCII; combining acute (one cluster over two chars); `fi` ligature;
kerning pair (total < cluster sum); ZWJ emoji; astral surrogate pair; a boundary
split inside a surrogate; CJK; zero advance; gap; overlap; unsorted input;
duplicate range; empty text (ok and with clusters); non-finite advance; total
below the last cluster; cluster past the end; Hebrew/Arabic logical run.

### 3.5 Replay fixtures

The existing `MetricsFixture` (v1, UTF-8 byte ranges) replays layout; keep it.
Add a converter fixture, also version 1 but a different type:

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

- `start`/`length` are **UTF-16 code units** (what DWrite reports); `text` is
  UTF-8; `source` is `synthetic` or `recorded`.
- `deny_unknown_fields`, version check (only 1), and a `shaped()` method that
  runs `clusters_from_utf16`.
- Synthetic fixtures are written by hand and test the converter. Recorded ones
  need a Windows session and a small `#[cfg(windows)]` recorder that is
  type-checked only - out of scope here, but the `source` field keeps the claim
  honest from day one.
- Cases: the 3.4 list plus one RTL logical run. Inline JSON strings in unit
  tests are enough; a recorded file can live under `kern-layout/tests/fixtures/`
  when it exists.

### 3.6 Fallback table

A deterministic `Unicode range -> family` table used by `MockMetrics` and tests
as the oracle for what the adapter's `IDWriteFontFallback` should do:

```rust
/// Test oracle, NOT the runtime source of truth: the adapter asks DWrite.
pub fn fallback_family(ch: char) -> Option<&'static str>;
/// (start inclusive, end exclusive, family), sorted.
pub const FALLBACK_RANGES: &[(u32, u32, &'static str)];
```

Cover CJK (incl. ext A/B), Hiragana/Katakana, Hangul, emoji, symbols, math,
Arabic, Hebrew, Thai, Devanagari. Tests: sorted, non-overlapping, non-empty
families, a representative char per range (`fallback_family(c) == Some(family)`
at both ends), `None` for ASCII/Latin-1. Keep it in a dev-only module
(`cfg(any(test, feature = "testkit"))`) so it never ships as truth.

### 3.7 Out of scope and split rule

COM interfaces, `IDWriteFactory`, font collections, real font files, glyph ids,
glyph runs, painting, bidi reordering, the adapter, and any Windows recorder.
If the diff grows, split: **(a)** style seam + cache key; **(b)** converter +
fixtures + fallback table. Both are independently valuable: (a) unblocks the
painter's style variants, (b) unblocks the adapter.

### 3.8 Gates

`cargo test --workspace`; clippy `-D warnings` on the host **and**
`--target x86_64-pc-windows-gnu`; `cargo fmt --all -- --check`. The pure half
compiles everywhere; no `cfg(windows)` code is expected in this unit.

---

## 4. Benchmark packet, latency log and BRING-UP

### 4.1 What exists and what is missing

Exists: `kern-bench` (core workloads, SHA-256 of the fixture, environment
capture, warmup, batch means, type-7 percentiles, a CV gate, JSON report and a
`--baseline` regression mode), `windows/BRING-UP.md`, and a smoke script.
Missing: shell rows, a `windows/benchmarks/` packet, `KERN_LATENCY_LOG`, a
current BRING-UP, and any host observation.

### 4.2 Shell rows to add now (all headless)

`kern-bench` can depend on `kern-shell` without a cycle. On Linux
`PlatformMetrics` is `MockMetrics`, so these rows are honest for the state
machine and the paint plan, **not** for GDI/DWrite.

| Row | What it measures | Fixture | Notes |
|---|---|---|---|
| `app_open_ms` | `App::from_text` + first layout | 3.8 MB | The open path, not I/O |
| `keystroke_roundtrip_ms` | insert one char + `paint_plan` + Backspace | small | Repeatable: no document growth |
| `paint_plan_ms` | `paint_plan` only, fixed viewport | 3.8 MB | No state change |
| `outline_open_ms` | `Event::OutlineRequested` (extract + rows) | 3.8 MB | The new feature |
| `outline_query_ms` | one query char over the outline | 3.8 MB | Filter policy |
| `outline_accept_ms` | accept a middle heading (`set_caret` + follow) | 3.8 MB | Jump + scroll |
| `readable_toggle_ms` | readable width on/off | 3.8 MB | Rewrap, no metrics |
| `font_change_ms` | font size step (metrics rebuild + layout) | 3.8 MB | The expensive one |
| `resize_ms` | width change | 3.8 MB | Inset re-derivation |
| `find_query_ms` | open find, one query char, next | 3.8 MB | Regression guard |
| `status_info_ms` | status derivation | 3.8 MB | Cheap row |

Palette rows (`palette_open_ms`, `palette_query_ms`) follow when the palette
lands. Keep the core rows unchanged.

### 4.3 Metric design rules (why rows are trustworthy)

- **No I/O in the timed region.** Quick open checks `path.exists()` for recents:
  pre-create temp files outside the timing, or measure `ListOverlay` directly.
- **Reset between samples.** A keystroke row inserts then deletes (or undoes) so
  every repetition sees the same document; a picker row opens a fresh overlay.
- **Batch means, warmup, CV gate** - the harness already does this; do not add a
  single lucky point.
- **One fixture, machine and profile per report**; the report records the SHA
  and environment, and the packet says a Linux MockMetrics number is not a
  Windows claim.
- Don't gate noisy rows. A regression gate needs a baseline from the same
  machine; ship no committed baseline.

### 4.4 `kern-bench` wiring

- `kern-bench/Cargo.toml`: add `kern-shell.workspace = true`.
- `Metric` gains the shell variants (the `ALL` array length changes; the
  report schema is dynamic, and `cli_contract`/gate tests that list metric
  names need updating). A `ShellWorkload` owns one `App<MockMetrics>` per row,
  built outside the timed region where the row is about an action.
- Names stay plain (`outline_open_ms`); the packet documents that every shell
  row is headless.

### 4.5 `windows/benchmarks/` packet

```
windows/benchmarks/
  README.md      # claim rules, row catalog, how to run, baseline policy
  claims.md      # template: claim | evidence (command/screenshot) | machine | date | status
```

README contents: purpose; the headless-vs-host split; each row's unit and the
question it answers; how to run (`cargo run -p kern-bench --release`); where
reports go (not committed, or committed under `reports/` with machine and date);
the baseline policy (local only); and the rule that every host claim in
`claims.md` needs a screenshot or a command.

### 4.6 `KERN_LATENCY_LOG`

Either implement it or delete the claim. **Recommend implementing the pure half now:**

- `kern-shell/src/latency.rs` (compiled on every platform):

  ```rust
  pub enum Phase { Message, Handle, Plan, Paint, Present }
  pub struct LatencyLog { /* File, Instant, header written */ }
  impl LatencyLog {
      pub fn from_env() -> Option<Self>; // KERN_LATENCY_LOG=<path>
      pub fn record(&mut self, event: &'static str, phase: Phase, elapsed: Duration);
  }
  ```

- Format: a header line `# kern-latency v1`, then one CSV line per record
  `monotonic_us,event,phase,dur_us` (microseconds; the timestamp is relative to
  the log's creation, not wall clock). Append mode, flush per line.
- Privacy by construction: `event` is `&'static str`, `phase` is an enum,
  durations are numbers - no text, query, path or window title can be logged.
- Overhead: one `Option<LatencyLog>` created at startup; disabled costs a branch.
- Call sites (Windows-only, type-checked here): around `WndProc` dispatch,
  `App::handle`, `paint_plan` and the GDI paint in `win32.rs`.
- Headless tests: exact line format, header once, append + flush (read back),
  phase names, a record around a real `App::handle` call, and a log over a temp
  path from `from_env`.

### 4.7 `BRING-UP.md` refresh

Rewrite it; a stale checklist is worse than none because the session trusts it.

- **Remove** the latency-log sentence at line 68 (or point it at 4.6) and the
  "No settings UI, theme/dark mode, outline, or tabs" gap at line 72.
- **Add** a short "what shipped" paragraph: quick open + recents, outline,
  settings sheet, themes, readable width, links + status line, IME, DPI.
- **Validation sequence**: build + full tests + clippy; launch both fixtures;
  editing matrix; file/encoding matrix; find/replace; **quick open** (filter,
  wrap, Enter, Escape, toggle, dirty guard, recents persist across a restart, a
  missing file hidden but kept, elision, over the find strip, under the sheet);
  **outline** (open/filter/jump/page switch/sheet stacking, empty document);
  settings sheet (all rows, theme, font step, readable width, coalesced save,
  read-only file); readable width at DPI; links/status; IME; DPI; packaging;
  smoke + bench.
- **GDI probe**: `GetCharacterPlacementW` on CJK/emoji/kerning to decide whether
  GDI shaping is worth a fallback path; record `cargo check --timings` for the
  `windows` crate.
- **Claims**: every host claim gets a screenshot or a command in `claims.md`.
- **Known flakes**: the quick-open `row-09` test can fail when the scratch
  directory's pid contains a `9` (the detail is in the haystack); the
  `cli_contract` timing test is load-sensitive. Both are documented, neither is
  a regression.

### 4.8 What is host-only

The actual Windows numbers, the recorded DWrite fixtures, the packaged zip, the
screenshots and every claim in `claims.md`. The packet, the rows, the latency
module and the BRING-UP rewrite are all buildable now.

---

## 5. v1-complete definition and declared limitations

### 5.1 The two bars

**Usable** (a person can do real work): the Windows build launches, opens a
Markdown file, edits with keyboard/mouse/IME, saves without data loss,
finds/replaces, navigates with quick open and the outline, changes settings,
survives DPI changes and a 3.8 MB document.

**v1-complete** (shippable): usable, plus a portable zip, a command surface for
discoverability (palette or menu), and a claims file where every host claim is
observed with a screenshot or a command - plus an explicit limitations list.
Without a Windows host the project cannot cross the second bar no matter how
many headless units land.

### 5.2 The gap table (updated from 031)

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
| **Command palette / menu** | not started; no menu bar exists | v1 usability gap |
| **Running on Windows at all** | never run | **the single biggest v1 gap** |
| DirectWrite shaping | pure half not done; GDI monospace | v1 gate if shaping is identity, else a declared limitation |
| Mouse in overlay rows | not done (keyboard-only) | polish |
| New document | no `Event::New` | small v1 gap |
| Custom palette persistence | in-memory only | small fix |
| IME/DPI | headless done | host-verify |
| R1b plan chrome | partial; strikethrough not painted | v1 polish |
| Images / math / Mermaid | placeholder / none | declared limitation |
| Tabs / multi-document | one document per window | declared limitation |
| Accessibility (UIA) | none | declared limitation |
| Installer / signing | portable zip only | declared limitation |

### 5.3 Declared limitations for v1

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
- Latin-1 is a fallback decode: saving a Latin-1 file may upgrade it to UTF-8
  (documented in the encoding module).
- Custom themes are not persisted.

### 5.4 What remains before "usable" (in order)

1. **A Windows bring-up session** - build, launch, paint, input, dialogs, IME,
   DPI, packaging. Nothing headless can substitute.
2. **A command surface** - the palette (or a Win32 menu) so settings, outline,
   clear-recents and save-as are discoverable.
3. **Shaping** - the DWrite adapter, or an explicit "GDI monospace" limitation
   accepted by the product.
4. **Overlay mouse rows** - the pickers are keyboard-only today.
5. **New document** - a tiny event and a dirty-guard path.
6. **Custom palette persistence** - closes a real data-loss surprise.
7. **Claims + limitations in the docs** - the honest final step.

### 5.5 The "New document" gap

`Event::New` does not exist (fact 16), yet a palette or menu makes its absence
obvious. It is a small file-lifecycle unit: guard on dirty (the same
`ConfirmDiscard` path), reset to an untitled empty document (path, save point,
encoding/meta, undo history, title), and emit a repaint. It needs tests for
dirty/discard/cancel, open dialog interplay, and the save point. It is not part
of the palette; it is a prerequisite for a File > New command.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Command palette** | 3 | 1 | 0.5 | 2.0 | Third page proves the slot is a family; gives Clear recents a home |
| 2 | **Bring-up readiness packet** (bench rows + latency log + BRING-UP + claims template) | 3 | 2 | 0.5 | 1.2 | A multiplier for every host claim; BRING-UP is currently wrong |
| 3 | **Overlay completion bundle** (outline preselect + content-start jump + mouse rows + match highlight + reveal current file) | 3.5 | 1.5 | 0.5 | 1.75 | Makes both shipped pickers feel finished; fixes a real accept bug |
| 4 | **DWrite pure half** | 3.5 | 2.5 | 1 | 1.0 | De-risks the adapter; no visible change yet |
| 5 | **Config follow-ups** (custom palette persistence, clear recents inside the palette) | 1.5 | 0.5 | 0.25 | 2.0 | Tiny, but low visible impact alone |
| 6 | **New document + File basics** | 2 | 1 | 0.5 | 1.33 | Needs the palette/menu to be discoverable |
| 7 | **R1b plan chrome** (code bg, quote bars, table rules, task boxes, strikethrough) | 3 | 2.5 | 1 | 0.86 | Most visible WYSIWYG gap |
| 8 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a renderer |
| 9 | **Tabs / multi-document** | 4 | 4.5 | 3 | 0.53 | Product decision first |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host exists |

The Ratio column is a guide, not the rank order: it rewards small low-impact units
(config follow-ups) and ignores that the bring-up packet is a multiplier for every
later host claim. The Rank column is the judgment call.

The two I would pick now:

1. **Command palette.** It is the cheapest visible feature left, it completes
   the picker family (files / outline / commands), it turns an unreachable
   `ClearRecentFiles` into a real command, and it is the app's only
   discoverability surface while there is no menu bar.
2. **Bring-up readiness packet.** With no host, the bench rows, the latency
   log and a truthful BRING-UP are what make the eventual session efficient and
   the claims honest. It is preparation, but it is the highest-leverage
   preparation and it is entirely headless.

Swap rules: if a Windows host is expected this cycle, the **bring-up session**
replaces #2 and may replace both; if native shaping is a v1 identity
requirement, the **DWrite pure half** replaces #2; if the product wants visible
polish instead, the **overlay completion bundle** is the alternative #2.

---

## 7. Open questions

1. Level badge: is `H2` as `detail` worth the filter side effect (`h2` matches
   every level-2 heading) and the label width?
2. Accept target: content start (recommended) or block start? Does the product
   want the caret or a selection?
3. Is a section-selection gesture (Shift+Enter) wanted, and what exactly is a
   section at container boundaries?
4. Preselect at caret: always, or only when the caret is inside a heading
   section?
5. Breadcrumb: status line, sticky top row, or nothing?
6. Command palette: which commands are in v1, and does it replace the settings
   sheet or sit beside it? (I recommend beside.)
7. Shortcut labels: derive them from `ShellAction::label()` (recommended) or
   hand-write `detail` strings?
8. DWrite: is native shaping a v1 identity requirement or a declared v1
   limitation with the adapter first after bring-up?
9. Bench packet: are shell rows committed to CI, or local-only reports?
10. Latency log: is a monotonic timestamp enough, or does the host session need
    wall-clock correlation with ETW/PerfView?
11. v1: which limitations are acceptable to ship (tabs, images, a11y, installer)
    and which are blockers?
12. When is the first Windows host session? Every host-gated claim above waits
    on it.
