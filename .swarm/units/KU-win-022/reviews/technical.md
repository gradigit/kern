# Technical review - KU-win-022 (replace / replace-all)

Reviewer: technical subagent. Scope: `windows/crates/kern-view/src/{find,state,command,lib}.rs`,
`kern-view/tests/replace.rs`, `windows/crates/kern-shell/src/{app,paint,gdi,win32,lib}.rs`,
`kern-shell/tests/replace.rs`, and the unit record (`brief.md`, `plan.md`, `build/report.md`).
Read-only review: no repo file was modified; probes live in
`.swarm/scratch/KU-win-022/{probe-app,probe-replace}` (git-ignored).

Verified locally (from `windows/`):

- `cargo test -p kern-view` -> 123 passed, 0 failed; `cargo test -p kern-shell` -> 138 passed,
  0 failed (matches `build/report.md:191-192`; both new `replace.rs` suites are 14 and 12).
- `cargo build --release`, `cargo check --workspace --target x86_64-pc-windows-gnu`, host and
  GNU-target `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --all -- --check` - all clean; the report's gate claims reproduce.
- Two scratch probes exercised the app and the raw `EditorState`/`FindState` on hidden-Markdown
  and AltGr inputs; their outputs are quoted in the findings.

## Findings

### F-TR-001 - Replace-one can delete source outside the match when the match sits inside an atomic widget

- **Severity:** MEDIUM
- **Confidence:** HIGH (reproduced headlessly)
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs:1424-1432`: replace-one turns the match into a
    selection with `set_selection`, then applies `Command::Insert`/`DeleteSelection` to whatever
    selection that produced.
  - `windows/crates/kern-view/src/state.rs:366-377` and `state.rs:803-821`: `set_selection`
    normalizes both ends against the layout, snapping offsets inside an atomic widget to its
    edges (the F-AR-005 policy).
  - `windows/crates/kern-view/src/find.rs:460-481`: `replace_one` advances `FindState` against a
    hypothetical text assembled from the raw match range, before the editor has applied anything.
  - `windows/crates/kern-shell/src/app.rs:1434-1438`: the post-edit selection assumes the
    inserted text starts at `range.start`.
  - Probe (`.swarm/scratch/KU-win-022/probe-app/src/main.rs`), document
    `"see [x](https://e.com) end"`, query `"e.c"`, active match `16..19`, caret parked at 0
    (as after a click), Alt+R -> text `"see [x](https://Z end"`: the `om)` of the widget is
    deleted too. With query `".co"` (match `17..20`) the result is
    `"see [x](https://eZ end"` and the selection is `17..18` while the inserted `Z` is at 16.
- **Expected:** replace-one replaces exactly the matched source range and leaves the selection
  over the inserted replacement (the brief's AC-3); `FindState` advances on the document that
  actually results.
- **Actual:** the selection normalizes to the whole widget span (e.g. `16..22`), so the edit
  deletes unmatched source (`om)`); `FindState` is advanced for a text that never existed (the
  app's `refresh_find` then discards that advance); the final selection can miss the inserted
  text. Undo recovers the deletion, but the edit is not the one requested.
- **Fix:** replace in source coordinates, bypassing display normalization: add a view command
  such as `Command::ReplaceRange { range, text }` that goes through `replace_source`, apply it,
  then recompute `FindState` from the actual document and activate the first match at/after the
  actual caret. At minimum, re-read the selection after `set_selection`, use that range for the
  edit and for the post-edit selection, and refresh `FindState` only after the edit. Add a
  regression test with a match inside a hidden widget and the caret outside it.

### F-TR-002 - AltGr `r`/`a` trigger replace-one/replace-all instead of typing

- **Severity:** LOW
- **Confidence:** HIGH (reproduced; real-layout reachability depends on the character AltGr produces)
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs:942-943`: the guards are `key.modifiers.alt` only,
    and they run before the AltGr branch at `app.rs:944-950`.
  - `windows/crates/kern-shell/src/win32.rs:211-235`: AltGr text arrives as `WM_CHAR` with
    Ctrl+Alt state; `win32.rs:807-836` deliberately does not translate AltGr letters from
    `WM_KEYDOWN`.
  - `windows/crates/kern-view/src/input.rs:24-25,87-93,123-129`: Ctrl+Alt is documented as
    AltGr text, not a shortcut chord.
  - Probe: with the replacement field focused, `Key::Char('r')` + `Modifiers::ALT_GR` ran
    replace-one (document changed, field unchanged) and `Key::Char('a')` + ALT_GR ran
    replace-all, while `Key::Char('@')` + ALT_GR typed `@`.
- **Expected:** AltGr (Ctrl+Alt) characters are text; Alt+R/Alt+A (Alt without Ctrl) are the
  replace chords.
- **Actual:** Ctrl+Alt+R/A are consumed as replace chords. On a layout whose AltGr+R/A produces
  exactly `r`/`a` the character is lost and an unintended edit runs.
- **Fix:** `key.modifiers.alt && !key.modifiers.ctrl` (or a shared `is_alt_chord` helper), plus
  an app test using `Modifiers::ALT_GR` for `r`, `a` and a non-chord character.

### F-TR-003 - `Command::ReplaceAll` hardcodes the cap and drops the truncation signal

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:**
  - `windows/crates/kern-view/src/command.rs:104-117`: the command carries no cap; the doc
    delegates the check to the caller.
  - `windows/crates/kern-view/src/state.rs:1792-1801`: `DEFAULT_MATCH_CAP` is passed and
    `result.truncated` is ignored; only `replaced == 0` is checked.
  - `windows/crates/kern-shell/src/app.rs:1446-1478`: the only refusal is here, based on the
    shell's `FindState::truncated()`.
  - `windows/crates/kern-view/src/find.rs:460-465`: `replace_one` likewise re-derives
    `truncated` from a caller-supplied cap, so a state built with cap N can silently change
    meaning.
- **Expected:** the cap is a property of the search session, and a "Replace all" command cannot
  silently apply a partial replacement.
- **Actual:** a direct caller of `Command::ReplaceAll` gets the first 10k matches replaced with no
  signal; the shell guard is a convention, not an invariant, and the `FindState` cap can differ
  from the command's.
- **Fix:** carry the cap in the command (or in `FindState`, fixed at construction) and return
  `{ replaced, truncated }` in `EditOutcome`, or refuse inside the command when truncated. The
  shell's refusal then sits on top of a safe primitive.

### F-TR-004 - Redo of replace-all puts the caret at the document end, not the parked first match

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs:1465-1470`: after the forward command the app parks
    the caret at the first match.
  - `windows/crates/kern-view/src/state.rs:1534-1544`: the undo record's `caret_after` is the end
    of the inserted whole-document text.
  - `windows/crates/kern-view/src/state.rs:1852-1872`: redo restores `last.caret_after`.
  - Probe: `"x one two one"`, replace `one` -> `1`: forward caret 2, undo caret 0, redo caret 9
    (document end; the view scrolls to the bottom).
  - `windows/crates/kern-view/tests/replace.rs:227-229`: redo asserts the text only.
- **Expected:** redo leaves the view where the forward command did (first replaced match), or at
  least at a recorded, stable position.
- **Actual:** forward and redo disagree; redo jumps to the document end.
- **Fix:** let `Command::ReplaceAll` itself set the caret to the first replaced match before the
  record's `caret_after`/`selection_after` are stored (the view already has the match list), and
  drop the app-level parking; or re-park the caret in the app after redo.

### F-TR-005 - Replace-all reports success when nothing changed

- **Severity:** LOW
- **Confidence:** HIGH (reproduced)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:1499-1511`: an identical replacement returns without
    recording history.
  - `windows/crates/kern-shell/src/app.rs:1463-1477`: the app sets `"Replaced {count} matches"`
    and parks the caret unconditionally after `Command::ReplaceAll`.
  - Probe: `"one two one"`, query `one`, replacement `one`, FindReplaceAll -> text unchanged,
    `undo_len() == 0`, status `"Replaced 2 matches"`.
- **Expected:** a no-op reports no change (or no status).
- **Actual:** the strip claims two replacements and the caret jumps, but no undo step exists.
- **Fix:** derive the status from `outcome.document_changed` (e.g. "Nothing to replace"
  otherwise) and park only when the document changed.

### F-TR-006 - Replace-one lacks an app-level randomized/model test and widget cases; several new surfaces are untested

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:**
  - `windows/crates/kern-shell/tests/replace.rs:103-136`: replace-one through the app is two
    fixed cases.
  - `windows/crates/kern-view/tests/replace.rs:356-408`: the seeded replace-one test models the
    `FindState` text only; it never goes through the editor's selection normalization, so it
    cannot catch F-TR-001.
  - `windows/crates/kern-shell/tests/replace.rs:279-322`: the seeded app test covers replace-all
    only.
  - Not covered anywhere: matches inside hidden Markdown/widgets for replace (hidden-only matches
    are already counted per `kern-shell/tests/find.rs:347-369`), AltGr chords (F-TR-002), strip
    second-row clicks (`app.rs:972-1001`), the `FindStrip.replace`/`status` mirrors, the redo
    caret (F-TR-004), a replace-all whose replacement equals the matches (F-TR-005), and
    `last_edits().len() == 1` for the one-primitive-edit claim.
- **Expected:** replace-one is exercised through the editor it actually mutates, including the
  hidden-source edges the report acknowledges.
- **Actual:** randomized strength is concentrated on the pure matcher and replace-all; the
  integration path that produced F-TR-001 is untested.
- **Fix:** add an app-level seeded replace-one test with a naive model over the actual editor
  text/selection, plus widget-spanning and AltGr regression cases.

### F-TR-007 - The report overstates replace-one exactness and replacement one-line-ness

- **Severity:** LOW
- **Confidence:** HIGH
- **Evidence:**
  - `.swarm/units/KU-win-022/build/report.md:96-100`: "Replace one replaces the active match
    only."
  - `build/report.md:105-123` ("the range is exact" at line 114) and `build/report.md:279-283`:
    the hidden-match limitation says matches in hidden syntax "are replaced too", not that the
    replaced range can widen past the match.
  - `build/report.md:142`: "Replacement text is one line (control characters dropped)", while
    `windows/crates/kern-shell/src/app.rs:1313-1320` accepts arbitrary `FindReplaceChanged`
    text and the seeded shell test uses `"a\nb"` (`kern-shell/tests/replace.rs:283`).
- **Expected:** the report names the widget-normalization caveat (F-TR-001) and the multi-line
  event path.
- **Actual:** the claims are stronger than the implementation.
- **Fix:** fix F-TR-001 and update the report; at minimum add both to the limitations section.

## Assessment by check area

- **API.** `replace_all(text, query, replacement, cap) -> ReplaceResult` and
  `Command::ReplaceAll` match the brief; `ReplaceResult { text, replaced, truncated }` is the
  right shape for a capped pure operation. `replace_one(&mut FindState, text, replacement, cap)
  -> Option<Replacement>` is convenient but split-ownership: it mutates navigation state for a
  hypothetical text the caller may not produce. Replacement should **not** be part of
  `FindState` (it is input/presentation state, and `FindState` stays a reusable pure value), but
  the **cap** should be: it is a property of the match list that `FindState` already applies,
  and today every post-edit recompute has to be told it again (F-TR-003). The one real API
  hazard is the assumption behind F-TR-001: `Replacement.range` is only sound if the caller
  edits exactly that range.
- **Undo semantics.** `GroupKind::None` is correct: one primitive record, one `HistoryStep`,
  no merging with a typing run; a new edit clears redo. Undo restores the exact text and the
  recorded selection (the anchor affinity is renormalized by the settle pass, the range is
  exact in the tested cases). Redo re-applies the same record but restores `caret_after` = the
  end of the whole-document insert, which the app's forward path then overrides by parking -
  forward and redo disagree (F-TR-004). Selection restore after replace-one is the match
  selection taken just before the insert, which is the right undo target.
- **Non-cascading proof.** The right-to-left equivalence argument is sound: replacing later
  ranges first never invalidates earlier offsets, and the left-to-right assembly produces the
  same concatenation. The implementation is O(text) and the proof is stated in the docs. The
  naive model is algorithmically independent (`str::find` / full lowercase vs KMP / first-scalar
  fold), but it shares the specification and samples only the single-scalar-fold subclass; the
  `İ` divergence is explicitly excluded and documented. For replace-one the model only covers
  `FindState` text, not the editor selection, which is why it misses F-TR-001.
- **Cap coupling.** Acceptable for the product path as documented (the shell refuses a truncated
  list with a strip message), but not acceptable as an invariant: the view hardcodes the cap and
  discards `truncated`, so a direct caller can silently partially apply. The refusal policy is in
  the right layer (shell); the missing signal is in the wrong one (F-TR-003).
- **App find-bar state machine.** Field focus, Tab reveal, Ctrl+H toggle, Enter per field,
  Escape, and viewport accounting are coherent: strip height is `line_height * rows + 8`, the
  editor height is remembered and restored on close, resize updates it, and the row hit-test
  threshold matches the paint geometry. The status message and strip mirrors are wired. Nits:
  the Alt chords do not exclude AltGr (F-TR-002); `App::find_field()`/`FindBar::field()` return
  `Some` while the bar is unfocused, contrary to their doc; Shift+Tab and Ctrl+Tab cycle forward
  like Tab; a strip click claims focus for any mouse kind; `Event::Paste` while the bar is
  focused still edits the document behind it (pre-existing from KU-win-021, more visible now
  that there is a replacement field).
- **Win32 accelerators and AltGr.** The `ctrl ^ alt` predicate is the right way to keep AltGr
  letters on the `WM_CHAR` path, and translating Alt-only chords is what makes Alt+R/A reach the
  app; the host still owns no policy. Host code remains type-checked only (no Windows run in
  this project), and Alt chords also generate `WM_SYSCHAR` after the consumed `WM_SYSKEYDOWN`;
  with no menu that should be inert, but it is unvalidated on a real host.
- **Tests.** Strong where it counts: pinned non-cascading cases, the naive right-to-left model,
  cap boundaries (exact cap, cap 0), empty/query-containing/unicode/`$` replacements, case
  sensitivity, no-match no-ops, one-undo replace-all at both layers, and two seeded randomized
  comparisons with undo. The gaps are the replace-one editor path and the new UI surfaces
  (F-TR-006).
- **Docs/report honesty.** The report is candid about the cap coupling, hidden-match policy,
  undo swallowed while the bar is focused, and the missing child `EDIT`; the gate claims
  reproduce. It overstates replace-one exactness and one-line replacement (F-TR-007).

## Strengths

- `replace_all` is a small, well-documented pure function that matches once on the original
  text; the left-to-right assembly is O(text) and provably equal to the classic right-to-left
  application. The cascade trap is closed by construction, not by luck.
- `replace_one` advances with `next_from` past the inserted text, so a replacement containing
  the query does not re-match itself - this closes the KU-win-021 F-TR-003 gap.
- Replace-all is genuinely one primitive whole-document edit: one record, one history step,
  exact text and selection restore, and a working redo.
- The truncation signal in `FindState` is reused rather than re-invented, and the shell refuses
  a capped replace-all with an explanatory strip message instead of silently replacing a prefix.
- The naive reference matcher is independent in algorithm, and the test documents the one-fold
  vs full-fold divergence and avoids it in the alphabet rather than hiding it.
- App integration covers the edges that usually rot: open/toggle/Tab/resize viewport accounting,
  close restore, row hit-testing, per-field Enter, status, and mouse/focus handoff.
- Win32 changes are minimal and principled: one predicate, two VK mappings, a second painted row
  with focus markers, status and accelerator hints; no matching or editing policy leaked into
  the host.
- Honest gates: 123 + 138 tests pass, clippy (host and GNU), GNU check, fmt and release build are
  clean, and the report's limitations are mostly candid.

## Verdict

**Accept with revisions.** Replace/replace-all semantics are correct and complete against the
brief, the non-cascading proof holds, replace-all is a true single undo step, and every gate
passes on this machine. F-TR-001 should be fixed before shipping (or replace-one should refuse
when the normalized selection differs from the match, with the caveat documented): today a
match inside a Markdown widget can delete source the user never matched. F-TR-002 is a
one-line fix. F-TR-003..007 are API polish, redo/status consistency, test coverage and report
accuracy that can follow.
