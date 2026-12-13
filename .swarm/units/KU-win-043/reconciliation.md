# KU-win-043 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: provider model, snapshot/range arithmetic, feature gating | 1,275 workspace tests passed before the final small fix; a11y suite 19 tests; `uia` off reverts WM_GETOBJECT to the old fallthrough | complete |
| AC-4 | Windows UIA probe: Document element, text, selection, caret | Native `IUIAutomation` probe: Name "Kern document", ControlType Document, keyboard focusable, Value read-only length 37, document text equals file, caret 0 -> 4 (RIGHT) -> 4..6 selection "A " -> offset 5/38 chars after typing X -> offset 4/37 chars after Ctrl+Z; TextPattern2/GetCaretRange queried after the fix round | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-shell, Cargo.toml feature, LIMITATIONS.md, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 5 S3, 6 S4). The S2 (UIA events raised while `&mut Host` was borrowed) was fixed by publishing the snapshot inside the borrow and delivering events after; range normalization, `GetSelection`, `TextPattern2`, surrogate handling, attributes, and events were fixed.
- Technical: accept for v1 with follow-ups (15). `TextPattern2` answered, ranges normalized, bounded stepping, the snapshot generation fix, and the S4s. Remaining: manual Narrator/NVDA session, read-only selection, no bounding rects/RangeFromPoint.
- Regression: pass-with-findings (1 S4 borrow issue, fixed by the S2 repair). With `uia` off, behavior is exactly the old fallthrough.
- Brainstorm: UIA follow-ups (editable text, geometry, overlays), remaining gaps (math, installer/signing, bidi, Mermaid), benchmark variance policy, v1-complete definition.

## Orchestrator-completed fix
The technical review's F-TR-001 (a replaced document could leave stale text because change detection used the per-index revision, which restarts at zero) was not covered by the repair round. The orchestrator closed it: `App::generation()` accessor, a pure `a11y::text_changed(prev_revision, revision, prev_generation, generation)`, its use in the UIA bridge, and two tests (`a_replaced_document_counts_as_a_text_change`, `opening_a_second_document_advances_the_generation`).

## Notes
- The managed `UIAutomationClient` range crash is the documented .NET Windows 11 client bug; the native client works on the same ranges.
- UIA is read-only; no bounding rectangles or RangeFromPoint; ranges are snapshots.
- 175+ native Windows shell tests pass.

Verdict: ACCEPTED.
