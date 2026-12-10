# KU-win-028 adversarial review

- **Unit:** KU-win-028 - settings sheet + runtime switching (painted overlay, modal keys, apply/persist).
- **Reviewer:** adversarial (independent subagent).
- **Tree reviewed:** `7568171` plus the uncommitted KU-win-028 changes (`windows/crates/kern-shell/src/{settings_sheet,app,paint,gdi,win32,lib}.rs`, `windows/crates/kern-shell/tests/settings_sheet.rs`).
- **Method:** line-by-line reading against the brief/plan/build report; enumeration of the `Event` enum against the sheet's capture list; tracing the Win32 `WM_KEYDOWN`/`WM_CHAR`/`WM_IME_*`/`WM_VSCROLL`/`WM_CLOSE` paths; a private scratch harness that links the real `kern-shell` crate and runs 18 adversarial probes (fuzz over sheet keys checking config == app == paint, hostile deltas, tiny windows, pending saves, read-only config, late IME commit, swallowed scrollbar, footer geometry). Scratch work is under `.swarm/scratch/KU-win-028/adversarial/`; no repo file was modified.
- **Gates re-run here:** `cargo test -p kern-shell` (all suites pass), `cargo fmt --all -- --check` (clean), `cargo clippy -p kern-shell --all-targets -- -D warnings` (clean), the same clippy on `x86_64-pc-windows-gnu` (clean), `cargo check -p kern-shell --target x86_64-pc-windows-gnu` (pass, known `windres` warning), `cargo build -p kern-shell --release` (pass). `cargo doc` shows only 3 pre-existing warnings (none in the new module).
- **Severity:** S1 = must not merge (wrong behavior on the unit's main path or a false acceptance claim); S2 = should fix before the host path is relied on; S3 = design gap or contract/doc mismatch to fix soon; S4 = minor / informational.

## Findings

### F-AR-001 - S3 - Palette-only changes rebuild metrics and re-lay out the whole document on Windows

- **Confidence:** high (code); Windows-only consequence.
- **Evidence:** `App::apply_settings` unconditionally goes through the metrics seam for every settings change (`app.rs:1093-1099`, `let Some(metrics) = self.state.metrics().with_config(&config)` then `self.set_metrics(metrics)`), even though the Theme and Readable width rows change nothing metric-owned. On Windows the metrics are `TabbedMetrics<CachingMetrics<GdiMetrics>>` and `CachingMetrics::with_config` always calls `with_font_size` (`gdi.rs:400-407`), which allocates a new font family; `GdiMetrics::fingerprint` hashes the `Rc` allocation pointer (`gdi.rs:387`), so the layout engine sees a different fingerprint (`kern-layout/src/engine.rs:590-599`) and marks every block dirty. My scratch test `a_theme_change_rebuilds_metrics` (a counting `ConfigMetrics`) confirms headlessly that one Right on Theme and one Right on Readable width each call `with_config` exactly once. The build report's "Limitations" only documents the font-size relayout.
- **Repro:** Windows release build with the 3.8 MB stress fixture, settings sheet open, Right on Theme: the same full relayout pause as a font-size step (~230 ms class per KU-win-027 analysis) and a new `HFONT` for a change that only swaps colors. Second repro: a metrics backend that cannot rebuild (`RefusingMetrics`, the unit's own test `a_failed_apply_is_surfaced_and_never_saved`) refuses a Theme change with "settings were not applied", although the theme does not need metrics at all.
- **Expected vs actual:** expected a palette-only change to switch the palette and repaint without touching metrics/layout (and a stored-value change like readable width to be pure), with `with_config` called only when `font_size` or `tab_width` actually changed. Actual: every step rebuilds metrics, re-lays out, and a font failure blocks a change that does not need a font.
- **Fix:** in `apply_settings`, guard the rebuild: `if config.font_size != self.config.font_size || config.tab_width != self.config.tab_width { ... with_config/set_metrics ... }`. Add a test with a metrics that counts `with_config` calls and asserts Theme/Readable width do not call it while Font size/Tab width do.

### F-AR-002 - S3 - A theme change with a read-only settings file leaves the GDI retained brushes on the old palette (debug-build panic)

- **Confidence:** high that the brushes go stale; medium-high that the debug assert fires.
- **Evidence:** when `config_read_only` is set, `apply_settings` commits the new palette and config but emits `ShowWarning` instead of `SaveConfig` (`app.rs:1106-1116`). The only place the host rebuilds `host.palette`/`host.brushes` is the `Effect::SaveConfig` arm (`win32.rs:853-904`, rebuild at `866-877`), so a read-only theme change never syncs them. The next frame has `plan.palette` = new and `host.brushes.palette()` = old, and `GdiPainter::paint` runs `debug_assert!(!stale, ...)` before its fallback (`gdi.rs:529-541`).
- **Repro:** a `config.json` with `"version": 2` (loads read-only), Windows **debug** build, open the sheet, Right on Theme: the warning box is shown, then the first `WM_PAINT` hits the debug assert. In release the assert compiles out and the fallback allocates/deletes a full brush set on every paint until the next saveable change. The headless half is already demonstrated by the unit's own `a_read_only_config_applies_in_memory_without_saving` plus my `a_read_only_config_change_repaints_without_saving` (palette DARK, no `SaveConfig`).
- **Expected vs actual:** expected the retained brushes to follow every applied palette (or the read-only path to be tolerated by the painter); actual the host's retained set is permanently stale and a debug build panics.
- **Fix:** decouple brush sync from saving - a `SyncPalette`/`Repaint`-adjacent effect, or have `paint_frame` rebuild the retained set when `host.palette != plan.palette` before drawing (the painter already detects exactly that condition). A Windows smoke test with a read-only config would cover it.

### F-AR-003 - S4 - The sheet footer (and narrow-width row text) is drawn outside the panel

- **Confidence:** high.
- **Evidence:** `sheet_paint` sizes the panel but does not constrain its text (`app.rs:2265-2294`); the GDI painter draws the footer as one unclipped `TextOutW` at `left = panel.left + 8` (`gdi.rs:762-766`). At the 400 px width the unit's own paint test uses, the panel is 368 px but the footer is 60 chars (~480 px with the mock 8 px advance; my `the_footer_is_wider_than_the_panel_at_modest_widths` asserts the overflow), so it starts at x=24 and is clipped by the window, not the panel. Row labels/values overlap each other once the panel is narrower than label + value (below roughly 150 px).
- **Repro:** resize a window to 400 px and open the sheet: the footer extends past the panel's right edge onto the editor; at 100 px the value column overlaps the label.
- **Expected vs actual:** expected footer/rows wrapped or clipped to the sheet rect; actual text spills outside the opaque panel.
- **Fix:** `IntersectClipRect` to the panel while drawing rows/footer (restore afterwards), wrap or shorten the footer, and/or enforce a minimum panel width with ellipsis for values.

### F-AR-004 - S4 - A scrollbar drag while the sheet is open is swallowed, and the native thumb is never re-synced

- **Confidence:** medium (host thumb behavior), high (no re-sync in code).
- **Evidence:** `sheet_captures` includes `Event::ScrollBar` (`app.rs:2465-2487`) and the captured path drops it; `close_settings` pushes only `Repaint` (`app.rs:2039-2043`), and `SetScrollInfo` is emitted only from `report_state_changes` when the metrics changed. The native scrollbar has already moved when `WM_VSCROLL` arrives (`win32.rs` `scrollbar_request`), so after closing the sheet the thumb shows a position the editor is not at. My `a_swallowed_scrollbar_drag_is_never_resynced` shows no `SetScrollInfo` for the swallowed event nor after Escape.
- **Repro:** long document, open the sheet, drag the vertical scrollbar, close the sheet: the thumb sits elsewhere while the view did not scroll (until the next scroll/resize).
- **Expected vs actual:** expected the thumb snapped back (or the scroll applied); actual a persistent visual desync.
- **Fix:** on a captured `ScrollBar` event (or on sheet close) push `Effect::SetScrollInfo(self.scroll_metrics())`.

### F-AR-005 - S4 - A late IME result string composed while the sheet was open is inserted after it closes

- **Confidence:** medium.
- **Evidence:** `open_settings` cancels only the view's composition (`app.rs:2024-2033`) and ignores the outcome; the host IME keeps composing. While the sheet is open its `Composition` events are dropped, so the view has no anchored composition; `handle_composition` treats a `Commit` without a live composition as trusted text and inserts it (`app.rs:1291-1299`). My `a_late_ime_commit_after_closing_the_sheet_inserts_text`: Start/Update while open, Escape closes, Commit("ab") -> document becomes `helloab`.
- **Repro:** IME active, open the sheet (Ctrl+,), type a composition (dropped), close the sheet, let the IME commit (e.g., by clicking) -> the text lands in the document.
- **Expected vs actual:** expected text typed into the modal to be discarded; actual it is inserted after the modal closes.
- **Fix:** cancel the IME composition at the host when the sheet opens (`ImmNotifyIME(..., NI_COMPOSITIONSTR, CPS_CANCEL, ...)`) or remember that a composition was dropped and swallow its next commit.

### F-AR-006 - S4 - The seeded randomized test's oracle ignores values and the modal boundary

- **Confidence:** high.
- **Evidence:** `SheetModel::apply` handles only open/close/move (`tests/settings_sheet.rs:540-579`): `SettingsAdjust`/`SettingsActivate` and Left/Right/Enter/`-`/`+` are ignored, and `random_sheet_event` (`583-608`) only generates sheet keys - no Text, Paste, Copy/Cut, Mouse, Composition, Clipboard, Ctrl+S/O, nor editor keys while open. The per-step paint checks (`686-714`) validate the sheet's presence, one selected row, row stacking and finite geometry, but never the painted row *values*. A mutation that routed Left/Right to the wrong row (or flipped the sign) would still satisfy every seeded assertion; only the hand-written per-row tests would catch it.
- **Repro:** change `handle_sheet_key` so `Key::Left` calls `adjust_settings(1)`: the seeded test still passes (my `paint_rows_never_disagree_with_the_applied_config` - which compares every painted value to `settings_sheet::value(config, row)` after each step - is the check the seeded test lacks).
- **Expected vs actual:** expected the reference model to predict each row's value and the generator to mix captured events; actual it models only the selection and validates the config's shape.
- **Fix:** extend `SheetModel` with per-row expected values (own step logic written from the key map) and generate Text/Mouse/Composition/Clipboard/document-shortcut events too, asserting document/caret/selection/modality invariants for them.

### F-AR-007 - S4 - Test module doc says all files go under `.swarm/scratch/KU-win-028/`, but one test uses the cargo target tmp dir

- **Confidence:** high.
- **Evidence:** `tests/settings_sheet.rs:4-6` documents the scratch policy, while `document_shortcuts_still_work_while_the_sheet_is_open` calls `common::scratch("sheet-save.md")` (`:167`), which resolves to `CARGO_TARGET_TMPDIR` (`tests/common/mod.rs:46-56`).
- **Expected vs actual:** expected the stated location (or an accurate doc); actual one fixture outside it.
- **Fix:** use the local `scratch_dir` helper, or correct the module doc.

### F-AR-008 - S4 - `.swarm/program.md` is modified outside the brief's OWN scope

- **Confidence:** high (factual); attribution low (looks like orchestrator bookkeeping, exactly as in the KU-win-025 review).
- **Evidence:** `git diff .swarm/program.md` marks KU-win-027 accepted and KU-win-028 in progress; the brief's OWN scope is `windows/**` plus `.swarm/units/KU-win-028/build/**` and AC-5 says no file outside it. The build report states no out-of-scope file was touched.
- **Expected vs actual:** expected no out-of-scope tracked changes; actual one.
- **Fix:** none for the unit; the program table owner should reconcile AC-5 with this bookkeeping.

## What held up

- **Modal capture is exhaustive over the `Event` enum.** Every variant is either captured (Key, Text, Composition, Clipboard, Mouse, Wheel, ScrollBar, Copy/Cut/Paste, all find commands) or deliberately routed (Resize, Focus, DPI, save/open/close lifecycle, the sheet's own events). My `modal_matrix_swallows_every_editor_input` sent 40 representative events (Ctrl+Z/Y/F/H/C/X/V, Alt chords, plain editor keys, text, composition start/update/commit/cancel, clipboard, paste/copy/cut, find commands, five mouse kinds, wheel, scrollbar) and asserted each produced **no effects**, no document/caret/selection/scroll change and kept the sheet open - all passed.
- **Document shortcuts survive the modal.** Ctrl+S still writes, Ctrl+Shift+S and Ctrl+O still ask the host, and find is unreachable; the existing test and my probes agree. Ctrl+, toggles and Escape closes the sheet before an open find bar.
- **config == app == paint after every step.** A 400-step fuzz over random sheet keys (Down/Up/Tab/Right/Left/Enter/`-`/`+`/`=`/Escape) asserted after each step: `SaveConfig` iff the config changed and carrying exactly `app.config()`, normalized config ranges, palette == theme, line height == font size x 1.25, and every painted row value == `settings_sheet::value(config, row)` with exactly one selected row matching the sheet state. All 400 steps passed. The existing seeded test asserts after every step too, just with a narrower oracle (F-AR-006).
- **No desync on failed applies or read-only configs.** `RefusingMetrics` leaves config, palette and every painted row unchanged with a warning and no save; a read-only config applies in memory, warns and never saves; a pending document save is unaffected by sheet changes and still confirms while the sheet is open.
- **Values and bounds.** Extreme deltas (`i32::MIN/MAX`) on every row stay in range with no panic; font size and tab width clamp; theme cycles and skips Custom; readable width cycles Off/640/800/1000 and snaps hand-edited values; 60 font-size steps preserve the caret; Escape never reverts.
- **Paint is a pure overlay.** `plan.lines`/`find`/palette are byte-identical with the sheet open (existing test), the sheet stays inside the client width, rows stack, and tiny windows (0x0 to 100x300, empty document) produce finite geometry without panics. Stacking order in GDI is editor -> find strip -> sheet.
- **Scope and gates.** The source changes are confined to `windows/crates/kern-shell/**`; fmt, clippy (-D warnings, host and GNU target), the GNU check and the release build all pass here. No file in the new module produced a rustdoc warning.

## Verdict

**pass-with-findings.** The sheet's state machine, modal routing, apply/persist path and paint plan held up under every probe I could run, and no app-level config/paint desync or panic was found. The two S3 issues are Windows-only consequences of the apply path (needless metrics rebuild for palette/value changes; retained GDI brushes not synced on read-only changes); the remaining findings are minor host, paint-geometry, IME and test-oracle gaps. No S1/S2 finding: the shipped release path is correct.
