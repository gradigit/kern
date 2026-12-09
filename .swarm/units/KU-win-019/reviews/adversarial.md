# KU-win-019 adversarial review

- Unit: KU-win-019 - Shell editing M1 (selection paint, mouse, clipboard, focus, scrollbar)
- Baseline: `60b08a5` "Complete file lifecycle and Windows CI (KU-win-018)"
- Reviewer: adversarial (read-only; no repo source modified)
- Date: 2026-12-09
- Scope reviewed: `kern-view/src/{state,command,caret}.rs`, `kern-view/tests/selection.rs`,
  `kern-shell/src/{app,paint,gdi,win32,lib}.rs`, `kern-shell/tests/{editing,paint_plan,randomized,repro}.rs`,
  `kern-layout/src/{hit,layout}.rs`, the unit brief/plan/build report.
- Method: read every file, then ran probes against the real crates from a scratch cargo project
  under `.swarm/scratch/KU-win-019/ar-probe/` (path dependencies, no repo edits), including a
  45,000-event public-`App`-event fuzz and degenerate-input probes (`NaN`, `±inf`, `f32::MAX`,
  `usize::MAX`, 1.5 MB paste).
- Finding IDs continue the unit's earlier adversarial round (F-AR-001..004, whose fixes are pinned
  by `kern-shell/tests/repro.rs`) so an ID never names two things.
- Verification of the claimed gates: `cargo test --workspace` = **530 passed, 0 failed, 42 suites**;
  `cargo check --workspace --target x86_64-pc-windows-gnu` = pass. The Win32 host half remains
  type-checked only, as the report states.

## Findings

### F-AR-005 - A selection end can be left inside a widget after the caret reveal moves; the next edit then deletes half of the widget's source

- Severity: **S2**
- Confidence: high (reproduced deterministically and by fuzz)
- Evidence: `windows/crates/kern-view/src/state.rs` `set_selection` (normalizes `anchor` and
  `head` against the layout **currently revealed at the old caret**, then moves the caret to the
  head and `settle()`s, which re-lays-out revealed at the head). The widget/emphasis reveal is
  `node.range.start <= caret && caret <= node.range.end` (closed interval,
  `kern-core/src/decoration.rs`), so a caret anywhere inside a widget's source is a legal text
  position while the widget is revealed, and an illegal one once it hides again.
  `EditorState::invariant_violations` itself reports the state as corrupt:
  `["anchor offset 3 is inside widget 2..19"]`.
- Repro (keyboard only, no mouse needed):
  1. Open `x ![image](pic.png) y` (400x120).
  2. Press Right three times: the caret reaches the image's left edge (offset 2), the image is
     revealed as raw text, and the third Right lands at offset 3, inside the widget source.
  3. Press Shift+Right eighteen times (head leaves the image node at offset 21): the image hides
     again, the anchor stays at 3.
  4. Press Backspace.
  Also reachable with one shift-click: after step 2, Shift+click far right (head 21).
  A 45,000-event random public-event fuzz reproduced the same violation 7 times, e.g.
  `["anchor offset 54 is inside widget 38..55"]` in
  `"word averylongwordwithoutanyspaces \n![image](pic.png) *em* "`.
- Expected: every selection end is a legal caret position of the **final** layout (the
  documented invariant), and Copy, Cut, Backspace and Paste all act on the same source range.
- Actual: after step 3 the anchor is inside the hidden widget. `Ctrl+C`/`Copy` returns the whole
  widget placeholder (`"\u{FFFC} y"`, because the display range covers the widget), but
  Backspace/Cut deletes from inside it: the text becomes `x !` (the rest of
  `![image](pic.png) y` is gone). The dirty flag is set; Undo restores the text but restores the
  illegal selection too. A Paste in this state replaces the same partial widget.
- Fix: normalize the anchor against the layout revealed at the **head** (move the caret first,
  sync, then normalize the anchor and settle again), or re-normalize both ends after `settle`
  until stable, and add a debug assertion of `invariant_violations` in `set_selection`. Add a
  regression test: Right into a revealed widget, Shift+Right past it, Cut -> the widget is either
  untouched or removed whole. Note the bug is in the selection model that predates this unit, but
  this unit's mouse policy (Shift+click anchors on the current caret) adds entry points and the
  unit is where the selection invariants are claimed.

### F-AR-006 - A selection that covers only a line break paints a span starting at the line's right edge and extending past the line

- Severity: **S4** (cosmetic, but a very ordinary gesture)
- Confidence: high
- Evidence: `windows/crates/kern-view/src/state.rs` `selection_lines`: when `x1 <= x0` it always
  emits `(x0, advance(' ').max(1.0))` without clamping to `line.width`. For a line where the
  selection starts at the content end and ends at/after the line break, `x0 = x1 = line.width`,
  so the sliver is drawn entirely outside the line. `selection.rs`'s own `assert_tiles` helper
  requires `span.x + span.width <= line.width`, so this contradicts the intended contract.
- Repro: `abc\ndef` (400x120), press End then Shift+Down. Paint plan line 0:
  `selection: [SelectionSpan { x: 24.0, width: 8.0 }]` with `line.width == 24`.
  Same via a drag that crosses exactly one line break (`Down` at far right of line 0, `Drag` to
  `(0, 25)` -> selection `3..4`). A hidden definition line legitimately paints the sliver at 0,
  but a non-empty line should not paint outside itself.
- Expected: no span for a non-empty line whose selected slice has zero visible width (or a sliver
  clamped into `[0, line.width]`).
- Actual: an 8 px selection rectangle floating to the right of the line, on every visual line
  where a selection boundary sits at the line end.
- Fix: only take the sliver branch when `line.source.is_empty()`; otherwise skip (or clamp
  `x` to `line.width.saturating_sub(width)`).

### F-AR-007 - Copy on a non-empty but fully hidden selection emits `SetClipboard("")`, wiping the user's clipboard

- Severity: **S4**
- Confidence: high (behaviour); medium (whether it is intended)
- Evidence: `kern-shell/src/app.rs` `copy`/`cut` only test `selection().is_collapsed()`;
  `kern-view/src/state.rs` `selected_display_text` returns `""` for a range whose display text
  is empty (a fully hidden definition line). The cut path puts `""` on the clipboard and then
  deletes the source.
- Repro: `para\n\n[ref]: /url\n\nmore`, triple-click the `[ref]` line (y=25), then Ctrl+C.
  Effects: `[SetClipboard("")]`. Ctrl+X: `[SetTitle(...), SetClipboard(""), Repaint, SetScrollInfo(...)]`,
  text becomes `para\n\nmore`.
- Expected: a selection whose payload is empty emits no clipboard effect (keep the old clipboard),
  or the copy payload falls back to the source text.
- Actual: the clipboard is silently emptied by a Copy that appears to do something (a visible
  selection), and Cut copies nothing while deleting.
- Fix: compute the payload once and `if payload.is_empty() { return; }` in both `copy` and `cut`
  (Cut can still delete, but then it should not claim a copy).

### F-AR-008 - `word_range_at` accepts offsets that are not char boundaries and returns non-boundary / out-of-document ranges

- Severity: **S4**
- Confidence: high
- Evidence: `windows/crates/kern-view/src/state.rs` `word_range_at` starts from the raw offset and
  advances with `char_at(...).len_utf8()`, so a mid-char offset both starts a range on a non-boundary
  and can overshoot the document end. The method is new public API of this unit.
- Repro: `EditorState` over `a é中x 🙂!` (14 bytes): `word_range_at(11)` -> `11..15` (start is not a
  char boundary, end is past the document); `word_range_at(12)` -> `12..16`.
  `select_word` hides this because `set_selection` normalizes, but any other caller gets an
  invalid range.
- Expected: offset snapped to a char boundary, range clamped to the document.
- Fix: `let offset = buffer.char_to_byte(buffer.byte_to_char(offset));` at the top, and clamp
  `stop` to `end`.

### F-AR-009 - Double-clicking an image widget does not select the widget; it selects the adjacent punctuation/word run

- Severity: **S4**
- Confidence: high
- Evidence: `kern-shell/src/app.rs` `handle_mouse` `DoubleClick` -> `offset_at` -> `select_word`;
  `word_range_at` classifies **raw source** chars and knows nothing about display entries, so a
  click on a widget (whose hit test returns a widget boundary) selects whatever source run starts
  there.
- Repro: `x ![image](pic.png) y`, double-click in the middle of the image -> selection `19..20`
  (just `)`), not the image.
- Expected: the Windows convention selects the whole object (widget source `2..19`) on
  double-click, and a following drag keeps it.
- Actual: a one-char punctuation run is selected and the image itself is not.
- Fix: in `select_word`, if the offset is a widget boundary, select that widget entry's source
  range first; otherwise fall back to the char-class run.

### F-AR-010 - Win32 clipboard read is unbounded: it scans for a NUL without limiting to the global-memory block

- Severity: **S3** (host-only, not executable here)
- Confidence: medium
- Evidence: `windows/crates/kern-shell/src/win32.rs` `clipboard_text` (~lines 893-904):
  `GlobalLock` gives a pointer, then `while *pointer.add(len) != 0 { len += 1; }` runs until a NUL
  is found. `CF_UNICODETEXT` is NUL-terminated by convention, but a malformed/foreign clipboard
  owner controls the buffer; nothing bounds the read to the allocation.
- Expected: the read is bounded by the block size.
- Actual: an unterminated or truncated clipboard buffer makes the host read past its allocation.
- Fix: `let bytes = GlobalSize(handle); let cap = bytes / 2;` stop at `min(cap, first NUL)`, and
  treat a non-terminated buffer as text up to the cap (or as `None`).

### F-AR-011 - `set_clipboard` empties the clipboard before it knows the replacement can be allocated, and all clipboard failures are silent

- Severity: **S4** (host-only)
- Confidence: high (code reading)
- Evidence: `win32.rs` `set_clipboard`: `OpenClipboard` -> `EmptyClipboard` -> `GlobalAlloc`;
  when the allocation or the lock fails it just returns (after freeing), leaving the clipboard
  empty. `open_clipboard` failure also returns silently, so Ctrl+C can appear to do nothing.
- Expected: either the previous clipboard survives a failed copy, or the failure is surfaced
  (`Effect::ShowError`).
- Actual: silent clipboard loss / silent no-op.
- Fix: allocate and fill the global memory first, then open/empty/set; on failure emit an error
  effect (or at least keep the old contents by not emptying until the handle is ready).

### F-AR-012 - `App::open_text` keeps a stale `drag_anchor` (and the focus/scroll bookkeeping) from the old document

- Severity: **S4**
- Confidence: high (code), low reachability from the Win32 host
- Evidence: `kern-shell/src/app.rs` `open_text` replaces the `EditorState` but does not reset
  `drag_anchor`, `focused` or `reported_scroll` (the latter is documented). If a press is pending,
  the next `Drag` event hit-tests into the **new** document and extends from an offset that
  belonged to the old one.
- Repro (embedder level): `App` over `"aaaaaaaaaa"`, send `Mouse(Down)` at x=40 (anchor 5), then
  `open_text(path, "b")`, then `Mouse(Drag)` at x=0. The drag is accepted (a drag with no press in
  the new document should be ignored) and produces `Selection { anchor: Caret { offset: 1 }, head:
  Caret { offset: 0 } }` - the stale anchor clamped to the new document end, selecting backwards.
- Expected: opening a document resets transient pointer state (the host path usually clears it via
  the focus loss of the dialog, but not every embedder does), so the drag is a no-op.
- Actual: stale anchor survives.
- Fix: `self.drag_anchor = None;` in `open_text` (and consider `focused`/`reported_scroll`).

## What held up

- **No panics on degenerate input.** `NaN`, `±inf`, `f32::MAX/MIN` mouse coordinates, wheel deltas,
  scrollbar thumb positions and resize sizes; `usize::MAX` selection ends, `set_caret`,
  `select_word`, `select_line`; a 1.5 MB paste followed by Undo. All handled by the existing
  clamps (`f32::clamp`, `is_nan` guards, `offset.min(doc_end)`), and invariants stayed clean.
- **Paint plan is faithful to the selection slices.** Across 45,000 random public events the
  per-line `SelectionSpan`s in `PaintPlan` were exactly `selection_lines(viewport.lines)` (same
  lines, same x, same width), and `caret_visible == caret.is_some()` on every line, for every event.
- **Selection geometry across soft wraps is sound.** Spans tile the selection, a continued
  selection ends at the line width and the next line starts at 0, wrap-boundary ownership is
  correct in both directions, and affinity combinations at a wrap boundary never produce a span
  on the wrong line.
- **Reversed selections, clamping and hit testing.** Drag backwards keeps the anchor; a click past
  the right/bottom/top/left edges clamps; drag with no prior press is a no-op; drag past the
  viewport autoscrolls and reaches content beyond it; Shift+click keeps the anchor.
- **Focus.** Losing focus hides the caret (every line `caret: None`), clears the drag anchor and
  seals the undo run; regaining focus repaints the caret.
- **Scrollbar.** Line/page/thumb/top/bottom requests clamp at both ends (including `NaN`/`±inf`),
  metrics follow document height, viewport and position, and only changes are reported.
- **Clipboard policy.** CRLF and lone CR are normalized on paste; paste replaces a live selection;
  Cut is one undo step; empty clipboard answers are no-ops.
- **The claimed gates reproduce**: 530 tests pass on Linux and the GNU-target `cargo check` passes.
  The Win32 half (message translation, capture, double-click counting, clipboard ownership,
  scrollbar wiring) is still unexecuted, which the report states honestly and which the brief's
  validation split accepts.

## Verdict

**pass-with-findings**

The unit meets its acceptance criteria and the headless policy is well built, but the selection
model can be left in a documented-invariant-violating state (F-AR-005, S2) that corrupts Markdown
source on the next edit, and the selection paint has one geometry bug (F-AR-006) on an ordinary
gesture. Neither is caught by the current tests: the seeded selection reference model is
Markdown-inert and widget-free, and the event-soup seed does not reach the reveal-then-leave
sequence.
