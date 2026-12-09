# KU-win-023 regression review

- **Unit:** KU-win-023 - IME composition + DPI metrics seam
- **Baseline:** HEAD `d21e627` ("Add replace and replace-all (KU-win-022)")
- **Reviewer:** regression reviewer (subagent)
- **Verdict:** **pass-with-findings** (2 x S4, no regression)

No repo file was modified for this review. Scratch evidence lives under
`.swarm/scratch/KU-win-023/` (`reviewer-test.log`, `ab-head/`, `ab-head-tests.txt`,
`ab-now-tests.txt`, `ab-head-vs-tests.txt`, `ab-now-vs-tests.txt`).

## Findings

### F-RR-001 - Find-focused composition branch can leave the composition (and its overlay) stale

- **Severity:** S4
- **Confidence:** high for the state/repaint behavior; low for how often a real IME reaches it
- **Evidence:**
  - `windows/crates/kern-shell/src/app.rs` `handle_composition`: while the find bar owns the
    keyboard, `CompositionEvent::Cancel` returns before `cancel_composition()`, and every other
    event calls `self.state.cancel_composition()` but **discards** the returned `EditOutcome`
    (no `note_outcome`, so no `Effect::Repaint`).
  - `open_find_with` (`app.rs`, `Event::FindOpen` path) only applies `SetViewportHeight`; it never
    clears a live composition. A composition can therefore survive the bar taking focus.
  - `windows/crates/kern-shell/src/win32.rs` `WM_CHAR`: the guard keys on
    `app.state().composition().is_some()`, so a surviving composition keeps swallowing
    character input, including text meant for the find fields.
- **Expected:** a composition that is live when the find bar takes focus is ended, and ending it
  (Cancel or the implicit cancel on Start/Update/Commit) requests a repaint because the painted
  overlay disappears.
- **Actual:** on `Cancel` the composition is not cleared at all; on the other events it is cleared
  but no repaint is requested. The overlay can stay on screen and `WM_CHAR` can stay swallowed
  until some later editor edit clears the composition.
- **Why it is not higher:** Windows-runtime only (the headless `App` path can demonstrate the state
  part but the input-swallowing only happens through `WM_CHAR`), requires an active IME
  composition exactly when Ctrl+F/Ctrl+H is pressed, and self-corrects on the next editor edit or
  composition message.

### F-RR-002 - Event-soup `ran_command` predicate over-claims composition events

- **Severity:** S4
- **Confidence:** high
- **Evidence:**
  - `windows/crates/kern-shell/tests/randomized.rs` (`seeded_event_soup_keeps_invariants_and_paint_plan`):
    `Event::Composition(_) => true` decides whether `last_edits` is replayed into the reference
    model.
  - `App::handle_composition` returns without running any command for `Cancel` while the find bar
    is focused (see F-RR-001), and `apply` is what clears `last_edits`. The previous command's
    trace therefore survives, and the model replay would apply it a second time.
  - `Event::DpiChanged` and unbound keys are correctly classified as "no command" in the same
    match; composition is treated as unconditional.
- **Expected:** replay only when a command actually ran, e.g.
  `Event::Composition(CompositionEvent::Cancel) => !app.find_focused()` (or classify after the
  fact).
- **Actual:** unconditional `true`. The three fixed seeds pass today, so this is a latent
  false-failure, not a current failure and not a product bug.

## Comparison table

| Check | Baseline (HEAD `d21e627`) | Current tree | Result |
|---|---|---|---|
| Test inventory, `kern-layout` | 81 tests in 8 binaries, all pass (re-run from a pristine `git archive HEAD` copy) | 84 = 81 + 3 new `metrics_seam`, all pass | pass - 0 removed/renamed |
| Test inventory, `kern-view` + `kern-shell` | 280 tests (132 + 148 per KU-win-022), all pass | 303 = 280 + 23 new (9 view composition, 6 view metrics, 8 shell composition), all pass | pass - 0 removed/renamed |
| Assertions weakened | - | none: every deleted test line in the diff is replaced by an equivalent or stronger one (adds `composition_changed`/`needs_repaint` asserts, extends the event soup) | pass |
| Full workspace suite (`--no-fail-fast`) | 653 at KU-win-022 | 679 run: 678 pass, 1 fail, 1 pre-existing ignored | pass, one known flake |
| Known flake | documented in `.swarm/program.md` | `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` failed on the variance gate (n=2 < 3 under load); passes alone (24.5 s) | reproduced, pre-existing |
| `cargo build --release` | - | exit 0 | pass |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | - | exit 0 | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | - | exit 0 | pass |
| `cargo clippy ... --target x86_64-pc-windows-gnu -- -D warnings` | - | exit 0 | pass |
| `cargo fmt --all -- --check` | - | exit 0 | pass |
| `windows/Cargo.lock` | - | unchanged (`git status`) | pass |
| `Cargo.toml` changes | - | one line: `Win32_UI_Input_Ime` added to the existing `windows-sys` features in `kern-shell/Cargo.toml` | pass, no dependency churn |
| Scope | - | modified: `.swarm/program.md` (orchestrator, allowed) + `windows/crates/{kern-view,kern-layout,kern-shell}/**`; untracked: `.swarm/units/KU-win-023/**` and new test files in those crates | pass |

## Method notes

- **Layout A/B.** The metrics change is gated on `LayoutEngine::metrics_dirty`, which only
  `set_metrics` sets, and on `SyncStats::metrics_changed`, which is taken from that flag; with
  metrics unchanged every branch is identical to HEAD. Empirically, HEAD was extracted with
  `git archive` into `.swarm/scratch/KU-win-023/ab-head` and the `kern-layout` suite was run there:
  the same 81 test names pass, and the current tree adds exactly the 3 new tests. A direct
  layout-output diff would have required adding code to the repo, which the review forbids.
- **View edit/undo/find behavior.** All pre-existing `kern-view` and `kern-shell` tests (commands,
  undo/redo, find, viewport, app, randomized) still exist by name and pass; the only test-file
  edits strengthen assertions or extend generators.
- **New-test counts match the build report exactly:** 3 layout + 9 view composition + 6 view
  metrics + 8 shell composition = 26, and 653 + 26 = 679.
- **Validated headlessly:** composition set/update/commit/cancel policy, overlay paint geometry,
  outcome flags, edit-clears-composition, selection replacement, seeded composition/edit/reveal/
  DPI model test, `LayoutEngine::set_metrics`, `EditorState::set_metrics`, `App` composition and
  DPI routing, find-strip resize.
- **Only GNU-target type-checked (never executed):** `WM_IME_*` handling, `ImmGetCompositionStringW`,
  `ImmSetCompositionWindow`, the `WM_CHAR` guard and `WM_DPICHANGED` (SetWindowPos + font
  recreation + GDI underline). Same limitation as the build report states.
