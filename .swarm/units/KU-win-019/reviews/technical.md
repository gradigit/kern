# KU-win-019 technical review - shell editing M1

Reviewer: technical reviewer (subagent)
Scope: `windows/crates/kern-view`, `windows/crates/kern-shell`, unit brief/plan/build report
Method: read the sources and tests, ran the workspace gates on Linux, and probed the view with a
scratch cargo project under `.swarm/scratch/KU-win-019/probe` (path dependency on `kern-view`, no
repo files touched).

## Verified gates

| Gate | Result |
|---|---|
| `cargo build --release` | pass |
| `cargo test --workspace` | 530 passed, 0 failed, **1 ignored** (`kern-core` `spec_conformance::regenerate_spec_golden`) |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo clippy ... --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| `cargo fmt --all -- --check` | pass |

## Findings

### F-TR-001 - High - `select_line`/triple-click selects the wrong text in any document with more than one block

- Confidence: High (demonstrated).
- Evidence:
  - `windows/crates/kern-view/src/state.rs:1084-1099` (`line_edge`, hard branch): `map.lines()` yields
    **block-relative** display ranges (`windows/crates/kern-layout/src/engine.rs:1805-1808`), but
    `display_line.content_display.{start,end}` is passed straight to
    `BlockMap::display_to_source_with`, which expects an **absolute** display offset and subtracts
    `self.display.start` (`engine.rs:1785-1790`, `engine.rs:1846-1850`).
  - `state.rs:1227-1233` (`line_range_at`), `state.rs:1246-1252` (`select_line`).
  - Repro (probe, `windows/crates/kern-view` directly):
    - `EditorState::from_text("x\n\nabc", ...).select_line(4)` -> `3..5`; expected `3..6`.
    - On `"para\n\n[ref]: /url\n\nmore\n\nline one\nline two\nline three"`: offset in `line two`
      selects `"line one"`; offset in `line three` selects `"\nline two\nl"`; offset in `more`
      selects only `"m"`.
- Expected vs actual: triple-click selects the source line under the pointer (brief AC-3). Actual:
  for every block whose absolute display base is non-zero (i.e. every block after the first), the
  computed edges clamp to the block start, so the selection is typically one character or the wrong
  line. The same root cause misplaces `Command::Indent`/`Outdent` on later blocks (pre-existing:
  indenting `two` in `"head\n\none\ntwo"` indents `one`).
- Secondary facet: even with the coordinate fixed, a line whose break is hidden (reference
  definition, hidden block) maps its end through a zero-width display run with `Affinity::After`,
  which returns the end of the whole hidden run, and `next_char_range` then consumes one more
  character (`select_line` on `[ref]: /url` selects `"[ref]: /url\n\n"`).
- Fix: make `line_edge` hard edges source-based, not display-based: take
  `map.lines()[line_of_source]` and return `Caret::before(map.block().start + line.source.start)` /
  `Caret::after(map.block().start + line.content_source.end)`, or at minimum add
  `map.display().start` to the `content_display` offset before mapping. Add a multi-block,
  multi-line `select_line` test (the current tests are all single-block documents at display base
  0, which is exactly why this passes).

### F-TR-002 - Low - click affinity at a soft-wrap boundary paints the caret on the previous line

- Confidence: High (demonstrated).
- Evidence: `windows/crates/kern-shell/src/app.rs:664-669` (`caret_at` always builds
  `Caret::before`), `app.rs:655-660` (`offset_at` always hit-tests with `Affinity::Before`);
  `windows/crates/kern-view/src/state.rs:690-706` (`caret_on_line`) and
  `windows/crates/kern-layout/src/hit.rs:122-141` (`caret_line_among`: `Before` keeps the caret on
  the previous line at a soft boundary).
- Expected vs actual: clicking the start half of the first character of a wrapped continuation
  line should paint the caret on that line. Actual (probe, 8 px/char, width 80, click x=0 on line
  1): caret offset 10 with `Affinity::Before`, painted on line 0. The text offset is correct, so
  typing is unaffected, but the caret is drawn at the end of the previous line and `Up`/`Down`
  anchor to the wrong visual line. The same applies to the drag head.
- Fix: resolve the clicked line first (`layout.line_at_y(point.y)`) and return
  `Caret::new(offset, Affinity::After)` when the hit offset is that line's `source.start` and the
  previous line ends there; otherwise keep `Before`. A `LayoutView::offset_at_point_on_line`
  helper would put this in one place.

### F-TR-003 - Low - `LineSelection.x` contradicts the paint plan's `line.x` handling (latent)

- Confidence: High on the inconsistency, Low on current impact (`LineBox.x` is always 0 in M0:
  `windows/crates/kern-layout/src/engine.rs:1356`).
- Evidence: `windows/crates/kern-view/src/state.rs:118-121` documents `x` as "pixels from the line
  start", but it is produced from `LayoutView::caret_rect_with`, whose x already includes
  `line.x` (`windows/crates/kern-layout/src/hit.rs:48`); `windows/crates/kern-shell/src/app.rs:820-823`
  then adds `line.x` again.
- Expected vs actual: span x is line-relative and the painter adds the line origin. Actual: it is
  absolute-in-block and the painter adds the origin twice. With `line.x == 0` nothing shows; the
  first non-zero line origin (indent, centering, gutter) shifts the highlight by `line.x`.
- Fix: subtract `line.x` in `selection_start_x`/`selection_end_x` (or drop the addition in
  `paint_plan`) and make the `LineSelection.x` doc match.

### F-TR-004 - Low - copy payload depends on the caret's reveal state and on selection direction

- Confidence: High (demonstrated).
- Evidence: `windows/crates/kern-view/src/state.rs:258-281` (`selected_display_text` uses
  `self.engine.layout()`, which is revealed at the caret), `state.rs:284-298`,
  `windows/crates/kern-shell/src/app.rs:684-704`.
- Expected vs actual: Copy should be a function of the selected range. Actual (probe): selecting all
  of `"- one\n- two"` with the head at the end copies `"one\n- two"` (the head line's list marker is
  revealed), while the same selection with the head at the start copies `"- one\ntwo"`. Related:
  copying a selection that covers only hidden source emits `SetClipboard("")`, i.e. it clears the
  clipboard.
- Fix: compute the plain payload from a stable reveal (`Reveal::NONE` per block via the index's
  definitions) so it depends only on the range, or document the "copy what is currently visible"
  semantics and test both directions. Consider not emitting `SetClipboard` for an empty payload.

### F-TR-005 - Low - Win32 clipboard robustness

- Confidence: High (code reading; host unexecuted).
- Evidence: `windows/crates/kern-shell/src/win32.rs:850-875` (`set_clipboard`),
  `win32.rs:882-909` (`clipboard_text`), `windows/crates/kern-shell/src/app.rs:695-704` (`cut`).
- Expected vs actual:
  - `set_clipboard` calls `EmptyClipboard()` before allocating, so a `GlobalAlloc`/`GlobalLock`
    failure destroys the user's previous clipboard content and copies nothing. Allocate first, then
    empty and set.
  - `clipboard_text` scans for the terminating NUL with no `GlobalSize` bound; a malformed
    `CF_UNICODETEXT` owner can make it read out of bounds. Bound the scan by the global memory size.
  - Cut deletes the selection even if the host could not set the clipboard (the effect is
    fire-and-forget), which loses text. A clipboard acknowledgement effect would be needed to fix
    this properly; at minimum note it.

### F-TR-006 - Low - a failed `GetScrollInfo` makes the thumb jump to the top

- Confidence: High.
- Evidence: `windows/crates/kern-shell/src/win32.rs:925-936`.
- Expected vs actual: on `SB_THUMBTRACK`/`SB_THUMBPOSITION` with `GetScrollInfo` failing, the
  request should be ignored. Actual: it becomes `ScrollBarEvent::Thumb(0.0)`, i.e. scroll to the
  top. Return `None` instead.

### F-TR-007 - Low - `ScrollMetrics.max` is the document height, not the maximum position; rounding leaves a 1-2 px thumb gap

- Confidence: Medium.
- Evidence: `windows/crates/kern-shell/src/app.rs:162-175` and `app.rs:911-918` (`max` is
  `layout.total_height()`), `windows/crates/kern-shell/src/win32.rs:946-960` (`nMax = ceil(max) - 1`,
  `nPage = ceil(page)`, `nPos = round(position)`).
- Expected vs actual: the field name and "total scrollable extent" invite a host to write
  `nMax = max`. The conversion is correct but the `ceil`/`-1`/`round` mix makes the Win32 thumb max
  `ceil(height) - ceil(page)` vs the app's `height - page`, so the thumb cannot quite reach the
  bottom (and the top position is off by up to 2 px when dragging). Consider naming the field
  `document_height`/`extent`, documenting the exact Win32 conversion, and using one rounding
  convention.

### F-TR-008 - Low - build report factual slips

- Confidence: High.
- Evidence: `.swarm/units/KU-win-019/build/report.md:201` claims "0 ignored" and "42 test binaries +
  doctests"; `report.md:132-133` claims "keystrokes do not touch the chrome".
- Expected vs actual:
  - One test is ignored (`spec_conformance::regenerate_spec_golden`, intentionally); 530 passed, 0
    failed, 1 ignored.
  - 38 test binaries/unit suites plus 4 doctest suites ran; "42 test binaries + doctests" counts
    the doctests twice.
  - Typing a newline (or any edit that changes the document height) does emit
    `Effect::SetScrollInfo`, so "keystrokes do not touch the chrome" is only true when the metrics
    are unchanged.
  - The validation split could add that the existing `windows.yml` CI job compiles and links the
    host natively on `windows-latest` (nothing exercises it there, but it is more than the GNU
    type-check the report mentions).

### F-TR-009 - Low - `.swarm/program.md` is modified outside the unit's declared file scope

- Confidence: Medium (it may be orchestrator bookkeeping, not the builder's change).
- Evidence: `git status` shows `M .swarm/program.md`; the brief's file scope
  (`.swarm/units/KU-win-019/brief.md:13-15`) owns only `windows/crates/kern-shell/**`,
  `windows/crates/kern-view/**`, `windows/Cargo.toml`, `windows/Cargo.lock` and
  `.swarm/units/KU-win-019/build/**`.
- Expected vs actual: AC-5 says no file outside OWN scope. The working tree has one. Either revert
  it, or make the program-level file explicit as an orchestrator-owned exception.

### F-TR-010 - Low - test coverage gaps around the new policies

- Confidence: High.
- Evidence:
  - `windows/crates/kern-shell/tests/editing.rs:87-103` triple-click and
    `windows/crates/kern-view/tests/selection.rs:108-127` `select_line` use single-block documents
    at display base 0 - the only configuration where the F-TR-001 bug is invisible.
  - `windows/crates/kern-shell/tests/randomized.rs:507-614`: the reference model never compares
    the app's clipboard effect against its own clipboard (it only feeds paste text back), and
    excludes double/triple click, vertical motion, wheel, focus, scrollbar and resize; those kinds
    are covered only by invariants in the soup.
  - No test for double-click-then-drag (the documented "extends char-wise from the word head"),
    no multi-block copy payload, no wrap-boundary click affinity, no `ScrollBar` on a document
    shorter than the viewport.
  - The build report has no manual Windows matrix for the unexecuted host half.
- Fix: add the multi-block select-line case first (it fails today), then the listed cases; add a
  step list for the manual Win32 verification (click/drag/shift/double/triple, drag past edge,
  copy/cut/paste both directions with Notepad, empty clipboard, thumb drag, focus loss).

### F-TR-011 - Low - a one-character paste extends the previous typing run

- Confidence: High (demonstrated).
- Evidence: `windows/crates/kern-view/src/state.rs:1447-1463` (`insert_text` uses
  `GroupKind::Insert` for a single char with a collapsed selection),
  `windows/crates/kern-view/src/history.rs:81-104` (`continues`), and
  `windows/crates/kern-shell/src/app.rs:707-713` (`handle_clipboard` does not seal first).
- Expected vs actual: paste is its own undo step. Actual: type `ab`, paste `c` -> one undo step
  removes `abc`; `history.undo_len()` stays 1. A seal before the paste (or a dedicated paste
  grouping) fixes it. The same applies to a one-char `Event::Text` commit if those are meant to be
  separate from typing.

### F-TR-012 - Low - word selection over a widget is inconsistent

- Confidence: Medium (probe).
- Evidence: `windows/crates/kern-view/src/state.rs:1195-1223` (`word_range_at` runs over source,
  ignoring widgets), `state.rs:1236-1242` (`select_word` normalizes through `set_selection`).
- Expected vs actual: double-clicking a widget should select it (Windows convention) or at least
  behave the same every time. Actual: `select_word(widget_start)` returns `2..2` (both ends snap to
  the widget start and collapse) on the first click, while the same offset inside the widget after
  the caret has moved there returns `4..9` (the widget is revealed as text). Double-click on the
  image's `![` punctuation run can also select only a fragment of the widget's Markdown source.
- Fix: treat a widget as one atomic word in `word_range_at` (or map the offset to the widget's
  source range before computing the run), and add a test.

## Strengths

- **Layering is preserved.** All policy (mouse, clipboard, focus, scrollbar) is in `App`; `win32.rs`
  only translates messages, and no host borrow is held across clipboard or dialog calls.
- **`DeleteSelection` is a real primitive,** not a Backspace alias: one `EditRecord`, its own undo
  step, a collapsed no-op, and the selection is restored on undo (tested).
- **Selection geometry is derived from the layout's own caret geometry,** not a second layout. Wrap
  boundaries are owned exactly once, hidden markers paint through, widgets are atomic, spans clip
  to the viewport, and collapsed selections paint nothing - all covered by
  `kern-view/tests/selection.rs` and the new `paint_plan` tests.
- **The paint plan stays the single frame description:** `SelectionSpan`, per-line `selection`,
  `caret` and `caret_visible`; the GDI painter only consumes it.
- **Focus moves undo sealing into the app** (`Event::Focus(false)` seals and drops the drag anchor),
  releases capture on focus loss, and hides the caret headlessly (tested).
- **Scrollbar effects are change-only** and the Win32 range convention (`nMax = height - 1`,
  `nPage`, `SIF_TRACKPOS` for thumbs) is handled explicitly rather than guessed.
- **Clipboard ownership is correct** on the success path (`SetClipboardData` takes the HGLOBAL;
  free only on failure).
- **Two randomized oracles:** an independent anchor/head selection model (clamp, drain, splice) and
  the event soup with invariants plus paint plan after every event; the soup also replays each edit
  trace against a `String` model and checks the removed text, which is stronger than a text-only
  diff.
- **Gates are genuinely green** and no dependency was added; the report is honest about the
  unexecuted Win32 half, lists real limitations and asks the open questions that matter (empty
  copy, fourth click, word-wise double-click drag).

## Verdict

**Request changes.** The headless core, the geometry (apart from the latent F-TR-003), the host
wiring and the test strategy are strong, and all gates pass. But F-TR-001 is a real failure of an
explicit acceptance criterion - triple-click/`select_line` is wrong for every block after the first
- and the current tests cannot see it because they only use single-block documents at display base
0. That must be fixed (ideally in `line_edge`, which also repairs Indent/Outdent) with a multi-block
regression test before the unit can be accepted. F-TR-002 and the remaining Low findings are
advisory and can be fixed or explicitly deferred; the Win32 half still needs the manual matrix
listed in F-TR-010 on a real desktop.
