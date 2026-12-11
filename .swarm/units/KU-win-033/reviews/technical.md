# KU-win-033 technical review: command palette

Reviewer role: technical reviewer (read-only) · Date: 2026-12-12
Repository: `~/Projects/kern` (KU-win-033 changes uncommitted on top of `52afe65`,
the KU-win-032 commit)

Reviewed: `windows/crates/kern-shell/src/{commands,app,overlay,outline,settings_sheet,win32,lib}.rs`,
the new `windows/crates/kern-shell/tests/commands.rs`, the brief/plan/build report, the unit's
`refinement/ideas.md`, and the KU-win-032 technical review for expected depth. Severity is the
impact if the finding is real (Critical/High/Medium/Low); confidence is how sure I am it is real
(High/Medium/Low).

**Summary: no correctness defect in the palette.** Eight low-severity findings: one reproduced
filter/ranking surprise where typing a displayed chord selects another command (F-TR-001), two
availability predicates that hide or show a command for the wrong reason (F-TR-002/003), one
dispatch arm the suite cannot observe (F-TR-004), two extensibility items the third page makes
concrete (F-TR-005/007), one consolidated documentation-drift item (F-TR-006) and one registry
invariant the report overstates (F-TR-008). The registry-as-data design is right, dispatch really
reuses the shortcut entry points, and every gate I re-ran passes.

## Verification I ran (not taken from the report)

All in `windows/` unless noted:

| Check | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (only the pre-existing `windres` warning) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -p kern-shell --test commands` | 10 passed |
| `cargo test -p kern-shell --lib commands` | 5 passed |
| `cargo test --workspace --no-fail-fast` | **68 targets: 1040 passed, 0 failed, 4 ignored** (my own full run; the 4 ignores are the golden regenerators). The `kern-bench` timing flake and the pid-dependent quick-open test both passed this time. |

The last row is my own full run, and it matches `build/report.md:97-98` exactly; no failure
had to be excused.

I also built a read-only probe under `.swarm/scratch/KU-win-033/probe/` (a path-dependency crate
with its own target dir, no repository file touched) that drives the real `COMMANDS`/`ListOverlay`
and the real `App`; its output is quoted in F-TR-001/002/003.

Scope note: `git status` shows `windows/crates/kern-shell/src/{app,gdi,lib,overlay,paint}.rs`
modified, `src/commands.rs` and `tests/commands.rs` added, plus `.swarm/program.md` (the
orchestrator recording the unit) and the unit's own `.swarm/units/KU-win-033/`. `windows/.swarm/`
is older-unit scratch. No `Cargo.toml`/`Cargo.lock` change, as the report says.

## Findings

### F-TR-001 - Typing a displayed chord can select a different command

- **Severity**: Low · **Confidence**: High
- **Evidence**: `commands.rs:146-218` puts the chord in `detail`; `overlay.rs:84-90` makes the
  haystack `"label detail"`; `overlay.rs:320-339` ranks by (first matched char, label length,
  label, id). `tests/commands.rs:195-199` only asserts that `"ctrl+o"` *contains* `Open file`,
  never which row is selected. Probe (`kern_shell::commands::rows` + `ListOverlay`, clean
  document, palette open):
  `"ctrl+s" -> ["Outline", "Save as"] selected=Some("Outline")`,
  `"esc" -> ["Settings", "Save as", "Close picker"] selected=Some("Settings")`,
  and after one Down, `"ctrl+o" -> selected=Some("Outline")`.
- **Expected**: typing the chord a row displays selects that row (the detail exists to be
  matched, per AC-3).
- **Actual**: a greedy subsequence over the combined haystack matches `Outline` for `"ctrl+s"`
  (the label supplies `o…l`, the `Ctrl+Shift+O` detail supplies `c`,`t`,`r`,`+`,`s`) and
  `Settings` for `"esc"` (the label supplies `e`,`s`, the `Ctrl+,` detail the `c`); the ranking
  key (match start, then label length, then label) then puts the unrelated row first. On a
  clean document the previously selected row usually no longer matches, so the top-ranked row
  wins: Enter runs `Outline` instead of `Save as`. The seeded driver cannot catch this: it
  takes `selected_before` from the app (`tests/commands.rs:610-621`) instead of predicting the
  selection.
- **Fix**: in the palette ordering, rank rows whose match lies entirely in the label before
  rows that only complete in the detail (or add an exact-detail boost). Add a table-driven test:
  for every command with a `detail`, `set_query(detail)` and assert `selected_item().id ==
  action.id()`; the existing `shortcut_details_agree_with_the_key_table` is the natural place.

### F-TR-002 - `Save` is hidden on a clean document even where it is not a no-op

- **Severity**: Low · **Confidence**: High
- **Evidence**: `commands.rs:153-160` (`when: has_document && is_dirty`, comment "A clean
  document is already on disk"); `app.rs:2720-2725` (`save` pushes `Effect::SaveAsDialog` when
  there is no path). Probe: `clean untitled: Save listed = false, Save as listed = true` and
  `clean untitled: Ctrl+S -> [SaveAsDialog]`.
- **Expected**: the predicate's stated reason holds, or `Save` stays listed like its shortcut.
  An untitled document is *not* on disk, and its `Save` is a real action (ask for a path).
- **Actual**: the palette hides `Save` while Ctrl+S under the same overlay does something;
  `Save as` happens to cover the untitled case today, so this is a rationale/consistency
  defect, not a lost capability.
- **Fix**: list `Save` unconditionally (VS Code keeps it enabled), or gate on
  `is_dirty || !has_path` after adding `has_path` to `CommandContext`. Answers the report's
  open question 1: keep it listed.

### F-TR-003 - `Clear recent files` is listed when there is nothing to clear, and does nothing

- **Severity**: Low · **Confidence**: High
- **Evidence**: `commands.rs:197-204` (the predicate only checks `read_only_config`);
  `app.rs:3171-3174` (`clear_recents` returns early when the list is empty);
  `tests/commands.rs:225-231` lists it with `Config::default()` (no recents). Probe:
  `no recents: Clear recent files listed = true`, `no recents: running it -> [Repaint],
  recents = []` versus `one recent: running it -> [SaveConfig(...), Repaint, Repaint]`.
- **Expected**: the same "nothing to do, don't offer it" principle the `Save` predicate applies.
- **Actual**: a command that is a silent no-op while its neighbour is hidden for exactly that
  reason; the `[Repaint]` is the accept's, not the command's.
- **Fix**: add `has_recents` to `CommandContext` and gate on
  `!read_only_config && has_recents`; test both values in the registry unit test and the
  read-only case through the app.

### F-TR-004 - `Close picker`'s dispatch arm cannot be observed by the test that claims it

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:3141-3154` (`ListOverlay::accept` closes the page, then
  `run_command`); `app.rs:3042` (`ClosePicker -> overlay_cancel`, which is a no-op on a closed
  overlay); `tests/commands.rs:330` (`assert!(!app.picker_open())`).
- **Expected**: the test distinguishes "the arm ran" from "the arm is wrong".
- **Actual**: the assertion holds for any arm (or an empty arm), because accepting already
  closed the overlay. `ClosePicker` is the one action whose dispatch is untested in practice.
- **Fix**: add an app-level unit test that opens an overlay and calls `run_command` directly
  (a `#[cfg(test)]` module in `app.rs`, or a test-only accessor), asserting the overlay closed
  and `Effect::Repaint` was emitted. Alternatively accept the row only from a future menu
  dispatch and document that the palette path is a no-op. `refinement/ideas.md` §1.9 already
  notes the no-op; the test gap is the new part.

### F-TR-005 - Three near-identical page accessors over a private `PickerKind`

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:1130-1151`: `quick_open`, `outline` and `command_palette` are each
  `(kind == X && overlay.is_open()).then_some(&overlay)`; `PickerKind` stays private
  (`app.rs:704-712`). The KU-win-032 review raised this as open question 7 before the third
  page landed.
- **Expected**: one page-aware accessor (or a public page enum) so hosts and tests name the
  page instead of growing a fourth method per page.
- **Actual**: three copies; a fourth picker is a fourth method and a fourth `PickerKind` arm
  in every match (`empty_message`, `footer`, `accept_action`, plus the three accessors).
- **Fix**: `pub enum PickerPage { Files, Outline, Commands }` (or keep it private and expose
  `pub fn picker(&self) -> Option<(PickerPage, &ListOverlay)>`), with the page-specific
  accessors as one-line wrappers if their call sites are worth keeping.

### F-TR-006 - Documentation still describes a two-page overlay in four places

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:266-268` (`OverlayAccept`: "open the file (quick open) or jump to the
  heading (outline)" - no palette); `app.rs:1098-1106` (`picker_open` names only `quick_open`
  and `outline` as the per-page accessors); `app.rs:1124-1133` (`quick_open` says it is `None`
  "while the outline is the open page" - also the palette); `commands.rs:5-6` ("`command_for`
  is the reverse lookup ... the dispatch and the tests use" - `run_command` matches `Action`
  directly and never calls it).
- **Expected**: prose that matches the three-page `Picker`.
- **Actual**: stale two-page wording (the module header and `paint`/`gdi`/`overlay` docs *were*
  updated, so this is an oversight, not policy).
- **Fix**: update the four sentences; mention the palette in `picker_open`/`quick_open`.

### F-TR-007 - `Action` and `ShellAction` are two vocabularies bridged only by a test and repeated effect pushes

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:3786-3838` (`ShellAction`, `shell_shortcut`); the shortcut handlers each
  re-match it (`app.rs:1777-1796`, `1808-1847`, `2880-2900`, `3195-3240`) and push
  `OpenDialog`/`SaveAsDialog` literally; `run_command` (`app.rs:3031-3045`) repeats the same
  effects for its overlapping actions. `commands.rs:127-139` stores the chord as a display
  string; `tests/commands.rs:138-180` is the only link between the two tables.
- **Expected**: one dispatch for both surfaces, so a shortcut and its palette row cannot drift,
  and one source for the chord label (a keybinding editor or menu accelerators will need it).
- **Actual**: five parallel matches and a hand-written chord string; the test proves the
  *chord* maps to a `ShellAction`, not that the shortcut handler and `run_command` produce the
  same result.
- **Fix**: `fn run_shell_action(&mut self, action: ShellAction, effects: &mut Vec<Effect>)` used
  by every key handler, with `run_command` delegating the overlapping actions to it (or an
  `Action::from_shell(ShellAction)`/`ShellAction::label()` pair). `refinement/ideas.md` §1.3
  proposes the label half.

### F-TR-008 - `Action::ALL` duplicates `COMMANDS`' order with no test, and the report overstates the compile-time guarantee

- **Severity**: Low · **Confidence**: High
- **Evidence**: `commands.rs:64-82` (`ALL`, documented "in COMMANDS order") and
  `commands.rs:141-146` (`COMMANDS`) are separate ordered lists; the registry tests
  (`commands.rs:300-318`) check membership and length but never that the orders agree.
  `report.md:36-39` says the array length is "part of the type" and "a new variant cannot ship
  without an id, a command and a dispatch arm".
- **Expected**: the documented order invariant is pinned, and the guarantee is stated at its
  true strength.
- **Actual**: a new enum variant fails `id()` (exhaustive match) and `run_command`, but adding
  it to `ALL` and `COMMANDS` is only test-enforced; a variant left out of `ALL` and `COMMANDS`
  together passes every test (the length check is 11 == 11) while `command_for` would panic.
  Reordering one list only is also undetected.
- **Fix**: add `assert_eq!(Action::ALL.as_slice(), &COMMANDS.iter().map(|c| c.action).collect::<Vec<_>>()[..])`
  to `every_action_has_exactly_one_command`, and soften the report sentence to "test-enforced".

## Strengths

- **The registry is pure data with a real exhaustive core.** `commands.rs` depends on no `App`,
  metrics or effects; `Action::id` is an exhaustive match, `run_command` is an exhaustive
  match, and the tests pin unique ids, exactly one command per action, both round trips
  (`id`/`from_id`, `command_for`) and filtering by every context field in order.
- **Dispatch genuinely reuses the shortcut entry points, and Quit is coherent.**
  `Save -> save`, `Find -> open_find`, `Replace -> toggle_replace`, the three `open_*`,
  `ClearRecents -> clear_recents`, `ClosePicker -> overlay_cancel` and `Quit -> request_close`
  are the same functions the key paths call, and `Event::Close` was refactored onto
  `request_close` (`app.rs:1553`, `3050-3057`) so `WM_CLOSE` and the palette cannot diverge.
  `Event::Quit` remains the explicit discard API (no production caller), which the report
  documents - prompting is the right default.
- **The third page fit the existing slot instead of adding one.** `PickerKind::Commands`
  reuses the overlay, filter, paint plan, page switching and modal routing; no GDI change; the
  footer and empty messages are kind-owned; the context is computed after the page opens so
  `Close picker` is listable. `win32.rs` needed no change because `modal_open`/
  `keyboard_modal_open` now cover every page (the KU-win-032 F-TR-005 hazard is already
  addressed in the committed `win32.rs`).
- **Accept is typed at the boundary.** `AcceptAction` (`app.rs:761-786`) is the F-TR-004 fix
  from KU-win-032 done for all three pages, and `Action::from_id(...).expect(...)` asserts the
  command-id invariant instead of silently doing nothing.
- **The shortcut change is minimal and documented.** The Shift arm precedes plain Ctrl+P
  (`app.rs:3833-3834`), the Alt rule is unchanged, the module docs and `ShellAction::Commands`
  cover the chord, and the test pins Ctrl+P vs Ctrl+Shift+P plus the character case.
- **Tests are broad for the size.** The detail-chord parsing test ties display to
  `shell_shortcut`; the every-action dispatch test runs each row through the real palette;
  the quit prompt test covers dirty -> `ConfirmClose` -> discard; the stacking test exercises
  sheet > palette > find with page switches; the seeded driver (10 x 120 events,
  `SplitMix64(0x5EED_0033)`) has an independent query model, a layer model, row-id totality,
  paint-plan agreement and a no-document-edit invariant.
- **Honest report.** The headless/Windows split, the snapshot limitation, the constant
  `has_document`, the `ClosePicker` invariant and the hand-written chord strings are all
  disclosed rather than papered over; the open questions are the right ones.
- **Previous review findings carried forward:** `open_picker` is one path (KU-win-032
  F-TR-003), `AcceptAction` is typed (F-TR-004), win32 uses `modal_open` (F-TR-005),
  `set_items` is tested (F-TR-006) and the picker docs were generalized (F-TR-007).

## Open questions (not findings against this unit)

1. **`Save` on a clean document** (F-TR-002): list it; VS Code does and the untitled shortcut is
   not a no-op.
2. **Quit semantics**: the prompt is right. Keep `Event::Quit` as the host's post-confirmation
   discard and do not expose it to the palette.
3. **Live rebuild**: `refinement/ideas.md` §1.2 is right that `is_dirty` is the only context
   input that can change while the page is open (a save under the overlay). Reconcile it after
   dispatch (`rebuild_commands` already exists) rather than rebuilding per keystroke.
4. **`has_document` constant**: fine until tabs/multi-document; do not grow the context further
   on speculation.
5. **Mouse rows**: shared work with quick open and the outline; defer as the refinement says.
6. **Missing commands**: `Copy`/`Cut`/`Paste` exist as `ShellAction` but have no `Action`, and
   there is no `Event::New` for a "New document" row. Decide when `Event::New` lands; add the
   clipboard trio only if the palette should mirror every shortcut.
7. **Menu seam**: a native menu will need `Event::RunCommand(Action)` (a public event over the
   private `run_command`); per `refinement/ideas.md` §1.8 it is right not to add dead API now.
8. **OKF/wiki**: `wiki/windows-rewrite.md` stops at KU-win-032; the AGENTS.md "ship = update"
   contract applies when this unit is accepted (the unit's OWN scope excludes `wiki/`, so it is
   an orchestrator step, not a builder defect).

## Verdict

**Accept.** Every acceptance item is implemented, and the suite covers them except the one
dispatch arm in F-TR-004. I independently reproduced the release build, host and GNU clippy,
the GNU check, fmt, the full 68-target workspace suite (1040 passed, 0 failed, 4 ignored) and
the focused palette suites (15 tests). All eight findings are Low: F-TR-001 is the one worth
fixing first (a chord query can select the wrong row, and the current test only checks
containment), F-TR-002/003 align two predicates with their neighbours, F-TR-004 closes the one
unobservable dispatch arm, F-TR-005/007 are the extensibility cleanups the third page made
concrete, F-TR-006 is prose and F-TR-008 is one assertion plus one report sentence. None blocks
the unit.
