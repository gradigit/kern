# KU-win-022 plan

## Approach A (chosen)
- kern-view `find.rs`:
  - `replace_one(state, text, replacement) -> Option<Edit>`: replace the active match range, then recompute matches and set active to the first match at/after the end of the replacement.
  - `replace_all(text, query, replacement, cap) -> ReplaceResult { text, replaced, truncated }`: collect matches on the original text, apply right-to-left into a String, never re-match inserted text.
- kern-view `state.rs`: `Command::ReplaceAll { query, replacement }` performing one `apply_edit` over the whole range (one undo step) and restoring selection on undo naturally via history.
- kern-shell App: replacement field in find state; events `ReplaceTextChanged`, `ReplaceOne`, `ReplaceAll`, `FindToggleReplace`; effects reuse `SetFindStrip`.
- Win32 strip: a second line with the replacement text and `Alt+R`/`Alt+A` accelerators, type-checked only.
- Tests per brief, with an independent naive replacer.

## Approach B (rejected)
- Sequential left-to-right replacement on the mutated text: cascades, the classic bug.

## Risks
- Undo grouping: use one edit for replace-all; replace-one is one edit per call.
- Active match after replacement: recompute from the new text.
- Cap behavior must be explicit.
- Unicode offsets: matches are byte ranges on char boundaries.

## Rollback
Revert the commit; find remains.
