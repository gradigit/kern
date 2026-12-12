# KU-win-038 technical review

Role: technical reviewer (subagent), independent of the builder.
Tree: `8c9248f` ("Add New document with unsaved-changes prompt (KU-win-038)").
Read: `windows/crates/kern-shell/src/{app,commands,win32,lib}.rs`,
`windows/crates/kern-shell/tests/{new_document,commands,docs}.rs`, `windows/USAGE.md`,
and the unit's `brief.md`, `plan.md`, `build/report.md`, `reconciliation.md`.

Verified in this session (all from `windows/` unless noted):

- `cargo build --release` - pass.
- `cargo test --workspace --no-fail-fast` - 1,185 passed, 0 failed, 4 ignored.
- `cargo clippy --workspace --all-targets -- -D warnings` - pass.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` - pass
  (the pre-existing `windres` environment warning only).
- `cargo check --workspace --target x86_64-pc-windows-gnu` - pass.
- `cargo fmt --all -- --check` - pass.

Severity legend: S1 blocker · S2 major · S3 moderate · S4 minor/nit.

## Findings

### F-TR-001 - `USAGE.md` both documents `Ctrl+N` and denies that a New command exists
- **Severity**: S3
- **Confidence**: High
- **Evidence**:
  - `windows/USAGE.md:23`: `| Ctrl+N | New document (prompts to save or discard unsaved edits) |` (added in `8c9248f`).
  - `windows/USAGE.md:154`, same file, "Known limitations": `No "new document" command: the app starts untitled and opening replaces it.` (pre-existing; it was line 153 before the row was inserted).
  - `windows/BRING-UP.md:326` has the same stale sentence.
  - The docs guard cannot see it: `windows/crates/kern-shell/tests/docs.rs:418-427` (`SHIPPED_CAPABILITIES`) lists overlay mouse and panic reporting only, and `bring_up_limitations_do_not_contradict_shipped_capabilities` reads `BRING-UP.md` only - never USAGE's limitation list.
- **Expected**: adding the `Ctrl+N` row removes or rewrites the limitation that denies the command, so one shipped document does not promise and deny the same feature.
- **Actual**: USAGE promises New in the shortcut table and denies it twelve sections later; nothing in the test suite catches the contradiction.
- **Fix**: delete the USAGE bullet (and the BRING-UP one in the docs errand), and add `"new document"` to the `SHIPPED_CAPABILITIES` guard so the stale text cannot come back. If BRING-UP must stay out of scope, at least remove the USAGE bullet, which is already in the commit.

### F-TR-002 - The unit record says "no file outside OWN scope" and marks AC-5 complete, but `USAGE.md` was changed
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `.swarm/units/KU-win-038/brief.md:13-15`: OWN is `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-038/build/**`; DENY "everything else".
  - `.swarm/units/KU-win-038/build/report.md:29`: "No file outside the unit's OWN scope was changed."
  - `8c9248f` changes `windows/USAGE.md` (one row), outside that OWN list.
  - `.swarm/units/KU-win-038/reconciliation.md:9`: AC-5 is marked `complete` while the evidence cell itself says "orchestrator additionally updated USAGE.md and the docs test".
- **Expected**: a scope exception is recorded as an exception (waived by the orchestrator, or the brief amended), and the report's scope claim matches the commit.
- **Actual**: AC-5 reads complete although its own evidence contradicts the DENY list, and the build report still claims no out-of-scope change. The reconciliation discloses the edit, so this is an accounting inconsistency, not a hidden change.
- **Fix**: mark AC-5 `waived (orchestrator edit to USAGE.md)` or amend the brief, and correct `report.md:29` (or note it is superseded by the reconciliation).

### F-TR-003 - The rewritten docs row test derives both sides from `shell_shortcut`, so a lost binding passes
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `windows/crates/kern-shell/tests/docs.rs:252-268` (`ctrl_bindings`) is built from `shell_shortcut`.
  - `windows/crates/kern-shell/tests/docs.rs:365-391`: `checked` is filled only for USAGE table rows where `shell_shortcut(event)` is `Some`, `bound` comes from `ctrl_bindings`, and the final assertion is `assert_eq!(checked, bound)`.
  - Before `8c9248f` the assertion was `assert_eq!(checked.len(), 12, ...)` (`git show 8c9248f^:windows/crates/kern-shell/tests/docs.rs`): losing a binding from `shell_shortcut` left `checked` short and failed.
- **Expected**: the docs test is at least as strong as the old count for a binding removed entirely from the code.
- **Actual**: if `shell_shortcut` loses a binding, both sets shrink together and the assertion still passes. The derivation from `DOCS_PENDING` is otherwise sound: `is_pending_binding` fails safe (a pending entry that names no real binding is caught by `docs.rs:286-292`, and a pending command that becomes documented is caught by `docs.rs:307-315`).
- **Fix**: keep a fixed expected action count (or `Action::ALL`/`ShellAction` coverage) alongside the set equality, or add `Ctrl+N` to the hardcoded `PRIMARY` list (see F-TR-008) so total removal still fails somewhere.

### F-TR-004 - `Ctrl+Shift+N` silently aliases New
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `windows/crates/kern-shell/src/app.rs:4401`: `Key::Char('n' | 'N') => Some(ShellAction::New)` has no shift guard; `shell_shortcut` only rejects Alt (`app.rs:4397`).
  - Neighbouring arms distinguish Shift: `Ctrl+Shift+S` is Save As, `Ctrl+Shift+O` the outline, `Ctrl+Shift+P` the palette (`app.rs:4402-4412`).
  - `windows/crates/kern-shell/tests/docs.rs:243-247` exercises `CTRL_SHIFT` for every letter, so the alias is a real reachable binding, but `bound` only needs one documented chord per action.
- **Expected**: either `Ctrl+Shift+N` is ignored (or given its own meaning), or it is documented as a second New chord.
- **Actual**: it runs New, invisible to the docs and to the shortcut table. Harmless today (nothing else claims the chord) but inconsistent with every neighbouring chord.
- **Fix**: add a `if key.modifiers.shift { return None; }`-style guard, or handle `'n' | 'N' if key.modifiers.shift` explicitly, and pin the choice in `tests/commands.rs::shortcut_details_agree_with_the_key_table`.

### F-TR-005 - Three rows of the documented reset table have no test
- **Severity**: S4
- **Confidence**: Medium
- **Evidence**:
  - `build/report.md:71` claims encoding, line endings and kept original bytes reset to defaults; `app.rs:3482` does `self.file_meta = FileMeta::default()`, but `assert_fresh` (`tests/new_document.rs:36-46`) never checks `file_meta()`, and no test opens a CRLF/Latin-1 file and then presses New.
  - `build/report.md:72` claims a pending save and queued Save As are dropped (`app.rs:3481`), and `build/report.md:150-152` (limitation 3) documents that New during an in-flight write drops its confirmation - no test asserts either; the seeded test only reaches it probabilistically.
  - `build/report.md:75` claims the settings sheet is unchanged; there is no test that New under an open sheet keeps it open (only the find bar and palette are checked, `tests/new_document.rs:191-209`).
- **Expected**: every reset-table row is either asserted or explicitly marked as untested in the report.
- **Actual**: the rows read as verified behavior; two of them are only true by construction.
- **Fix**: add a test opening a CRLF + Latin-1 fixture, pressing New and asserting `FileMeta` is UTF-8/LF (and that a save writes LF); add a test with a pending save, then New, then `Saved`, asserting nothing changes; add a test that New under the settings sheet keeps the sheet.

### F-TR-006 - The seeded reference model shares the app's answer enum and never checks save payloads
- **Severity**: S4
- **Confidence**: Medium
- **Evidence**:
  - `windows/crates/kern-shell/tests/new_document.rs:370-376` (`Model`) is driven by the app's own `ConfirmChoice` (imported at line 14, used at line 477), not an independent enum.
  - The event generator (`new_document.rs:562-587`) never produces `Event::Open`/`OpenDiscarding`, so the "open replaces the document and clears the pending action" path is not exercised against the model.
  - Assertions (`new_document.rs:628-666`) cover text, path, dirty, title and the prompt/close effects only. `Effect::Save` is counted (`new_document.rs:621-626`) but its `path` and `contents` are never compared with the model's `PendingWrite`.
- **Expected**: the oracle independently checks the bytes and target of every write and the full lifecycle, not just the post-event document state.
- **Actual**: a save that wrote the right text to the wrong path (or the wrong bytes to the right path) would still pass this test; only file_lifecycle's targeted tests would catch it. The model is otherwise genuinely independent (it re-implements the save point, pending write, queued path and after-action rules) and its coverage counters (`new_document.rs:669-673`) pin prompts/resets/writes.
- **Fix**: assert each `Effect::Save` against `PendingWrite { target, written }`; add `Event::OpenPath(Some(scratch))` to the generator; count in-flight-write drops and queued-save-as occurrences.

### F-TR-007 - The close-prompt question is duplicated between two Win32 paths
- **Severity**: S4
- **Confidence**: High
- **Evidence**: `windows/crates/kern-shell/src/win32.rs:964-970` (the `Effect::ConfirmClose` arm) passes `"This document has unsaved changes.\n\nSave before closing?"` to `confirm_unsaved`, while `confirm_close` (`win32.rs:1083-1091`) passes the identical literal for `WM_QUERYENDSESSION`.
- **Expected**: one source for the prompt text so the `WM_CLOSE`/`Effect::ConfirmClose`/session-end boxes cannot drift.
- **Actual**: two copies; the new `Effect::ConfirmNew` arm adds a third question next to them.
- **Fix**: have the `Effect::ConfirmClose` arm call `confirm_close(hwnd)` (it exists and is already used by `WM_QUERYENDSESSION`), or hoist the strings to constants.

### F-TR-008 - `usage_documents_every_primary_shortcut` omits `Ctrl+N`
- **Severity**: S4
- **Confidence**: High
- **Evidence**: `windows/crates/kern-shell/tests/docs.rs:201-216` lists `Ctrl+O`, `Ctrl+S`, `Ctrl+Shift+S` and the other primary file/edit chords but not `Ctrl+N`, although New is now a primary file command documented at `USAGE.md:23`.
- **Expected**: the primary list names every primary chord, so a dropped `Ctrl+N` row fails this test too.
- **Actual**: `Ctrl+N` is only covered indirectly by `every_ctrl_binding_has_a_documented_chord`; the list is incomplete and the comment ("The primary file, edit, navigation and clipboard chords") no longer matches it.
- **Fix**: add `"Ctrl+N"` to `PRIMARY` (this also compensates F-TR-003).

## Strengths

- **The prompt slot is the right generalization.** `AfterSave::{Close, New}` (`app.rs:481-486`) replaces the `close_after_save: bool` with one pending-action slot, `ConfirmChoice` is one answer vocabulary for both prompts (`app.rs:459-466`), and the old `CloseChoice` name is gone from the whole Windows tree. The machine has no impossible reachable state: `after_save = Some` with no pending write only occurs while a Save As dialog is outstanding, and every exit (`Saved`, `SaveFailed`, `SaveAsPath(None)`, opening a document) clears or consumes it.
- **Re-entrancy rules are preserved.** `Effect::ConfirmNew` runs the message box outside any host borrow and dispatches the answer afterwards (`win32.rs:851-857`, `964-977`), exactly like the close prompt; `apply_effects` re-checks `IsWindow` between effects; edits during a prompt save re-prompt instead of being discarded (`app.rs:1784-1798`).
- **The reset is complete and ordering-correct.** `new_document` (`app.rs:3456-3490`) installs a fresh `EditorState` (new `History`, collapsed selection, caret 0, scroll 0, no composition) rather than clearing the old one, then resets file identity, save point, pending write, error and drag anchor; it mirrors `open_decoded` (`app.rs:1083-1125`) and correctly leaves app-level state (config, palette, settings sheet, recents) alone. `find = None` before the height is consumed is consistent because the new state is built at full viewport height.
- **Recents policy is explicit and tested.** New never records an Untitled entry or emits `SaveConfig` (`tests/new_document.rs:317-332`), and save-then-New records only the saved file, which is the save's behavior.
- **API is consistent and extensible.** `Event::New`/`NewConfirmed`, `Effect::ConfirmNew`, `ShellAction::New` and `Action::New` mirror their Close counterparts; the palette row is always available with a defensible predicate (`commands.rs:158-166`); `run_command` delegates to `run_shell_action` so the row and chord cannot drift (`app.rs:3409-3424`).
- **Win32 wiring is minimal and type-checked.** `VK_N` follows the existing letter pattern (`win32.rs:1372`), the confirm box reuses `confirm_unsaved`, and the report is honest that this has never run on Windows (`build/report.md:77-89`).
- **The new tests are meaningful.** 12 tests cover dispatch equivalence, reset observables, all three answers, save success/failure/untitled, edits during the write, undo isolation, recents and a seeded model - and the seeded model agrees with the app over 6 x 150 events with coverage counters. The commands test keeps an independent id->action table instead of asking the registry to validate itself.

## Verdict

**PASS WITH FINDINGS** - no S1/S2 issue. The state machine, reset semantics and API are sound, and all gates reproduce (release build, 1,185 tests, clippy host + GNU, fmt, GNU check).

The one S3 is documentation: `USAGE.md` was edited to add the `Ctrl+N` row but still denies the command at line 154, and the docs guard has no New entry to catch it. The remaining S4s are test-strength and record-keeping nits: the docs set-equality test's narrow blind spot, the undocumented `Ctrl+Shift+N` alias, three unasserted reset-table rows, the seeded oracle sharing the answer enum and not checking save payloads, the duplicated close-prompt literal, and the missing `Ctrl+N` in the primary-shortcut list. None block accepting the implementation; F-TR-001 should be fixed in the docs follow-up before the unit is called done.
