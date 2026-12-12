# KU-win-038 regression review

Role: regression reviewer (subagent).
Tree: `8c9248f` (KU-win-038) reviewed against `5bfcb62` (KU-win-037); working tree clean except the
pre-existing untracked `windows/.swarm/` scratch from earlier units.
Scope reviewed: `windows/crates/kern-shell/**` (src + tests), `windows/USAGE.md` (orchestrator edit),
and the `.swarm`/`wiki` bookkeeping in the commit. `windows/BRING-UP.md` was read for cross-checking
but is outside this unit's scope.
Evidence log: `.swarm/scratch/KU-win-038/cargo-test.log` (fresh `cargo test --workspace --no-fail-fast`,
exit 0); GNU check, clippy (host + GNU) and fmt re-run in this session.

Severity legend: S1 blocker · S2 major · S3 moderate · S4 minor/nit.

## Findings

### F-RR-001 - `USAGE.md` documents `Ctrl+N` and still says there is no New document command
- **Severity**: S3
- **Confidence**: High
- **Evidence**:
  - `windows/USAGE.md:23` (orchestrator edit in this commit): `| Ctrl+N | New document (prompts to save or discard unsaved edits) |`.
  - `windows/USAGE.md:154`, same file, "Known limitations": `No "new document" command: the app starts untitled and opening replaces it.`
  - `windows/BRING-UP.md:326` carries the same stale sentence (outside this unit's scope; flagged by the builder's report limitation 1).
  - The docs guard cannot see it: `SHIPPED_CAPABILITIES` in `windows/crates/kern-shell/tests/docs.rs:418-427` lists overlay mouse and panic reporting, not New, and it only checks `BRING-UP.md`, not USAGE's limitation list.
- **Expected**: the limitation is removed or rewritten when the `Ctrl+N` row is added, so the shipped doc does not both promise and deny the command.
- **Actual**: the same file promises `Ctrl+N` and denies that a New command exists; a user reading the limitations is misinformed. (The row itself is correct and enforced by the docs tests.)

### F-RR-002 - The rewritten row test derives both sides from the same binding source, so a binding removed from code *and* docs still passes
- **Severity**: S4 (test-strength nuance; compensated elsewhere)
- **Confidence**: High
- **Evidence**:
  - `windows/crates/kern-shell/tests/docs.rs:364-391` (`shortcut_rows_describe_the_action_they_run`): `checked` is built from USAGE table rows only when `shell_shortcut(event)` returns `Some`, and `bound` is built from `ctrl_bindings()` (the same `shell_shortcut`). The final assertion is `assert_eq!(checked, bound)`.
  - Before this commit (`8c9248f^:windows/crates/kern-shell/tests/docs.rs`) the assertion was `assert_eq!(checked.len(), 12, ...)`: removing a binding from `shell_shortcut` left `checked` short and failed.
  - Now, if `shell_shortcut` loses a binding entirely, both sides shrink together and the test still passes.
  - Compensation: `windows/crates/kern-shell/tests/commands.rs::shortcut_details_agree_with_the_key_table` pins one `(Action, ShellAction)` pair per action, and `every_ctrl_binding_has_a_documented_chord` still covers every *remaining* binding. So the loss would be caught by another test, not silently.
- **Expected**: the docs test is at least as strong as the old count assertion for a lost binding.
- **Actual**: it is strictly stronger for docs drift (exact set equality, both directions, instead of a count) but weaker for total binding removal in that one assertion. Net improvement, one narrow blind spot.

### F-RR-003 - `Ctrl+Shift+N` is also New, but only `Ctrl+N` is documented
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `windows/crates/kern-shell/src/app.rs:4401`: `Key::Char('n' | 'N') => Some(ShellAction::New)` has no shift guard; `shell_shortcut` only rejects Alt (`app.rs:4397`).
  - `windows/crates/kern-shell/src/win32.rs` passes the Shift modifier through for `VK_N`, and `tests/docs.rs::ctrl_events` includes `CTRL_SHIFT`.
  - Neighbouring arms distinguish Shift (`Ctrl+Shift+S` = Save As, `Ctrl+Shift+O` = Outline, `Ctrl+Shift+P` = command palette).
- **Expected**: either `Ctrl+Shift+N` is distinguished (ignored or a different action) or documented.
- **Actual**: silent alias for `Ctrl+N`. Harmless today (nothing else binds `Ctrl+Shift+N`), but inconsistent with the surrounding chords and invisible to the docs test, which only requires one documented chord per action.

### F-RR-004 - The close-prompt message literal is duplicated between `confirm_close` and the `Effect::ConfirmClose` arm
- **Severity**: S4
- **Confidence**: High
- **Evidence**: `windows/crates/kern-shell/src/win32.rs:964-970` (`Effect::ConfirmClose`) calls `confirm_unsaved(hwnd, "This document has unsaved changes.\n\nSave before closing?")`, while `confirm_close` (`win32.rs:1083-1091`) passes the same literal for the `WM_CLOSE` path.
- **Expected**: one constant or `confirm_close(hwnd)` reused, so the `WM_CLOSE` and `Effect::ConfirmClose` prompts cannot drift.
- **Actual**: two copies of the same string.

No runtime regression was found: no previous test was weakened or removed (the one replaced
assertion is covered above), no golden changed, and the Close prompt still follows the same state
machine.

## Close prompt behavior after `CloseChoice` -> `ConfirmChoice`

- The pending flag became `after_save: Option<AfterSave>` (`AfterSave::{Close, New}`) instead of
  `close_after_save: bool`; for Close it is set, taken and cleared at exactly the same points
  (`Saved`, `SaveFailed`, `SaveAsPath(None)`, `load_path`).
- `Saved` still re-checks dirty before acting: edits during the write re-prompt with
  `Effect::ConfirmClose` instead of closing over them (`app.rs:1784-1798`).
- `CloseConfirmed(Discard)` now also clears `after_save`; the old code left `close_after_save` set.
  This is behaviorally inert: `Effect::Close` destroys the window, and no test or path observes a
  later `Saved` after a Discard. All other answers map 1:1.
- The host path is unchanged: `WM_CLOSE` still calls `confirm_close` (now delegating to
  `confirm_unsaved` with the identical message), Save still dispatches `Event::Save` and vetoes
  shutdown while dirty, Discard returns 1, Cancel returns 0.
- Evidence: all existing Close tests (`file_lifecycle.rs`, `repro.rs::f_ar_004_*`,
  `randomized.rs` event soup, `commands.rs::quit_from_the_palette_*`) are unchanged apart from the
  rename and pass; `new_document.rs::seeded_lifecycle_events_match_the_reference_model` models Close
  and New independently and agrees with the app over 6 x 150 seeded events.

## Comparison table

| Check | Baseline (KU-win-037, `5bfcb62`) | Current (KU-win-038, `8c9248f`) | Result |
|---|---|---|---|
| Full suite (`cargo test --workspace --no-fail-fast`) | 1,173 passed, 0 failed (037 reconciliation) | 1,185 passed, 0 failed, 4 ignored (golden regeneration tests), 79 test binaries, exit 0 | pass (+12 new tests) |
| Known flake `kern-bench cli_contract` | documented flake under load | did not occur in this run | pass |
| Test functions removed | - | none: `commands` 12→12, `docs` 9→9, `file_lifecycle` 20→20, `randomized` 3→3, `repro` 8→8, `new_document` +12 | pass (no test dropped) |
| Removed assertion lines in tests | - | only the docs count assertion, replaced by set equality (see F-RR-002) | pass (stronger overall) |
| Docs test strength (`DOCS_PENDING` derived) | hardcoded `checked.len() == 12` | `checked == bound` (set equality) with a guarded, empty pending list; pending entries must be real bindings and must stay undocumented | pass-with-caveat (F-RR-002) |
| Close prompt behavior | `close_after_save: bool` | `after_save: Option<AfterSave>`; same transitions, all Close tests pass, seeded model agrees | pass |
| `windows/Cargo.toml` / `Cargo.lock` | unchanged since `0002600` | unchanged (not in the commit, clean tree) | pass |
| GNU target `cargo check --workspace --target x86_64-pc-windows-gnu` | passes (windres warning) | exit 0, same pre-existing windres warning | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | exit 0 (host and GNU target) | pass |
| `cargo fmt --all -- --check` | clean | exit 0 | pass |
| Scope | kern-shell + docs + `.swarm` | kern-shell src/tests, `windows/USAGE.md` (orchestrator), `.swarm/program.md`, `.swarm/units/KU-win-038/*`, `wiki/log.md` (OKF event log); no other file | pass (docs content issue: F-RR-001) |

## Verdict

**pass-with-findings**

All regression gates pass: the full suite (1,185 passed, 0 failed), the GNU-target check, clippy on
both targets, fmt, and unchanged Cargo manifests. The Close prompt behavior is preserved and the
previous test assertions are intact. One S3 finding (F-RR-001: `USAGE.md` both documents and denies
the New command) should be fixed in the docs follow-up, and three S4 observations (F-RR-002 docs-test
blind spot, F-RR-003 undocumented `Ctrl+Shift+N` alias, F-RR-004 duplicated prompt literal) are
non-blocking.
