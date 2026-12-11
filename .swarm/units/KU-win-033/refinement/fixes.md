# KU-win-033 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-001 (Low, reproduced)** Typing a displayed chord selects the wrong row: `"ctrl+s"` selects `Outline`, `"esc"` selects `Settings`. Fix the filter/ranking (exclude or de-prioritize chord text, or rank exact label matches first) and assert the exact selected row in the test (not just that the label is contained).
- **F-TR-002 / F-AR-002 (Low)** `Save` is hidden when clean although it is not a no-op on an untitled document (Ctrl+S still emits `SaveAsDialog`); `Clear recent files` is listed with nothing to clear and silently does nothing. Fix the predicates and/or add feedback.
- **F-AR-003 (S4)** `Replace` reuses Ctrl+H's toggle, so it hides the replacement row when already visible. Make it show/enable replace.
- **F-TR-004 / F-AR-001 / F-AR-005 (Low/S4)** Dispatch-arm tests are unobservable or too weak (`ClosePicker` and `Find` assertions pass even if the arm is wrong/deleted). Make them discriminate.
- **F-TR-005/007 (Low)** Three near-identical page accessors over a private `PickerKind`; `Action`/`ShellAction` are bridged only by a test with repeated effect pushes and display-string chords. Consolidate the accessors and route the bridge through one function.
- **F-TR-006 (Low)** Four doc sites still describe a two-page overlay. Fix.
- **F-TR-008 / F-AR-004 (Low/S4)** `Action::ALL` order vs `COMMANDS` is untested (it holds); the seeded driver uses `Action::from_id` and app-provided selection and models dispatch only for Settings. Add the order test and make the driver predict filtering/selection independently.

## Deferred
- Mouse rows, live rebuild on dirty changes, chord text single-source, recent commands, submenus, command arguments, disabled reasons, menu bar - next palette polish.
- Bring-up readiness packet, DirectWrite pure half - next units.

## Rejected
- None.
