# KU-win-033 adversarial review - command palette

- **Unit:** KU-win-033 - command palette (pure registry, exhaustive dispatch, Ctrl+Shift+P)
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-12
- **Scope reviewed:** `windows/crates/kern-shell/src/{commands,app,overlay,outline,settings_sheet,win32}.rs`, `windows/crates/kern-shell/tests/commands.rs`, `KU-win-033/{brief,plan,build/report}.md`
- **Severity:** S1 = blocking (wrong results, panic, data loss, security) · S2 = major · S3 = minor but worth fixing · S4 = nit / observation
- **Verdict:** **pass-with-findings** - I could not make a command fail to run, run twice, or run against the wrong target; the findings are one vacuous command dispatch and four S4 UX/test-quality observations.

## Findings

### F-AR-001 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:3141-3154` (`overlay_accept`), `:3031-3045` (`run_command`, the `ClosePicker` arm at `:3042`), `:3156-3162` (`overlay_cancel`); test at `windows/crates/kern-shell/tests/commands.rs:330`.

**Evidence:** `ListOverlay::accept` closes the overlay before returning the item (`overlay.rs:279-286`), then `run_command(Action::ClosePicker)` calls `overlay_cancel`, whose `cancel()` returns `false` on an already-closed overlay and emits nothing. Probe `close_picker_command_contributes_nothing_after_accept`: selecting `app.close-picker` produces exactly `[Effect::Repaint]` - the accept's repaint, not the command's. The shipped dispatch test only asserts `!app.picker_open()`, which the accept alone guarantees, so deleting the `ClosePicker` arm would keep that test green.

**Repro:** `.swarm/scratch/KU-win-033/probe/tests/probe.rs::close_picker_command_contributes_nothing_after_accept` (open palette, type `close`, Enter).

**Expected / actual:** expected a command whose dispatch is observable, or a row that is not offered where it cannot act; actual is a listed command that is a no-op from its only dispatch surface.

**Fix:** either keep the row only for non-palette dispatch (a menu can call it while a picker is open) and say so, or drop it from the palette's own rows; and make the test prove the dispatch instead of the accept (e.g. a test-visible dispatch seam on an overlay that is still open).

### F-AR-002 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/commands.rs:197-204` (`ClearRecents` predicate), `windows/crates/kern-shell/src/app.rs:3171-3183` (`clear_recents`).

**Evidence:** the predicate is only `!read_only_config`, so on a fresh profile with an empty recents list the row is listed; `clear_recents` returns at `:3172-3174` with no effect and no message when the list is empty. Probe `clear_recents_with_nothing_to_clear_is_a_silent_noop`: effects are exactly `[Effect::Repaint]`, no `SaveConfig`, no status message. With one recent file the same probe sees `SaveConfig` and an emptied list.

**Repro:** fresh app, Ctrl+Shift+P, type `clear`, Enter.

**Expected / actual:** expected no row when there is nothing to clear, or some feedback; actual silently nothing. Harmless, but it is a listed command that cannot do anything.

**Fix:** add `has_recents` to `CommandContext` and gate the row on it (the app already knows `config.recent_files`), or accept and document it.

### F-AR-003 - S4 - confidence: high (behavior), medium (that it is a defect)

**Where:** `windows/crates/kern-shell/src/commands.rs:173-178` (`Replace`), `windows/crates/kern-shell/src/app.rs:2312-2329` (`toggle_replace`).

**Evidence:** the command reuses Ctrl+H's entry point, which is a toggle. With the find bar already showing the replacement row, running the palette's "Replace" hides it. Probe `replace_command_hides_the_replacement_row_when_it_is_already_shown`.

**Repro:** Ctrl+H (replace visible), Ctrl+Shift+P, type `replace`, Enter -> `find.replace_visible() == false`.

**Expected / actual:** a command named "Replace" reads as "show the replacement row"; actual toggles it off. It does match the shortcut exactly, which is the documented dispatch model, so this is a semantic quirk rather than an implementation divergence.

**Fix:** dispatch the command to `open_find_with(true)` / `find_focus_with(true)` (show) and keep Ctrl+H as the toggle, or rename the command "Toggle replace".

### F-AR-004 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/commands.rs:484-593` (`Model`), `:595-660` (seeded driver); order claim at `windows/crates/kern-shell/src/commands.rs:65-82`.

**Evidence:** the model is fed `has_rows`/`selected` from the app and resolves the selected row through `Action::from_id` - the implementation's own table - and the only dispatched command it models is `Settings`. Its per-event assertions cover layer/query state and paint-plan agreement, never the filtered order or contents against an independent oracle. So a ranking regression, or a wrong dispatch for any action except `Settings`, would not be caught here (most of the latter is covered by the exhaustive dispatch test). Separately, the documented claim that `Action::ALL` is in `COMMANDS` order is not pinned by any shipped test; my probe `action_all_is_the_command_table_order` verifies it holds today.

**Repro:** swap the `Action::Find` and `Action::Replace` dispatch arms: the seeded driver still passes (and the Find assertion of the dispatch test would too - see F-AR-005).

**Expected / actual:** the report describes the driver as asserting "row-id -> action totality ... row selection"; actual is a solid model of the page/query state machine, narrower than that summary implies.

**Fix:** derive the expected selected action from a local table in the test instead of `Action::from_id`, model at least one more dispatched action (e.g. Find opens the strip), and assert `Action::ALL` against `COMMANDS`.

### F-AR-005 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/commands.rs:307-332` (the per-action assertions).

**Evidence:** `Action::Find => assert!(app.find().is_some())` would also pass if `Find` dispatched `toggle_replace` (which opens the bar with the replacement row). `Action::ClosePicker => assert!(!app.picker_open())` is satisfied by the accept alone (F-AR-001). Every other arm asserts something a wrong dispatch would break (`Save` -> `Effect::Save`, `SaveAs` -> dialog, `Replace` -> replace visible, page identity, `Settings` sheet, recents emptied + persisted, `Quit` close/confirm).

**Repro:** swap the `Find` and `Replace` dispatch arms: the `Replace` assertion fails, the `Find` one passes.

**Expected / actual:** expected every arm to pin its own action; two do not.

**Fix:** for `Find`, first ensure the replacement row is hidden and assert it stays hidden; for `ClosePicker`, assert an effect or layered state that the accept alone does not produce.

## What held up

I tried to break the registry, dispatch, shortcut routing, modal stacking and the palette state machine; everything below held:

- **Registry, exhaustively:** all 16 `CommandContext` combinations match the documented predicate table exactly (`Save` requires both `has_document` and `is_dirty`; `SaveAs/Find/Replace/Outline` require a document; `ClosePicker` exactly when a picker is open; `ClearRecents` exactly when the config is writable; `OpenFile/QuickOpen/Settings/Quit` always). No duplicates, `COMMANDS` order preserved, `command_for`/`Action::from_id` round-trip, empty context/list total (probe `availability_is_exact_under_every_context_combination`, `an_empty_command_list_is_total`).
- **Dispatch:** every action reaches its documented entry point; `Save` with no path asks for a path and never emits `Effect::Save`; `Quit` emits `ConfirmClose` exactly once when dirty and `Close` when clean - it never discards silently; `ClearRecents` persists when there is something to clear; accept closes the palette exactly once and never re-delivers the accepting key to the newly opened layer. Page switches keep the accept type: a palette row is never accepted as a file path and a quick-open row still opens its path after switching back (probes `save_with_no_path_asks_for_one`, `quit_from_the_palette_prompts_exactly_once`, `accept_uses_the_current_page_after_a_switch_to_the_palette`, `quick_open_accept_still_opens_a_path_after_a_switch_back`).
- **Shortcuts:** Ctrl+Shift+P is `Commands` and Ctrl+P stays `QuickOpen` for both `p` and `P`, the Shift arm is ordered before the plain one, and Alt is never a chord. No existing test pinned the old Ctrl+Shift+P fallthrough to quick open (grep of `windows/crates/kern-shell/tests`), and on all three pages the chord switches pages or toggles the current one as documented.
- **Modal stacking:** sheet > palette > find strip. Escape unwinds one layer per press (sheet, then palette; the find strip stays open and unfocused), overlay events under the sheet are dropped, the sheet swallows Ctrl+P / Ctrl+Shift+O / Ctrl+Shift+P, and no key reaches the editor while the palette owns the keyboard (probe `escape_unwinds_sheet_then_palette_then_leaves_find_open`, shipped `stacking_settles_sheet_over_palette_over_find`).
- **State and paint robustness:** reopen resets query and selection; the dedicated event refreshes an open palette without resetting the query; a huge unicode query, degenerate windows (NaN/inf/zero/tiny sizes), repeated movement, `usize::MAX` page steps and Enter on empty lists are all total - no panic and no out-of-range selection (probes `reopening_resets_the_query_and_the_selection`, `a_huge_unicode_query_does_not_panic_and_can_be_cleared`, `degenerate_windows_keep_the_palette_paint_total`).
- **Gates reproduced here:** full workspace `cargo test --workspace --no-fail-fast` green (no failing target this run), `cargo fmt --all -- --check` clean, `cargo clippy -p kern-shell --all-targets -- -D warnings` clean, `cargo check -p kern-shell --target x86_64-pc-windows-gnu` succeeds (the pre-existing `windres` warning only).

**Residual risk (not a finding):** the Win32/GDI side is type-checked only on this Linux host - the real-window Ctrl+Shift+P path and the GDI palette paint are reviewed by reading, not observed. The palette is a snapshot of availability while it stays open, `has_document` is constant `true` in this app, and the seeded driver's limits are documented above; all of these are recorded in `build/report.md`.

## Verdict

**pass-with-findings.** The registry is complete and exact under every context combination, every action dispatches to the entry point its shortcut uses, no command executes twice or against the wrong page, and the modal layering behaves as documented. The findings are S4: `Close picker` is a no-op from the palette (its test is satisfied by the accept), `Clear recent files` is offered when there is nothing to clear, `Replace` toggles an already-visible replacement row off, and two test-quality gaps (the seeded driver is not independent for filtering/dispatch; the `Find`/`ClosePicker` dispatch assertions are too weak).
