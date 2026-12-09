# KU-win-022 adversarial review

Role: ADVERSARIAL REVIEWER (replace / replace-all)
Agent: SubQ Savant 1.4 Free (OpenCode)
Base: `11739a7` ("Add find bar with smart-case search (KU-win-021)")
Tree: working tree of `~/Projects/kern` (uncommitted KU-win-022 changes)
Date: 2026-12-10

Probe harness (read-only w.r.t. the repo): `.swarm/scratch/KU-win-022/adv/`
(`cargo run` in that directory). Full output: `.swarm/scratch/KU-win-022/adv-output.log`.
The harness fuzzes the matcher against an independent naive one-fold matcher, the
replace-all assembly against a right-to-left `String::replace_range` model, replace-one
against a naive re-match model, and drives `App`/`Command::ReplaceAll` over random
Markdown documents with undo/redo/invariant checks. No repository source file was
modified.

## Verdict

**pass-with-findings** - the core replace-all semantics are solid (non-cascading,
cap boundary, one-undo step, exact text restore), but replace-one does not always
replace the active match, and the "exact selection restore" claim does not hold on
Markdown documents. Details below.

## Findings

### F-AR-001 - Replace-one can replace far more than the active match

- **Severity:** S2 (major: wrong content deleted; undo recovers)
- **Confidence:** high for the over-replacement; medium for the exact span (layout-dependent)
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs:1394-1440`: `replace_one` implements the
    replacement as `set_selection(match range)` followed by `Command::Insert` /
    `Command::DeleteSelection`.
  - `windows/crates/kern-view/src/state.rs:366-377` (`set_selection`) normalizes both
    ends to legal caret positions. Atomic inline widgets, hidden marker entries and
    CRLF are snapped to their edges, so the selection can be wider than the match.
  - Deterministic UI repro: document `"i ![image](pic.png) tail"`, query `i`,
    replacement `XX`, press `Alt+R` twice:
    - after the first press: `"XX ![image](pic.png) tail"`, active match `5..6`;
    - second press: actual `"XX ![XX tail"`; expected `"XX ![XXmage](pic.png) tail"`.
      The rest of the image construct (`image](pic.png)`) was deleted.
  - Direct view repro: `"XX ![image](pic.png) tail"`, `set_caret(2)`, then
    `set_selection(5..6)` normalizes to `5..20` (and `Insert` deletes the rest of the
    widget); with `set_caret(5)` the same selection stays `5..6`.
  - CRLF (API-only, query would contain a control char): `"a\r\nb\r\n"`, range `2..3`
    normalizes to `1..3`. Replace-one reports `2..3`, produces `"aXb\r\n"`, and its
    post-edit selection `2..3` covers `b`, not the inserted `X` - the reported range and
    selection no longer describe the edit.
  - Seeded app fuzz: 90 of 200 Markdown rounds diverge from "replace exactly the active
    range" (`FUZZ-APP-ONE`, log). The divergence is layout-dependent; `[link](...)`,
    inline code and emphasis probes were exact, image widgets and CRLF were not.
- **Expected:** replace exactly the active match (the brief's AC-3), or refuse/report
  when the match is not an editable selection.
- **Actual:** the effective edit is the normalized selection, which can delete the
  remainder of a widget; the post-edit selection is computed from the match range, not
  from what was applied.
- **Fix:** add a range-based command (e.g. `Command::ReplaceRange { range, text }`) that
  calls `EditorState::replace_source` directly - it already edits arbitrary source
  ranges as one history record - instead of routing through selection normalization;
  then recompute the find state from the actual text. At minimum, derive the post-edit
  selection from the actually applied range.

### F-AR-002 - Undo of replace-all does not always restore the exact selection

- **Severity:** S3 (minor: selection drift, no text loss)
- **Confidence:** high (reproduced; mechanism partially attributed)
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:1829-1849`: undo restores
    `first.caret_before` / `first.selection_before`, then `apply` runs
    `settle_selection` (`state.rs:608-621`), which re-normalizes the anchor.
  - Seeded probe over Markdown documents (200 rounds): 7 selection mismatches, e.g.
    document `"*em* **strong** plain text "`, pre-command selection anchor `13`,
    head `3`, query `g`, replacement `é中`: before undo `3..13`, after undo `3..15`.
  - Re-applying the stored selection with `set_selection` right after the undo gives
    `3..13` again, so the stored selection is representable; the drift comes from the
    undo/settle path, not from an impossible selection.
  - The shipped test (`kern-view/tests/replace.rs:205-230`) only checks one simple
    selection and asserts the range is exact; `build/report.md` claims "the range is
    exact".
- **Expected:** AC-3 / `Command::ReplaceAll` docs: undo restores the exact original text
  and selection.
- **Actual:** the anchor can be re-normalized to a different offset after undo.
- **Fix:** restore the selection after the layout is synced in the same way
  `set_selection` does (or keep both ends' affinity), and add the undo-selection check
  to the randomized Markdown test instead of only the simple case.

### F-AR-003 - Identity replace-all reports success, drops the selection and records no undo step

- **Severity:** S3 (minor: lost selection that undo cannot recover, misleading status)
- **Confidence:** high
- **Evidence:**
  - `windows/crates/kern-view/src/state.rs:1499-1512`: when the removed text equals the
    replacement, `replace_source` moves the caret to the end of the range and returns
    `None` without recording history.
  - `state.rs:1792-1801`: `replace_all` does not special-case `result.text == text`.
  - App probe: document `"one two one"`, query `one`, replacement `one`,
    selection `0..3`; `Event::FindReplaceAll` leaves the text unchanged, sets status
    `"Replaced 2 matches"`, keeps `undo_len == 0`, and collapses the selection to
    `0..0`.
  - Direct view probe: `"ab a b"`, query `ab`, replacement `ab` -> `undo_len 0`,
    selection `6..6` (document end), no way to undo back to the previous selection.
- **Expected:** a no-op that preserves the selection, or one recorded step that
  restores it.
- **Actual:** success message plus an unrecoverable selection change.
- **Fix:** early-return in `EditorState::replace_all` when `result.text == text`; in
  `App::replace_all`, only set the "Replaced N matches" status when the document
  actually changed (or when a history step was recorded).

### F-AR-004 - Replace-one wraps into its own output at the last match

- **Severity:** S4 (behavioral edge, no data loss)
- **Confidence:** high
- **Evidence:** `windows/crates/kern-view/src/find.rs:476` -
  `state.next_from(range.start + replacement.len())` wraps to match 0 when there is no
  later match. `FindState` over `"a"`, active `0..1`, replacement `"aa"`:
  `a` -> `aa` (active `0..1`, the inserted text) -> `aaa` -> `aaaa` -> ... on every
  further call. The docs hedge exactly this ("...while later matches exist").
- **Expected:** a replacement containing the query is not re-matched.
- **Actual:** with no later match, repeated Alt+R keeps inflating the document.
- **Fix:** when wrapping would land on a match starting before the inserted end, park the
  active match at the end of the inserted text (or leave it unset) instead of wrapping.

### F-AR-005 - `replace_one` trusts the caller's text beyond range validity

- **Severity:** S4 (public-API robustness; the App keeps the contract)
- **Confidence:** medium
- **Evidence:** `windows/crates/kern-view/src/find.rs:460-481` validates only
  `text.get(range.clone())`. `FindState` over `"abc abc"` with active `0..3`, called with
  text `"XYZQRS"`, returns `Some(Replacement { range: 0..3, text: "!" })` - it silently
  replaces unrelated text. The doc comment states `text` must be the haystack, but
  nothing checks it.
- **Expected:** misuse fails loudly or returns `None`.
- **Actual:** a valid-but-wrong range is replaced.
- **Fix:** `debug_assert!` that the range matches the query, or re-verify the one range
  before editing.

## What held up

- **replace-all is non-cascading and the assembly pass is correct.** 3000 seeded
  Unicode cases (docs up to 30 chars, queries/replacements up to 3 chars, caps
  `0..8`, `usize::MAX - 1`, `usize::MAX`) compared with an independent right-to-left
  `String::replace_range` model over the returned match ranges: 0 mismatches, no
  panics. `a` -> `aa` in `aaa` gives `aaaaaa`.
- **The matcher is correct.** 4000 seeded cases compared `find_matches` with an
  independent naive one-fold matcher across ASCII, `ß`/`ẞ`, `İ`, combining marks,
  astral chars, CRLF, Kelvin sign and `ǅ`/`Ǆ`/`ﬃ`: 0 mismatches. This covers both the
  ASCII fast path and the KMP path.
- **Replace-one's match list and advancement are correct when the range is a legal
  edit range.** 453 seeded calls: the replaced range, the recomputed match list and
  the next active match agree with the naive re-match + `next_from` model.
- **App-level replace-all agrees with an independent model and undoes in one step.**
  200 seeded Markdown rounds with `$`-like, unicode, multi-line and Markdown-shaped
  replacements: 0 mismatches, exactly one undo step per replacing round, one undo
  restores the document text.
- **Cap boundary is exact.** Through the App: 10 000 matches are replaced (one undo
  step, "Replaced 10000 matches"); 10 001 are refused with "Too many matches: narrow
  the query to replace all" and no history entry. `cap 0` returns the original text
  with `truncated: true`; exactly-at-cap is not truncated.
- **Whole-document edge cases are safe.** Empty document, query == whole document,
  empty replacement, replacement containing the query, CRLF, combining marks and
  astral chars: structural invariants stay clean and undo/redo restore the exact
  text (e.g. `abc` -> `""` -> `abc`; `🙂a🙂` -> `🙂\u{301}🙂` -> back).
- **No arithmetic panics.** `usize::MAX` and `usize::MAX - 1` caps work in
  `replace_all`, `FindState::new` and `replace_one` (the `cap + 1` overflow is
  special-cased in `search`).
- **Cap boundary is not silently applied through the App.** The shell check runs
  before `Command::ReplaceAll`, which is the only path the host uses.
- **Undo/redo integration works as documented.** Replace-all is one step, replace-one
  is one step per replace, Escape-then-Ctrl+Z restores text and (in simple cases) the
  selection, redo re-applies. Undo while the find bar owns the keyboard is swallowed by
  design (documented in the build report) - verified, not counted as a defect.
- **Existing suites stay green.** `cargo test -p kern-view -p kern-shell` in
  `windows/`: all targets pass (123 kern-view / 138 kern-shell per the report).
- **Hidden-marker replace-all works.** `"**bold** and \`code\`"` with query `**`
  becomes `"bold and \`code\`"`, and undo restores it.
