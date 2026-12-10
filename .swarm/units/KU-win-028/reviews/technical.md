# KU-win-028 technical review

Unit: KU-win-028 - Settings sheet + runtime switching
Role: technical reviewer (read-only; scratch under `.swarm/scratch/KU-win-028/`)
Date: 2026-12-11
Base: 7568171 (KU-win-027); the unit's changes are uncommitted in the working tree.

Scope reviewed: `windows/crates/kern-shell/src/{settings_sheet,app,paint,gdi,win32,config,theme,metrics,lib}.rs`,
`windows/crates/kern-shell/tests/settings_sheet.rs`, `tests/common/mod.rs`, the diff against 7568171, and
`.swarm/units/KU-win-028/{brief,plan,build/report}.md`. The KU-win-027 technical review was read for the
apply-path context it established.

## Verification performed

Environment: Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed.

| Check | Result |
|---|---|
| `cargo test -p kern-shell --test settings_sheet` | pass (15) |
| `cargo test -p kern-shell` | pass (all suites, 0 failed) |
| `cargo test --workspace --no-fail-fast` | pass, exit 0: **856 passed, 0 failed, 4 ignored across 60 suites** - the report's totals reproduce exactly |
| `cargo build --release` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | clean |

The only tracked change outside the unit's OWN scope is `.swarm/program.md` (the orchestrator's ledger).
`windows/.swarm/` is pre-existing untracked scratch from earlier units, not this unit's.

## Findings

### F-TR-001 - Ctrl+, may toggle twice: the WM_CHAR echo of a shortcut chord is not suppressed

- Severity: medium (if confirmed) - Confidence: low (unverifiable on this host; the Windows host has never been run)
- Evidence: `windows/crates/kern-shell/src/win32.rs:221-241` (WM_KEYDOWN dispatches Ctrl+, and returns 0),
  `win32.rs:242-276` (WM_CHAR unconditionally dispatches `Key::Char(ch)` with the live modifiers),
  `win32.rs:1089-1098` (`modifiers()` reads `GetKeyState`), `win32.rs:1201` (VK_OEM_COMMA translated for the
  keydown path), `src/app.rs:1162` (closed sheet opens on Ctrl+,), `app.rs:2108-2110` (open sheet closes on Ctrl+,).
- Expected: one physical Ctrl+, press produces exactly one Settings toggle.
- Actual: `TranslateMessage` runs before `DispatchMessage` and may post a `WM_CHAR ','` for the same press.
  If it does, the app sees Ctrl+, twice (Ctrl is still held at WM_CHAR time): the keydown opens the sheet and
  the char closes it, or the keydown closes and the char reopens it - Ctrl+, becomes a no-op. Ctrl+Space and
  Ctrl+Enter do produce WM_CHAR on Windows, so the risk is real; whether the layout yields `','` for
  Ctrl+comma can only be checked with a Windows run. Ctrl+F is immune only because its char is a control code.
- Fix: in WM_CHAR, ignore the character when exactly one of Ctrl/Alt is down (AltGr is both, and is text), or
  suppress WM_CHAR for keys already dispatched from WM_KEYDOWN. Add a Windows/manual check.

### F-TR-002 - A read-only config changes the palette with no brush-rebuild effect; the painter's stale-brush assertion fires in debug builds

- Severity: low - Confidence: high
- Evidence: `src/app.rs:1108-1116` (read-only: ShowWarning instead of SaveConfig), `app.rs:1087-1089`
  (the warning effect is pushed before Repaint), `src/win32.rs:853-878` (retained brushes are rebuilt only in
  the `SaveConfig` arm), `src/gdi.rs:528-544` (`debug_assert!(!stale)` and the per-frame fallback).
- Expected: every palette change reaches the host before the next paint, so `GdiBrushes` and the plan agree.
- Actual: with a newer-version config, a theme step commits the new palette but emits no `SaveConfig`, so the
  host never rebuilds its brushes. `GdiPainter::paint` then hits `debug_assert!(!stale)` (a panic in a debug
  build) and, in release, silently builds and destroys seven brushes on every frame for the rest of the
  session. The same ordering risk exists for any warning effect that precedes `SaveConfig`.
- Fix: separate palette application from persistence - e.g. `Effect::SetPalette(Palette)` (or rebuild on
  Repaint when `host.palette != app.palette()`) emitted before any warning box; keep `SaveConfig` for the disk
  write only.

### F-TR-003 - A read-only settings file produces one modal warning box per adjustment

- Severity: low - Confidence: high
- Evidence: `src/app.rs:1108-1113` (ShowWarning on every successful change), `src/win32.rs:834`
  (`ShowWarning` -> `warning_box`), `tests/settings_sheet.rs:433-445` (only one step tested).
- Expected: the read-only state is explained once, then indicated quietly (a footer marker or a single box on
  open), since it cannot change until restart.
- Actual: every Left/Right/Enter emits `ShowWarning`; in the GDI host that is an OK box per key press. A user
  cycling the theme through a read-only file dismisses a box per step.
- Fix: warn once per sheet session (or on open) and keep a persistent indicator; assert two steps produce one
  warning.

### F-TR-004 - Every step saves synchronously and rebuilds the whole layout; auto-repeat is not coalesced

- Severity: low - Confidence: high
- Evidence: `src/app.rs:2063-2075` (adjust -> `apply_settings` -> `SaveConfig`), `app.rs:1099`
  (`set_metrics` re-lays out), `src/metrics.rs:128-136` (tab width is part of the fingerprint, so a tab step
  re-measures too), `src/file.rs:116` (`sync_all` in the atomic write),
  `.swarm/units/KU-win-028/build/report.md:174-178` (documented).
- Expected: a settings sheet is a low-frequency surface; auto-repeat should not queue N full relayouts and N
  fsync'd writes.
- Actual: holding Right on Font size over the 3.8 MB fixture is a ~230 ms relayout per repeat plus a config
  write; Tab width has the same relayout cost (the report names only font size). At a bound it stops, which
  bounds the damage. This is documented and AC-compliant, but it is the unit's main UX debt.
- Fix (follow-up, as the report says): coalesce WM_KEYDOWN auto-repeat, apply on key-up or debounce, and save
  on close (or debounce the save) with the last applied config.

### F-TR-005 - The IME stays live while the sheet is modal: the composition UI is shown, every composition event is discarded

- Severity: low (Windows-only, type-checked) - Confidence: medium
- Evidence: `src/app.rs:2028-2031` (only the app's composition is cancelled), `app.rs:2465-2488`
  (`Composition` is captured), `src/win32.rs:277-330` (WM_IME_* is still processed and the composition window
  positioned).
- Expected: while the sheet owns the keyboard, IME composition is disabled or redirected, so a user cannot
  compose text that is then silently dropped.
- Actual: the IME composes normally over the sheet; Start/Update/Commit are dropped by the sheet, and a commit
  made while it is open is lost for good (updates would be re-sent after a close, a result string would not).
- Fix: disable the IME for the sheet's lifetime (`ImmAssociateContext`, `ImmSetOpenStatus`) and restore it on
  close.

### F-TR-006 - Captured scrollbar events leave the native scrollbar thumb out of sync

- Severity: nit - Confidence: medium
- Evidence: `src/app.rs:878-884` and `app.rs:2465-2488` (ScrollBar captured, no effects), `src/win32.rs:468-473`
  (WM_VSCROLL dispatched after the control already moved its thumb).
- Expected: after a swallowed scrollbar interaction, the thumb is reconciled (SetScrollInfo) or the scrollbar
  is disabled while modal.
- Actual: dragging the thumb while the sheet is open moves it, the app drops the event, `reported_scroll` is
  unchanged, so no correction is ever emitted; the thumb stays displaced until the next scroll/resize.
- Fix: push `Effect::SetScrollInfo(self.scroll_metrics())` for captured scroll events, or
  `EnableScrollBar(SB_DISABLE)` while the sheet is open.

### F-TR-007 - The seeded reference model reuses `SettingsRow::next`, the code under test

- Severity: nit - Confidence: high
- Evidence: `tests/settings_sheet.rs:551` and `:562-568` (the model calls `self.selected.next(delta)`),
  `src/settings_sheet.rs:75-79` (the function under test).
- Expected: an oracle independent of the sheet module (as the report's "independent reference model" says,
  `build/report.md:150-158`).
- Actual: a wrapping bug in `next` would be mirrored by the model and pass. The explicit unit assertions
  (`settings_sheet.rs:244-257`) pin the transitions, which limits the damage. The model also does not model
  the Ctrl/Alt swallowing, though it never generates such keys.
- Fix: keep a local ordered row array in the model and do the index arithmetic there.

### F-TR-008 - The no-revert Escape promise and the composition/clipboard/wheel capture are documented but not tested

- Severity: nit - Confidence: high
- Evidence: `tests/settings_sheet.rs:82-111` (Escape only asserted to close), `:113-163` (Text, Paste,
  Copy, Cut and Mouse only), `src/app.rs:2035-2043` (the no-revert semantics).
- Expected: after a change and Escape, the config is still the changed one and reopening shows it - "there is
  no draft state" is a core promise of this design.
- Actual: a future draft/cancel refactor would not fail a test. `Composition`, `Clipboard` and `Wheel`
  captures have no test at all.
- Fix: one test asserting config persists across Escape (and reopening shows it), plus the three captured
  event kinds.

### F-TR-009 - Two API docs still describe pre-unit behavior

- Severity: nit - Confidence: high
- Evidence: `src/app.rs:868-871` ("The `ConfigMetrics` bound is only for `Event::SettingsChanged`") vs
  `app.rs:2063-2083` (`SettingsAdjust`/`SettingsActivate` now need `M: ConfigMetrics`); `src/metrics.rs:33-36`
  ("the config still changes") vs `app.rs:1093-1098` (on a metrics failure the old config is kept).
- Expected: docs describe what KU-win-028 made true.
- Actual: both sentences are stale; the second even contradicts the new failure policy the first review asked
  for.
- Fix: reword both.

### F-TR-010 - Sheet chrome: the footer is not clipped to the panel and the panel has no boundary in High Contrast

- Severity: nit - Confidence: high for the overflow/aesthetics; the exact pixel width is an estimate
- Evidence: `src/gdi.rs:727-767` (panel fill = `find_bar`, footer drawn with plain `TextOut`), `app.rs:2271-2276`
  (panel width), `src/theme.rs:162-175` (High Contrast `find_bar` = background = black).
- Expected: sheet text stays inside the panel and the panel reads as a surface in every theme.
- Actual: the footer is 60 characters - roughly 530 px at 16 px Consolas - against 352 px of content at the
  400 px window width the tests use, and against 544 px once the font grows past ~17 px: `TextOut` is not
  clipped to the panel, so it paints over the editor beside it. In High Contrast the panel fill equals the
  editor background, so only the rows are visible. The sheet is also centered in the editor viewport rather
  than the client area, so it shifts up when the find strip is open.
- Fix: `IntersectClipRect` to the panel (or elide/wrap the footer and the label/value pair), and the planned
  dedicated panel/border/focus roles.

### F-TR-011 - Extensibility rests on two hand-maintained arrays

- Severity: nit - Confidence: high
- Evidence: `src/settings_sheet.rs:32-36` (`SHEET_THEMES`), `:57-62` (`SettingsRow::ALL`), `:75-79`
  (`next` falls back to index 0).
- Expected: adding a row or theme is mechanical, or a compile error.
- Actual: `label`/`value`/`adjust` force handling a new row, but `ALL` is a hand-written array (`next` silently
  maps a row missing from it to Theme), and `SHEET_THEMES` is disconnected from `ThemeChoice::ALL`, so a new
  built-in theme is silently skipped by the sheet. The tests iterate `ALL`, so they would not notice either.
- Fix: a test enumerating the variants against `ALL`, and derive `SHEET_THEMES` from `ThemeChoice::ALL` minus
  Custom (or assert the set).

### F-TR-012 - Report overstatements about what the tests prove

- Severity: nit - Confidence: high
- Evidence: `.swarm/units/KU-win-028/build/report.md:150-158` (randomized test), `:59-64` (stacking),
  `:136` (find overlay), vs `tests/settings_sheet.rs:551` (model reuses `next`), `:724` (the document check is
  once per round, not per step), `:191-208` (find test asserts only that both paint structs exist), and
  `src/app.rs:2028-2031` (composition is cancelled on open, so no composition text can be under the sheet).
- Expected: the report's claims match what the tests assert.
- Actual: "independent reference model", "the document never changes" as a per-step assertion, "overlays an
  open find bar" (only paint order, nothing is measured) and "covers ... IME composition text" are all a bit
  stronger than the code.
- Fix: reword, or strengthen the tests (F-TR-007, F-TR-008).

## Documented-limitation audit

- **Per-step save + full relayout**: honestly documented (`build/report.md:174-178`) and a fair follow-up
  (F-TR-004). Not a correctness risk.
- **`readable_width` adjusted but not applied to layout**: documented in `config.rs:87-91` and the report.
  The sheet now offers a control with no visible effect, which is a product oddity rather than a defect -
  acceptable while KU-win-027's limitation stands, but the row will be the first thing a user notices.
- **Keyboard only / no mouse editing / no theme editor (`Custom` unreachable)**: explicit non-goals, documented.
- **Palette role reuse (`find_bar`, `selection`, `text`)**: documented as future chrome work; the contrast test
  does cover text over both fills. The High Contrast panel boundary is the visible consequence (F-TR-010).
- **Panel clipping in short windows**: documented (`build/report.md:186-187`).
- **Not documented anywhere**: the read-only brush mismatch (F-TR-002), the per-step read-only warning
  (F-TR-003), the IME behavior while modal (F-TR-005), the footer overflow (F-TR-010).

## Strengths

- **The model is separated from the app in exactly the right place.** `SettingsSheet` holds only the
  selection; every value is read from and written to `Config`, so the sheet can never display or change a
  setting the app does not have. The step function is pure and unit-tested.
- **The paint plan owns the geometry, the backend only draws.** `App::sheet_paint` computes the panel, rows
  and footer from the current metrics (so a font change re-lays the sheet in the same frame); `gdi.rs` just
  fills and prints. That is why the layout is testable on Linux while the drawing is not.
- **The apply path is the KU-win-027 path, not a parallel one.** `adjust_settings` builds a candidate and calls
  `apply_settings`; `SaveConfig` is emitted only after the metrics, palette and config commit. The read-only
  guard and the failure surfacing are shared with `Event::SettingsChanged`, and `apply_settings` now also
  normalizes with visible warnings, keeps the old config when metrics cannot be rebuilt and stamps
  `CONFIG_VERSION` - it addresses the earlier review's F-TR-002/F-TR-004 concerns.
- **Modality is an app-level policy.** `sheet_captures` decides what the sheet owns, `handle_sheet_key` holds
  the exception list in one place (document shortcuts survive, find/clipboard do not), and the Win32
  `modal_open` gate only forwards unbound keys to it. Escape-first when the find bar is also open is tested.
- **No-draft semantics are coherent and documented**: immediate apply, no revert, no draft state, and the
  module docs say so at the point of use.
- **Test breadth is good for the size**: 15 integration + 7 unit tests; the paint test asserts `plan.lines`
  is byte-identical before and after the overlay; the seeded test (20 rounds x 50 events) checks config
  normalization, `SaveConfig` iff the config changed and carrying the applied config, palette and line-height
  agreement, paint-plan consistency, document immutability and file round-trip.
- **The report is honest about its limits** - headless vs Windows-only is explicit, and the gate table
  reproduces exactly (856/0/4, clippy and fmt on both targets).
- **All five ACs are met as written.**

## Verdict

**APPROVE WITH CHANGES.**

The design is sound and every AC passes. Before the sheet is considered done:

- verify F-TR-001 on Windows (Ctrl+, double toggle) - it is a one-line guard if it reproduces;
- fix F-TR-002 (rebuild brushes on any palette change, not only on `SaveConfig`);
- dedupe F-TR-003 (one read-only warning per session, not per step).

F-TR-004 through F-TR-012 are follow-ups and cleanup; F-TR-004's debounce is the product decision the report
already flags.
