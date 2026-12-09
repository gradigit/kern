# KU-win-021 refinement ideas - after find bar M0

Advisory brainstorm for the unit after find-in-document M0. Nothing here is
committed scope. Tags: **Recommend** (do this), **Option** (viable, decide
later), **Reject** (do not do this), **Open** (needs evidence or a product
decision).

What landed in KU-win-021: `kern-view/src/find.rs` (literal smart-case
matching, non-overlapping byte ranges, cap, `FindState` with next/prev wrap),
`FindBar` in `App` (query field, focus routing, viewport shrink/restore,
Escape restores the pre-find selection), `FindStrip` + `LinePaint.hits` in the
paint plan, and a keyboard-driven GDI strip in the Win32 host.

Still true after it:

- The Win32 host has **never run on a real Windows box**. CI builds and tests
  but never launches; the strip, its focus routing and its key handling are
  type-checked only.
- No replace, no regex, no incremental/background search, no truncated flag,
  no query persistence, no auto-select, no child edit control, no match map.
- Search is over Markdown **source** text: a match inside a hidden marker
  counts and selects invisible source.
- No IME, no DPI-change handling, no DirectWrite/D2D, no manifest/icon, no
  menu bar, no status bar, no external-change watch, no autosave.

---

## 0. What must not regress

1. **Byte ranges on char boundaries.** Matches are source UTF-8 byte ranges -
   the editor's caret/selection coordinates - and a selection consumes them
   directly. Any new matcher (regex, worker, display-text) keeps that
   contract.
2. **Non-overlap, left to right.** Pinned by hand tests and the seeded
   reference matcher; a new path must be compared against the same oracle.
3. **Smart case is a documented convention,** not an accident: sensitive
   exactly when the query has an uppercase char (`char::is_uppercase`).
   Changing it (titlecase, regex mode) is a product decision with tests.
4. **`range_lines` stays the one geometry.** Selection spans and find hits
   share it; the existing selection tests are its oracle. Do not grow a
   second source-range-to-line routine inside find.
5. **`App` decides, Win32 translates.** Focus *policy* (who owns the next
   key, what Escape means) is headless; the host only moves real focus and
   reads real text.
6. **Viewport accounting.** `FindBar::editor_height` is the full editor
   height; resize while open updates it; close restores it; opening another
   document resets it. The strip height is `line_height + 8`.
7. **Escape's restore is a brief contract,** not a bug: it restores the
   pre-find selection even after navigating. Change it deliberately (see
   Open questions), not as a side effect.
8. **Both targets stay green** (`cargo check --workspace --target
   x86_64-pc-windows-gnu`, clippy `-D warnings` host and GNU) and
   `kern-view` stays `#![forbid(unsafe_code)]`.

---

## 1. Find bar follow-ups

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Replace one/all + cap guard (1.1) | High | M | M | - | **Recommend next** |
| Auto-select first match at/after caret (1.6) | High | S | S | - | **Recommend now** |
| Query prefill + persistence + F3 (1.5) | Med-High | S | S | - | **Recommend now** |
| Empty-query early-out + ASCII fast path (2) | Med-High | S | Low | - | **Recommend now** |
| Focus indicator in the strip (1.7) | Low | S | Low | - | **Ride along** |
| Mouse-editable strip (child EDIT) (1.7) | Med-High | M | M | bring-up | **After bring-up** |
| Match map at the client edge (1.8) | Med | S-M | Low | - | **Option, next 3** |
| Search worker with versions (1.3) | Med | M | M | 2's fast path | **Option, measure first** |
| Regex toggle (1.2) | Low-Med | M | M | replace | **Option** |
| Hidden-marker policy (1.4) | Med | M | M | product call | **Open** |

### 1.1 Replace (one and all)

The brief already names replace as the next unit. The design questions that
matter are undo grouping, the cap, and what "replace" does to hidden matches.

```rust
// kern-shell
pub enum Event {
    ...
    FindToggleReplace,               // Ctrl+H opens with the replace field focused
    FindReplaceChanged(String),
    FindReplaceOne,                  // Enter in the replace field / Ctrl+R
    FindReplaceAll,                  // Ctrl+Alt+Enter or a strip button
}
pub enum FindField { Query, Replace }
pub struct FindBar {
    state: FindState,
    replace: String,
    focus: FindField,                // replaces `focused: bool`
    ...
}
```

- **Replace one** = if there is an active match, replace exactly that range
  with the replacement, then advance to the next match (wrapping). One
  match = one undoable edit, which `Command::Insert` over a non-collapsed
  selection already gives (`GroupKind::None`).
- **Replace all must be one undo step.** Today `GroupKind::None` never
  groups, so N replaces = N Ctrl+Z presses. Two clean options:
  - a `Command::ReplaceAll(Vec<(Range<usize>, String)>)` in `kern-view`,
    applied **back to front** (earlier ranges stay valid) under a new
    `GroupKind::ReplaceAll` that groups unconditionally, or
  - a small `History` transaction API (`begin_batch`/`end_batch`) the shell
    seals around the loop.
  The command is less API surface and keeps the edit logic in the view;
  **Recommend** it.
- **The cap is a correctness hazard for Replace All.** `DEFAULT_MATCH_CAP`
  is 10,000 and the match list has no truncated flag: a one-char query on the
  3.8 MB fixture silently lists 10k of hundreds of thousands, and "replace
  all" would replace 10k and claim done. Fix it before shipping replace:
  - `FindMatches { ranges, truncated }` (the matcher knows whether it stopped
    at the cap) and `FindState` carrying it;
  - Replace All either refuses while truncated ("narrow the query") or asks
    for confirmation and runs an **uncapped replace loop** over the document
    (bounded by a hard safety limit and reporting how many were replaced).
  **Recommend** refuse + offer a "Replace anyway" confirmation; never a silent
  partial.
- **Do not replace a hidden-only match by default.** Replace All over source
  text would rewrite link targets and other Markdown syntax the user cannot
  see. Either skip matches with no painted span (needs 1.4's visibility check)
  or count them separately and require a confirmation. Undo makes it
  recoverable, not obvious.
- **Do not rely on `FindState::refresh` to keep position after a replace.**
  It keeps the active match only when its exact range survived; a replaced
  range never survives, so the active index resets and the next Enter jumps to
  match 0. Capture the next index before editing and set it explicitly.
- Replace with an empty string = delete; replacement containing the query must
  not loop (advance past the inserted text, not to it).
- Tests: replace one advances and wraps; replace all is one undo; empty
  replacement; replacement containing the query; a match across a soft wrap;
  cap/truncated behaviour; hidden-match behaviour; replace in a document that
  is dirty relative to its save point (the save point text is unchanged, so
  the dirty flag behaves).

### 1.2 Regex toggle

- Needs a new dependency: the `regex` crate (linear time, no backreferences,
  pure Rust, fine on Windows). `Cargo.toml` is in this unit's scope, but a
  dependency is a decision, not a detail.
- `regex::RegexBuilder::new(&query.text).case_insensitive(!case_sensitive)`
  gives back byte offsets over `&str` - the existing range contract holds.
- Smart case in regex mode is misleading (`\S`, `[A-Z]` contain uppercase but
  mean something else). **Recommend** regex mode uses an explicit case toggle
  (default insensitive) and smart case stays for literal mode.
- Invalid pattern: store the compile error in `FindState` and have the strip
  paint "invalid pattern: ..." instead of a count. Do not fall back to literal
  silently.
- Zero-width matches (`^`, `\b`): `find_iter` yields them; navigation over an
  empty range selects nothing and replace inserts without deleting. Ensure
  `next()` still progresses and Replace All terminates.
- Multi-line matches: `range_lines` already slices a range over lines, so a
  match spanning lines paints per line; replace handles the whole range.
- Effort is more in policy (case, errors, zero-width, hidden matches) than in
  the matcher. **Option** after replace; not part of the first replace unit.

### 1.3 Incremental search worker (background search with cancellation)

The current path is synchronous and full-document per keystroke (see §2).
Do the cheap fixes first; a worker is what remains for 10 MB+ documents.
Protocol sketch that keeps `App` headless and deterministic:

```rust
// kern-shell, app side
pub struct FindSearch {
    pub version: u64,          // bumped on every query or document change
    pub query: FindQuery,
    pub text: String,          // or an O(1) TextBuffer/Rope snapshot
}
pub enum Effect {
    ...
    StartFindSearch(FindSearch),
}
pub enum Event {
    ...
    FindResults { version: u64, matches: Vec<Range<usize>>, truncated: bool },
}

// FindBar
version: u64,
pending: bool,
```

- **Version tags are the correctness mechanism.** `App` accepts
  `FindResults` only when `version == find.version`; stale results are
  dropped. Cancellation is advisory (an `Arc<AtomicU64>` the worker checks
  every N bytes) and only saves CPU - a late result can never win.
- **Snapshot, don't copy.** `TextBuffer` is `Send + Sync` and `snapshot()`
  is O(1) (`windows/crates/kern-core/src/buffer.rs`). If `Effect`'s
  `PartialEq` blocks carrying a `TextBuffer`, carry a `String` for now or
  wrap the snapshot in a type with identity equality. `App` stays the only
  writer; the worker reads an immutable snapshot.
- **Host side:** a search thread (persistent worker with a latest-job slot is
  nicer than spawn-per-keystroke), results into a `Mutex` slot, then
  `PostMessageW(hwnd, WM_APP_FIND_RESULTS, ...)`; the wndproc takes the slot
  and dispatches the event. Never `SendMessage` from the worker into the UI
  thread's wndproc.
- **Threshold:** documents under ~256 KB search synchronously as today, so
  tests and normal files are deterministic and instant; the worker is only
  for large ones. Tests drive the events by hand: pending state, stale
  version dropped, results applied, cancellation after an edit.
- **Debounce in the host:** coalesce query changes on a `SetTimer` (~30 ms)
  before dispatching `FindQueryChanged`; App has no clock and should not
  grow one. While pending, keep painting the previous hits (no flicker) and
  show "searching..." in the strip.
- **Recommended order:** early-out, ASCII fast path, sparse origins, cached
  haystack (§2) - then measure. If a 3.8 MB keystroke is already interactive,
  the worker is only worth it for 10 MB+; if not, it is the next step.
- **Reject** incremental "filter the previous match list when the query
  grows": the cap makes the previous list lossy, and correctness would
  depend on cap internals.

### 1.4 Match-in-hidden-markers policy

Today the search runs over source, so `[text](https://example.com)` matches
"example" even though the URL is hidden; selecting it reveals the marker. The
match count includes invisible things, and a fully hidden match paints no hit
span at all (`range_lines` drops a span whose x0 == x1 on a line with width),
so the strip can say "3 matches" with nothing visible.

Options:

- **A. Keep source search, document it, add a visibility signal (cheap).**
  In `hit_spans`, if a match produced no span, paint a thin marker (e.g. a
  2 px tick at the caret x) and / or count hidden matches separately in
  `FindStrip`. Extend `HitSpan` with `hidden: bool` or add
  `hidden_matches: usize`. No matching change; tests stay simple.
- **B. Search display text per block and map back (correct UX, more work).**
  The layout already has per-block display maps; for each block, search its
  display string and map each match with `display_to_source_with`. Costs:
  a match can no longer span blocks (it can in source), mapping a display
  range back needs an affinity decision at hidden boundaries, and the cap
  applies per block. Do it only if product says "find what I see".
- **C. Search source but filter matches that are entirely hidden** (per
  intersecting block, unrevealed map). A middle ground; changes indices and
  the cap, and "partially hidden" needs a rule.

**Recommend A now**, decide B/C with product input. The macOS Kern behavior
is the reference if it can be checked. Note that hidden matches are also why
Replace All needs a visibility answer (§1.1).

### 1.5 Query persistence, prefill and F3

- Every open starts empty today. Keep the last query across opens:
  `App::last_find_query: Option<FindQuery>`, set on close and on open of
  another document, used by `open_find` when nothing is selected.
- **Prefill from the selection:** Ctrl+F with a non-empty single-line
  selection uses it as the query (the standard behavior, and it makes
  Ctrl+F useful for a word already on screen). Multi-line selections keep the
  last query. No new event payload: `open_find` reads `self.state` itself.
- **F3 / Shift+F3 find-again after the bar is closed.** Keep the last
  `FindState` (or just its query) after close, and on F3 re-run it against the
  current document and select the next/previous match from the caret without
  opening the bar. This needs `VK_F3` in the host's `key_from_vk` and a
  `ShellAction::FindNext/FindPrev`; the bar-open path can reuse it.
  **Recommend** it with persistence - one state, two entry points.
- Do not persist to disk: there is no settings system yet.

### 1.6 Auto-select the first match at/after the caret

Query changes currently only paint hits; Enter always jumps to match 0
(`FindState::next` with `active == None` starts at index 0), even when the
caret is at the end of the document. That is a real navigation annoyance.

```rust
// kern-view, FindState
/// Select the first match that contains `offset` or starts after it,
/// wrapping to the first match when none does. Returns the range.
pub fn select_first_from(&mut self, offset: usize) -> Option<Range<usize>>;
```

- `App` calls it on every query change (and on open with a prefilled query)
  when the bar is focused and the query is non-empty, then
  `select_source_range` (which reveals and scrolls).
- Wrapping when nothing is after the caret matches every editor.
- The pre-find selection was captured at open, so Escape still restores it.
- Interaction to test: auto-select moves the caret, which reveals markers at
  the match and can change layout while typing - the expected incremental
  find behavior, but pin it with a test.
- Also feed it after an edit refresh when the active match did not survive:
  "contains the caret, else first at/after, else last".
- **Recommend** now; it is small and it is what users expect from
  incremental find.

### 1.7 The strip: focus indicator now, child EDIT after bring-up

- **Now:** `FindStrip` has no `focused` field, so the strip looks identical
  whether it owns the keyboard or not. Add `focused: bool` and paint a caret
  after the query (or a focused border). Cheap, headless-testable.
- **Now:** the hand-rolled query editor supports only append and Backspace.
  Left/Right/Home/End/Delete do nothing, and Ctrl+C/V/X are swallowed
  (`handle_find_key`). Do **not** grow it into a real editor - the child
  EDIT is the real one.
- **After bring-up:** a child `EDIT` in the strip.
  - Created on open, hidden on close (or `ShowWindow`), font from the GDI
    family via `WM_SETFONT`, positioned on `WM_SIZE`, DPI-scaled.
  - `EN_CHANGE` via `WM_COMMAND` -> read `GetWindowTextW` -> `Event::FindQueryChanged`.
  - Subclass it (`SetWindowSubclass` or `SetWindowLongPtrW`) for Enter,
    Shift+Enter, Esc, Ctrl+F, Ctrl+H, Tab; forward as the same events the
    headless path uses. This focus/key routing is the actual work, not the
    matching (the KU-win-019 sketch says the same).
  - Focus must be real, not just a bool: `SetFocus(edit)` on open,
    `SetFocus(hwnd)` on close, and the child taking focus sends the main
    window `WM_KILLFOCUS` (caret hidden - fine). Add
    `Event::FindFocus(bool)` or an `Effect::FocusFind(bool)` so `App`'s
    `find.focused` follows real focus instead of the mouse heuristic; keep
    the heuristic for headless tests.
  - Ctrl+F while open: `EM_SETSEL(0, -1)` (select all), like every editor.
  - The edit handles its own clipboard and later IME - a real win.
  - The paint plan should then stop drawing the query text (the child
    control owns it) and keep drawing the count/status to its right.
  - Bottom (current) vs top of the client area: keep bottom for now, it is
    where the plan and the tests already are.
- **Risk:** doing this before the first Windows bring-up means debugging
  focus routing blind. Wait.

### 1.8 Match highlighting in the scrollbar

The native `WS_VSCROLL` cannot paint marks. Three levels:

- **A. Custom-drawn match map inside the client area (Recommended).** An
  8 px column at the right edge of the editor, document-proportional:
  `y = match.start as f32 / doc_len as f32 * editor_height`. One tick per
  coalesced pixel row; the active match is a stronger tick; the caret can be
  marked too. It lives in the paint plan, so it is headless-testable:
  `PaintPlan.match_map: Option<MatchMap>` with
  `MatchMap { width: f32, marks: Vec<MatchMark { y: f32, active: bool }> }`.
  10k matches over ~600 rows collapses trivially. Click-to-jump is a later
  option.
- **B. Owner-drawn / custom scrollbar.** Real marks on the scrollbar itself,
  but it means replacing the native scrollbar (thumb dragging, page keys,
  accessibility) - a much bigger unit. **Reject** until a chrome layer exists.
- **C. Nothing.** Acceptable, but find on a 3.8 MB document without an
  overview is where the match map earns its keep. **Option,** high ratio.

---

## 2. Performance: rescanning on every keystroke at 3.8 MB

Where the cost actually is, from the code:

1. `App::set_find_query` and `refresh_find` call `self.state.text()` **before**
   checking whether the query is empty: every keystroke - and every edit while
   the bar is open - materializes the whole document into a `String`, even
   when `find_matches` would return immediately.
2. `case_insensitive_matches` builds, per search, a `folded: String` (up to
   the document size) and `origins: Vec<(usize, usize, usize)>` at capacity
   `haystack.len()`: **24 bytes per byte of document** on 64-bit, ~91 MB for
   the 3.8 MB fixture. That allocation dominates everything else. The
   case-sensitive path (`str::find`) allocates nothing - smart case hides the
   cost whenever the query has an uppercase char, i.e. exactly when it does
   not matter.
3. The document is scanned from the start on every keystroke, with the cap
   stopping the match vector but not the scan when matches are sparse.
4. `hit_spans` is already fine: it binary-searches the match list to the
   visible source range and slices only intersecting matches.

Ordered fixes (all headless, all testable against the existing reference
matcher):

| # | Fix | Where | Why | Effort |
|---|---|---|---|---|
| 1 | Early return when the query is empty in `set_find_query` / `refresh_find` | kern-shell | Removes a 3.8 MB copy per keystroke in the common "emptied the box" case and per edit while idle | S |
| 2 | ASCII fast path | kern-view `find.rs` | If the query and the scanned window are ASCII, fold is identity: no `folded`, no `origins`; scan with `memchr` on the first byte (lower/upper) + `eq_ignore_ascii_case` | S-M |
| 3 | Sparse origins for non-ASCII | kern-view `find.rs` | Keep `origins` only for chars whose folded byte length differs from their source length (or only non-ASCII chars), map folded offsets by binary search + ASCII delta | M |
| 4 | Cache the haystack across query edits | kern-shell | `FindBar::haystack: Option<String>`, invalidated when `document_changed`; typing "abc" after "ab" stops re-copying the document | S |
| 5 | Debounce in the host | kern-shell Win32 | Coalesce query changes on a ~30 ms timer; App stays clock-free | S |
| 6 | Worker with version tags and cancellation | §1.3 | Only when 1-5 are not enough for the biggest target | M |

Add a `kern-bench` scenario for `find_matches` over the 3.8 MB fixture
(ASCII query, Unicode query, one-char query, cap vs no cap) so fixes 2-3 have
a baseline and a regression gate. Do not publish numbers without the archive
(§4.2).

Also: `FindState::refresh` runs on every edit while the bar is open. With an
empty query it should do nothing (fix 1), and with a query it is the same
full scan - the worker/debounce applies there too.

**Reject** matcher-level micro-optimizations before the ASCII fast path:
the allocation is the story.

---

## 3. IME, DPI, renderer

### 3.1 IME (IMM32) - the one that decides whether CJK users can type

- Current state: `EditorState::composition: Option<Composition>` and
  `Command::SetComposition` exist, but `SetComposition` sets no repaint flag
  (`EditOutcome` has no `composition_changed`) and the host has no IMM32
  code at all.
- Step 0 (headless): add `composition_changed` to `EditOutcome` and
  `needs_repaint`; test set -> flag, edit clears + flag, dirty flag untouched.
- Step 1 (paint): composition spans on `LinePaint` (provisional text with an
  underline, caret after it), width estimated through `TextMetrics::advance`.
- Step 2 (host): `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION` /
  `WM_IME_ENDCOMPOSITION`, `ImmGetContext`, `ImmGetCompositionStringW`
  (`GCS_COMPSTR`, `GCS_RESULTSTR` - UTF-16, matching the display map), then
  `Event::Text` for the commit, and `ImmSetCompositionWindow` /
  `ImmSetCandidateWindow` positioned at the caret minus scroll on every
  scroll/resize/typing change.
- Guard `WM_CHAR` / `WM_IME_CHAR` while composing - which one fires is
  **Open** until a real IME is in front of it.
- The find box's child EDIT would get IME for free; the editor is the hard
  part. TSF stays **Reject** for now.

### 3.2 DPI

- Awareness is already requested at startup
  (`SetProcessDpiAwarenessContext(PerMonitorV2)`) and the GDI font scales by
  `GetDpiForWindow` at creation, but there is no `WM_DPICHANGED`: after a
  monitor move the font, line heights and strip stay at the old scale.
- Seam, innermost first: `LayoutEngine::set_metrics` (invalidate slots) ->
  `EditorState::set_metrics` (keep caret/selection/scroll, settle, clamp) ->
  `App::set_metrics`. A full remeasure of the 3.8 MB fixture is fine for a
  rare monitor change.
- Host: `WM_DPICHANGED` -> `SetWindowPos` to the suggested rect -> recreate
  `GdiFont` -> `set_metrics` -> invalidate; scale `WM_GETMINMAXINFO`; the find
  strip and future chrome scale with the metrics; manifest PerMonitorV2
  (§4.1).
- Headless test with a taller `MockMetrics`: text unchanged, caret source
  offset kept, selection survives, scroll re-clamps, paint heights change.

### 3.3 Renderer

- R1 first, still: the baseline rule
  (`text_y = line.y + line.baseline - metrics.ascent()`; `GdiPainter` draws at
  `line.y` today, correct only while line height == ascent + descent), an
  advance cache for non-ASCII, a **cached back buffer** (today every
  `WM_PAINT` creates a compatible DC + bitmap), and chrome (quote bars,
  bullets, code backgrounds) as plan data.
- Then shaping: a defaulted `TextMetrics::clusters` that reproduces today
  exactly; caret stops as grapheme boundaries regardless of shaping; font
  fallback and itemization in the shaping layer that builds the plan, never in
  the painter.
- The D2D/DXGI swap chain is last: do not build it before a Windows box
  judges the GDI output.

---

## 4. Packaging, benchmarks and the bring-up

### 4.1 Packaging

- `windows/crates/kern-shell/build.rs` embedding `kern.rc`: icon,
  `VERSIONINFO` from `CARGO_PKG_VERSION`, `kern.manifest`.
- Manifest: `PerMonitorV2` dpiAwareness, `longPathAware`, Win10/11
  `supportedOS` GUIDs, common-controls v6 if a later control needs it (a
  plain `EDIT` does not).
- No icon asset exists in the repo: export a `.ico` (16/32/48/256) from the
  macOS artwork; `WNDCLASSW.hIcon` is null today.
- Build-script caveat: this Linux box has no `windres`, so embedding
  resources for the GNU target breaks
  `cargo check --target x86_64-pc-windows-gnu`. Embed only when
  `CARGO_CFG_TARGET_ENV == "msvc"` (CI's release build is MSVC on
  windows-latest), or install mingw binutils and keep the GNU check
  resource-free.
- Release: portable zip (`Kern.exe` + README + LICENSE) with SHA-256 first;
  WinGet after the first release; Inno Setup when associations/start menu
  matter; MSIX only when auto-update is real. Unsigned until there is a
  certificate - say SmartScreen will warn in the release notes.
- CI uploads the release exe/zip as an artifact; the workflow only builds
  today.

### 4.2 Benchmark harness

- `kern-bench` is one harness over the portable core (`--json`,
  `--save-baseline`, `--baseline`, variance gate). The shell has no benchmark
  of its own.
- Add `KERN_LATENCY_LOG=<path>` to the host: timestamp at input dispatch ->
  `EndPaint`, one CSV row (`input_to_paint_us, paint_us, lines, bytes`), off
  by default. That is the only user-visible number.
- Add find rows to the harness and the log scenarios: `find_matches` over the
  fixture (ASCII/Unicode, 1-char/5-char, cap/no cap); host: Ctrl+F, type,
  Enter across the document, replace-all on a large document.
- `windows/scripts/bench-windows.ps1`: release build, `kern-bench --json
  --save-baseline`, then `--baseline` for the gate; record environment (OS
  build, CPU, RAM, DPI, power plan, VM/battery, session type); write
  `windows/benchmarks/<timestamp>-<host>/{MANIFEST.md, environment.json,
  core.json, console.log}`.
- Claim rules: never compare across machines/sessions/DPI; pin commit +
  fixture hash + release profile; p50/p95/p99 with N >= 50 for published
  numbers; no CI perf gating on shared runners; label RDP/VM/battery.
- `windows/README.md` does not exist: write it with the roster, the claim
  rules and the manual matrix.
- Backlog reminder: the timing-flaky
  `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` is
  still unfixed (`.swarm/program.md`).

### 4.3 Bring-up smoke

- Still never run. `smoke-windows.ps1` has a launch half but CI never runs
  it.
- First run: wait for `MainWindowHandle != 0` instead of a blind sleep and
  assert `MainWindowTitle` is `stress-test.md - Kern`; close and expect exit
  0.
- `-UiSmoke` (interactive, opt-in): copy the fixture to a temp file, launch,
  `AppActivate`, SendKeys, clipboard round-trip, Ctrl+S, assert content and
  the clean title, restore the user's clipboard.
- `-Matrix`: the manual checklist plus the find rows - Ctrl+F, type, Enter,
  Shift+Enter, Esc restores, click editor vs strip focus, resize while open,
  the strip's visual layout, a query with an astral char (surrogate pair),
  the 3.8 MB fixture, replace once it exists.

---

## 5. What is needed before the app is genuinely usable on Windows

Blocking:

1. **Run it on Windows once** (bring-up). Every host path is type-checked
   only; nothing below can be trusted before this.
2. **Packaging basics**: manifest (DPI awareness + long paths), icon,
   version info, a zip/installer. Running a raw `cargo` binary is not a
   product.
3. **IME (IMM32)** for CJK input - without it a large share of Windows users
   cannot type at all.
4. **DPI-change handling** - laptops and multi-monitor setups are the norm;
   wrong text size after a monitor move is an immediate bug report.
5. **Data safety**: external-change watch with conflict prompts, and at
   least a crash-recovery/autosave story. An editor that loses work is not
   usable regardless of features.

Expected soon after:

6. **Menu bar + status bar** (File/Edit/Find/View; line/col, encoding, EOL,
   match count). There is no menu at all today; find is Ctrl+F only.
7. **Replace + mouse-editable find bar + F3**, then regex if product wants
   it.
8. **File associations / "Open with"** (installer work) and a recent-files
   list.
9. **Renderer R1/DirectWrite** for text quality and the perf claim, with the
   benchmark archive to back it.
10. **Settings/preferences** and dark mode (deferrable but expected).
11. **Accessibility** (UIA) - later, but decide consciously.

---

## 6. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Windows bring-up + smoke/UI smoke + manual matrix** | 5 | 1 | 1 | 2.50 | Still unexecuted; everything host-side is unvalidated; needs a box |
| 2 | **Find follow-up: polish + replace** (1.1, 1.5, 1.6, plus §2 fixes 1-2) | 4 | 3 | 2 | 0.80 | Fully headless; replace is the brief's named next unit |
| 3 | **Packaging basics** - manifest, icon, version, zip + sums | 3 | 2 | 1 | 1.00 | Small; unlocks PerMonitorV2 and longPathAware |
| 4 | **DPI metrics seam** | 3 | 2 | 1 | 1.00 | Small cross-crate change; needs a second monitor to validate |
| 5 | **Match map at the client edge** (1.8 A) | 2 | 1 | 1 | 1.00 | Plan-data only; makes large-document find navigable |
| 6 | **Renderer R1** - baseline, advance cache, back buffer, chrome | 4 | 3 | 2 | 0.80 | Needs a Windows screen to judge |
| 7 | **External change watch + conflict policy** | 3 | 2 | 2 | 0.75 | Data safety |
| 8 | **Background save + autosave/recovery** | 3 | 2 | 2 | 0.75 | One persistence scheduler unit |
| 9 | **Menu bar + status bar** | 3 | 3 | 1 | 0.75 | Discoverability; no menu exists |
| 10 | **Search worker with versions** (1.3) | 3 | 2 | 2 | 0.75 | Only after measuring §2 |
| 11 | **Child EDIT find strip** (1.7) | 3 | 2 | 3 | 0.60 | Focus routing; do it on Windows |
| 12 | **IME IMM32** | 4 | 4 | 4 | 0.50 | Essential for CJK; needs an IME host |
| 13 | **Regex toggle** (1.2) | 2 | 2 | 2 | 0.50 | New dependency; product call |
| 14 | **Multi-cursor** | 4 | 5 | 4 | 0.44 | A real `Selections` refactor |

### Recommended next 2

1. **Windows bring-up** - unchanged: the host has still never run, and every
   later host unit (child EDIT, IME, DPI, packaging verification) gets cheaper
   and less speculative once one session has walked the matrix. If no Windows
   box is available, say so and skip to #2.
2. **Find follow-up: polish + replace** - auto-select at the caret, prefill
   from the selection, query persistence + F3, the empty-query early-out and
   the ASCII fast path, then Replace one/all with the cap guard and one undo
   step. Fully headless, high value, and it finishes the find story the brief
   started. Split it if it grows: polish (S) ships first, replace (M) second.

**Then packaging + DPI** as the first host-facing pair once bring-up exists;
the match map and the child EDIT are the next find increments after that.

---

## 7. Open questions

1. Escape: restore the pre-find selection (current) or keep the current match
   selected (KU-win-020 sketch)? The current behavior was the brief's, but it
   surprises after navigating.
2. Auto-select on every query change: yes (my recommendation) or only on
   Enter? It moves the editor selection while typing.
3. Replace All when the match list is capped: refuse, confirm-and-go-uncapped,
   or replace the capped list and say so?
4. Hidden matches: count them, paint a marker, or search display text only?
   What does macOS Kern do?
5. Query persistence: app-wide, per window, or per document? Prefill from
   selection - yes?
6. Regex: is it wanted at all? `regex` crate vs no dependency? Case handling
   in regex mode?
7. Find strip: bottom (current) or top (Windows editor convention)?
8. Child EDIT now or after bring-up? (After, in my view.)
9. F3 after close: keep the last query for find-again?
10. Should Replace refuse hidden matches by default?
