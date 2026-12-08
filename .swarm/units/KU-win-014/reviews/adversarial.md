# KU-win-014 adversarial review - `kern-view` M0

- **Unit:** KU-win-014 (`kern-view` M0: editor state, caret/selection, motions, edits, undo/redo, reveal-aware layout)
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-09
- **Inputs read:** `windows/crates/kern-view/src/{caret,command,history,state}.rs`, `windows/crates/kern-view/tests/*`, `windows/crates/kern-layout/src/{layout,hit}.rs`, `windows/crates/kern-core/src/display.rs`, `.swarm/units/KU-win-014/{brief,plan}.md`, `.swarm/units/KU-win-014/build/report.md`
- **Method:** read-only review plus an out-of-tree probe crate at `.swarm/scratch/KU-win-014/adv` (path dependencies on the workspace crates; no repo source touched). Every repro below was executed; the probe sources are kept in the scratch directory.
- **Baseline:** `cargo test -p kern-view` passes (48 tests), so every finding below is something the current suite does not catch.

## Findings

### F-AR-001 - Vertical motion (Up/Down/PageUp/PageDown) resolves the caret's line without its affinity: lines are skipped, Up can be a no-op, and the column jumps to the line end

- **Severity:** S2
- **Confidence:** high (reproduced in probes P1/P2/P41/P50/P72; the same code path serves PageUp/PageDown)
- **Location:** `windows/crates/kern-view/src/state.rs` `move_line` (596-617), `move_page` (620-636), called from `move_caret` (707-775)

**Evidence.** `move_line` uses `self.layout.line_at_source(caret.offset)`, which assigns a shared source offset to the *later* visual line. But a caret with `Affinity::Before` at a soft-wrap boundary is painted on the **earlier** line (`Layout::caret_rect_with` -> `caret_line` in `hit.rs` 86-105; the suite's own `affinity_splits_a_soft_wrap` proves it). So the line used for Up/Down is one line below the line the caret is drawn on. In addition, `offset_at_point_with(point, Affinity::Before)` returns the boundary source and `Caret::before` keeps it painted on the earlier line, so with `desired_x` equal to a line width the motion is a fixed point.

**Repro** (width 40, 8 px monospace -> 5 chars per visual line; text `"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"`):

```rust
let mut s = EditorState::from_text("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n", 40.0, 200.0);

s.set_caret(Caret::before(15));          // start of visual line 3
s.apply(Command::Move(Motion::Up));
// expected: offset 10 (line 2)
// actual:   offset 15 (no-op)

s.set_caret(Caret::before(10));          // start of visual line 2, painted at end of line 1
let y0 = s.caret_rect().unwrap().y;      // 20
s.apply(Command::Move(Motion::Down));
let y1 = s.caret_rect().unwrap().y;      // 60
// expected: y1 - y0 == 20 (one visual line)
// actual:   y1 - y0 == 40 (one visual line skipped)

s.set_caret(Caret::before(0));
s.apply(Command::Move(Motion::Down));
// expected: caret painted at (x, 20)
// actual:   caret { offset: 5, Affinity::Before } painted at (40, 0):
//           same line, jumped horizontally to the line end
```

`Down` then `Up` only round-trips while `desired_x` is still the value set at the start of the run; any `set_caret`, Home/End, or horizontal motion clears it, after which `Up` is stuck at wrap boundaries (probe P1/P72).

**Fix.** Resolve the owning line from the painted position, not from `line_at_source`: use `line_at_display_with(map.source_to_display(offset, affinity), affinity)` (or the `caret_line` logic), then move one line from there. Return the affinity that paints on the target line (e.g. `Caret::after(source)` when the hit is a later line's start) or normalize the result against the target line. Add regression tests: N presses of Down visit N distinct visual lines; Down then Up round-trips after a `set_caret`; a vertical move never changes x when the target line is long enough.

### F-AR-002 - Home/End on a soft-wrapped line paint the caret on the neighbouring visual line

- **Severity:** S3
- **Confidence:** high
- **Location:** `state.rs` `line_edge` (670-704)

**Evidence.** `LineStart` always returns `Affinity::Before` and `LineEnd` always `Affinity::After`. At a soft-wrap boundary those affinities mean "end of the previous line" / "start of the next line". Offsets are correct; the painted rect is not. Probes P3/P30/P51:

```rust
let mut s = EditorState::from_text("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n", 40.0, 200.0);
s.set_caret(Caret::before(6));            // visual line 1
s.apply(Command::Move(Motion::LineStart));
// actual:   caret { offset: 5, Affinity::Before }, caret_rect().y == 0 (line 0)
// expected: painted at y == 20 (line 1 start)

s.set_caret(Caret::before(2));            // visual line 0
s.apply(Command::Move(Motion::LineEnd));
// actual:   caret { offset: 5, Affinity::After }, caret_rect().y == 20 (line 1 start)
// expected: painted at y == 0 (line 0 end)
```

Measured for four cases (`Home@line1`, `End@line0`, `Home@line3`, `End@line3`): all four paint on the wrong line.

**Fix.** At a soft-wrap boundary use the affinity that keeps the caret on the line the motion names (`After` for LineStart, `Before` for LineEnd); keep `Before`/`After` only for hidden-marker edges (which is what the current comment justifies). Or derive the affinity from `line_at_display_with` on the target line. Add a rect assertion (not just an offset assertion) to `home_and_end_soft_versus_hard`.

### F-AR-003 - Backspace/Delete "atomic unit" deletion of a widget is unreachable, and the hidden-marker test proves nothing

- **Severity:** S3
- **Confidence:** high on the facts, medium on which side is intended
- **Location:** `state.rs` `unit_before` (873-892), `unit_after` (896-919); `tests/edit_roundtrip.rs::backspace_deletes_a_hidden_marker_atomically` (290-298); report section 3

**Evidence.** The reveal policy is deliberately "closed interval ... so the delimiters stay editable at both edges" (`kern-core/src/decoration.rs` 29-31, 992-994). Consequently, a caret at either end of an image widget sees the whole image as `Text` entries, never a `Widget` entry, and Backspace/Delete remove one syntax char:

```rust
// "x ![alt](pic.png) y\n", widget source 2..17
s.set_caret(Caret::before(17));           // widget end
s.apply(Command::Backspace);
// actual: "x ![alt](pic.png y\n"          (the ")" was removed)
// report claim: the widget is removed whole

s.set_caret(Caret::before(2));            // widget start
s.apply(Command::Delete);
// actual: "x [alt](pic.png) y\n"          (the "!" was removed)
```

The existing marker test is hollow because the leading `*` of `*em*` is one char - one-char text deletion and whole-entry deletion are indistinguishable. With a two-char marker:

```rust
let mut s = EditorState::from_text("**b**\n", 400.0, 200.0);
s.set_caret(Caret::before(2));
s.apply(Command::Backspace);
// actual: "*b**\n"   expected if atomic: "b**\n"
```

A scan of every caret position of six marked documents found multi-char removals only for CRLF. The hidden branch is reachable only for never-revealed block markers (link reference definitions): `Delete` at offset 0 of `"[ref]: /url\nnext\n"` removes the 11-char hidden definition.

**Fix.** Decide the policy: (a) revealed syntax is editable text -> delete the widget branch, rename the test to what it checks, and correct the report/`command.rs` docs; or (b) widgets and markers stay atomic for deletion -> choose the deletion unit from a map built without the caret reveal. Either way the test must use a multi-char marker and an image widget.

### F-AR-004 - The randomized replay has no reference `String` model after each command (AC-2), and the motion matrix cannot catch stuck or wrong-line motions

- **Severity:** S3
- **Confidence:** high
- **Location:** `windows/crates/kern-view/tests/{randomized.rs,edit_roundtrip.rs,motion_matrix.rs}`

**Evidence.**
- `randomized.rs` asserts invariants, caret legality and (every 10 steps) layout freshness; it never compares the document text against a reference model after a command, and only checks text at the start/end of a full undo/redo cycle (AC-2 explicitly asks for "document text equals a reference String model").
- `edit_roundtrip.rs`'s `Reference` **syncs the caret and selection from the view** before every edit (`reference.sync(&state)`), so it validates edits only - a motion that leaves the caret at the wrong place is invisible to it.
- `motion_matrix.rs` asserts `after.offset <= before.offset` for Up/PageUp, which a no-op satisfies, and never checks the painted line.

As a result F-AR-001 and F-AR-002 pass the entire suite.

**Fix.** Add assertions on the painted geometry (Down increases `caret_rect().y` by exactly one line height, Up decreases it, Home/End paint on their own line, Down-then-Up round-trips after `set_caret`), and predict caret/selection in the plain-text reference model for at least the simple motions instead of syncing them from the view. Comparing text after every command in the markdown replay (against a replay of recorded edit primitives) would also close the AC-2 wording.

### F-AR-005 - `Command::SetWidth` does not keep the caret in view while `EditorState::set_width` does; shrinking the viewport can also leave the caret off-screen

- **Severity:** S3
- **Confidence:** high
- **Location:** `state.rs` `apply` (299-318), `set_width` (257-262), `set_viewport_height` (247-254)

**Evidence.** Both paths use the same width, but only the setter runs `settle()` (follow the caret):

```rust
// 30 lines, viewport 100, caret at DocumentEnd, then width 400 -> 20
s.apply(Command::SetWidth(20.0));
// actual:   scroll = 500, caret rect y = 1780 -> invisible
// s.set_width(20.0): scroll = 1700, caret visible

s.apply(Command::SetViewportHeight(20.0));   // caret at DocumentEnd
// actual:   scroll = 0, caret y = 580 -> invisible
```

The viewport test only covers *growing* the viewport (`SetViewportHeight(10_000)`), so the shrink path is untested.

**Fix.** Call `follow_caret()` after `SetWidth`/`SetViewportHeight` in `apply` (they are layout/viewport changes, not explicit scrolls), or make the command and setter paths identical and document the difference.

### F-AR-006 - "Document end" is inconsistent between `Move(DocumentEnd)` and `set_caret(Caret::before(end))` when the document ends with a hidden marker

- **Severity:** S4
- **Confidence:** medium (behavior is defensible, the inconsistency is not)
- **Location:** `state.rs` `DocumentEnd` (757), `normalize_caret` (436-456)

**Evidence.**

```rust
// text "x *em*" (trailing hidden closing marker at 5..6)
s.set_caret(Caret::before(6));      // actual: { offset: 5, Affinity::Before }
s.apply(Command::Move(Motion::DocumentEnd)); // actual: { offset: 6, Affinity::Before }
```

`DocumentEnd` bypasses normalization; `set_caret` normalizes `Before` at a hidden run to its start. The two ways of asking for "the end" give different carets, so a following `Insert` lands before or after the marker depending on the route.

**Fix.** Normalize `DocumentEnd`'s result (or use `Affinity::After` there), or document that `Before` at a hidden run means its start and make `DocumentEnd` consistent with it.

### F-AR-007 - `Join` (and Enter's code-block test) at an offset in a block gap act on the preceding block, behind the caret

- **Severity:** S4
- **Confidence:** medium (matches the literal doc "the caret's visual line", surprising from the caret's source position)
- **Location:** `state.rs` `join` (1008-1028), `in_code_block` (985-993), `block_containing` (378-389)

**Evidence.** With `"a\n\nb\n"` (blocks `0..2` and `3..5`):

```rust
s.set_caret(Caret::before(2));   // the blank line, painted at the end of line "a\n"
s.apply(Command::Join);
// actual: "a\nb\n"  - the break at offset 1, before the caret, was deleted
```

Join at offset 3 deletes the break at offset 4 (ahead of the caret) instead, so the same key deletes behind the caret at offset 2 and ahead of it at offset 3. Likewise `in_code_block` clamps a gap offset to the previous block, so `Enter` just after a code block inserts one `\n` (code behavior) instead of the paragraph `\n\n`.

**Fix.** Decide whether a gap offset belongs to the line it is painted on (document it explicitly) or to the following block; either way make `Join`/`Enter` use the same rule and add a test for a blank-line caret.

## What held up

- **Edit semantics on plain text.** Thousands of random `Insert`/`Backspace`/`Delete`/`Enter` commands matched a naive `String` model exactly (probes P22: 0 mismatches; P52 divergences were only `Join` at gap offsets and `Join` with a live selection, both matching the code's documented policy).
- **Undo/redo discipline.** Typed/backspace/delete runs group correctly, a motion seals a run, a new edit clears redo, no-op edits do not clear redo, undo restores text + caret + selection, and undo-all -> redo-all returns to the normalized tip (P62: 0 failures over 30 randomized sessions x 80 commands; P7/P15/P23/P38/P39/P40).
- **Multi-block selections.** `Insert`/`Backspace`/`Delete` over a selection spanning blocks and hidden markers collapse to the ordered range, and undo restores both text and the exact selection (P5/P9/P34).
- **CRLF and multibyte text.** CRLF is one deletion unit; astral/CJK characters insert, delete and undo/redo round-trip (P15/P61/P71).
- **No panics on hostile input.** Empty document with every motion, `usize::MAX` caret, NaN/negative/infinite width, viewport and scroll, repeated commands at the document end (P12/P13/P32/P33).
- **Invariants.** No `invariant_violations` after any probe command, and the caret never diverged from `selection.head` across 500 random commands (P64). The one exception class is the geometry bugs above, which the invariant set does not model.
- **Reveal-aware layout.** Caret-line reveal, away-collapse, per-line quote reveal and height updates behave as tested; the rebuild condition correctly uses the exact caret offset.

## Verdict

**pass-with-findings.**

The editing/undo core is solid and well tested, but F-AR-001 is a real S2 defect in the vertical motions that AC-2 names explicitly (Down can skip a visual line and Up can be a no-op at any soft-wrap boundary), and F-AR-002 puts Home/End on the wrong visual line. Both should be fixed before a shell builds on `caret_rect`/Up/Down, and F-AR-004 explains why the current suite cannot see them. F-AR-003, F-AR-005, F-AR-006 and F-AR-007 are smaller policy/consistency issues.
