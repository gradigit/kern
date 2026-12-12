# KU-win-036 adversarial review - overlay mouse interaction

- **Unit:** KU-win-036 - overlay mouse interaction (shared row hit test, click/accept/cancel/wheel for quick open, outline and command palette, Win32 mouse routing)
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-12
- **Scope reviewed:** `windows/crates/kern-shell/src/{paint,overlay,app,gdi,win32}.rs`, `windows/crates/kern-shell/tests/overlay_mouse.rs`, `KU-win-036/{brief,plan,build/report}.md`
- **Severity:** S1 = blocking (wrong results, panic, data loss, security) · S2 = major · S3 = minor but worth fixing · S4 = nit / observation
- **Verdict:** **pass-with-findings** - the hit geometry, wheel math and accept policy survived every probe, including a model-based mouse driver across window sizes and list lengths; no S1/S2 defect was found. One S3 (the third click of a triple-click after an accept reaches the editor) and S4 notes on press lifetime, click-away side effects, GDI rounding and randomized-test strength.

Adversarial probing used a scratch crate with a path dependency on the real `kern-shell`
(`.swarm/scratch/KU-win-036/review-adversarial/`, 26 probes). Nothing in the repo source was
modified. Run it with:

```
cd .swarm/scratch/KU-win-036/review-adversarial
CARGO_TARGET_DIR=$PWD/target cargo test --offline -- --nocapture
```

## Findings

### F-AR-001 - S3 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:1546-1560` (`swallow_next_double_click` handling), `:3554-3605` (`handle_overlay_mouse`), `:3589` (the flag is set only after a release-accept), `:3592-3601` (double-click accept sets no flag).

**Evidence:** Windows delivers a triple click as `WM_LBUTTONDOWN`, `WM_LBUTTONUP`, `WM_LBUTTONDBLCLK` (accepts a picker row), `WM_LBUTTONUP`, `WM_LBUTTONDBLCLK` (`clicks >= 3` -> `MouseKind::TripleClick`, `win32.rs:426-455`), `WM_LBUTTONUP`. After the double-click accept the overlay is closed, so the third `WM_LBUTTONDBLCLK` is routed to the editor (`modal_target`, `app.rs:4401-4410`) and `MouseKind::TripleClick` runs `select_line` (`app.rs:2280-2285`). The same leak exists after the release-accept path: the one derived double click is swallowed, the third message is not. Probe output:

```
P1 before=Selection { anchor: Caret { offset: 0, .. }, head: Caret { offset: 0, .. } }
   after =Selection { anchor: Caret { offset: 0, .. }, head: Caret { offset: 5, .. } }
P23 before=... head: Caret { offset: 0, .. }  after=... head: Caret { offset: 5, .. }
```

The report's mitigation (`build/report.md:174-176`) - "a fresh gesture starts with a press that clears the flag" - does not apply: the third double-click message arrives inside the same gesture, with no fresh press in between.

**Repro:** `.swarm/scratch/KU-win-036/review-adversarial/tests/probes.rs::p1_triple_click_after_double_click_accept_reaches_editor` and `::p23_triple_click_after_release_accept_reaches_editor`.

**Expected / actual:** expected every remaining message of the accepting gesture to be swallowed until a fresh press; actual the third click selects the line under the pointer in the editor (or in the file just opened), so the next keystroke replaces that line.

**Fix:** latch the swallow until a `MouseKind::Down` (or any new gesture start) instead of consuming it on the next event, and set it on the double-click accept path too; e.g. keep `swallow_next_double_click` set through the following `Up` and swallow every `DoubleClick`/`TripleClick` while it is set.

### F-AR-002 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:815-834` (`Picker::press`), `:3558-3591` (press stored on `Down`, validated only on `hit`, `selected` and `was_selected` at release), `:3603` (`Drag` ignored without invalidating the press).

**Evidence:** the press is not invalidated by intervening events, so a release can accept after a gesture that is not a click:

```
P11 observed: accepted after sheet round trip = true
P12 observed: accepted after drag away/back   = true
P3  observed: accepted after wheel round trip  = true
P4  observed: accepted after clamped wheel     = true   (not counted: the wheel changed nothing)
```

`P11`: press the selected row, open the settings sheet with Ctrl+, (the `Up` is swallowed by the sheet), close it with Esc, release -> accept, although the sheet owned the mouse in between. `P12`: press, drag to another row and back, release -> accept, although the report (`build/report.md:73-74`) says "a drag between press and release never accepts". `P3`: press, wheel away and back, release -> accept.

**Repro:** `.swarm/scratch/KU-win-036/review-adversarial/tests/probes.rs::p11_press_across_sheet`, `::p12_drag_away_and_back_accepts`, `::p3_press_wheel_away_and_back_release_accepts`.

**Expected / actual:** expected the press to die when another layer takes the mouse or the pointer leaves the pressed row during a drag; actual it survives and accepts. Contrived sequences, hence S4, but the report's drag claim is wider than the code.

**Fix:** clear `press` on `Drag` when the pointer leaves the pressed row, on any wheel movement, and when another modal layer opens; or scope it with a gesture id.

### F-AR-003 - S4 - confidence: medium

**Where:** `windows/crates/kern-shell/src/app.rs:3558-3564` (a `Down` outside the panel cancels; nothing remembers it for the derived double click), `:1546-1560`.

**Evidence:** a double click away from the picker cancels it on the press, but the derived double-click message then reaches the editor and selects a word:

```
P20 editor selection after double-click away: 0..5
```

The first click's `Down` never placed a caret (it was consumed by the cancel), yet the second press selects a word - half the gesture went to each layer. Arguably intended ("the overlay is gone, the editor is active"), but it is the same surprise the accept path guards against with the swallow flag.

**Repro:** `.swarm/scratch/KU-win-036/review-adversarial/tests/probes.rs::p20_double_click_away_selects_word_in_editor`.

**Expected / actual:** expected the dismissing gesture to be consumed entirely; actual the word under the pointer is selected.

**Fix:** if unintended, reuse the swallow mechanism when a `Down`/`DoubleClick` cancels the picker; if intended, document it next to the click-away policy.

### F-AR-004 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:3558-3564` (press outside cancels), `:2182-2201` (the release over the find strip focuses the find field).

**Evidence:** with the find bar open under a picker, a click over the find strip is split: the `Down` cancels the picker, the `Up` is then routed to the editor, hits the find strip band and focuses the query field:

```
P21 find field after the release: Some(Query)
```

**Repro:** `.swarm/scratch/KU-win-036/review-adversarial/tests/probes.rs::p21_click_away_on_find_strip`.

**Expected / actual:** expected the whole press/release pair to go to one layer; actual the press dismisses the picker and the release focuses find.

**Fix:** swallow the matching `Up` after a cancel, or let the overlay keep ownership until the button is released.

### F-AR-005 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/gdi.rs:796-826` (panel and selection band rounded to device pixels) vs `windows/crates/kern-shell/src/paint.rs:321-329` and `:352-363` (hit test on unrounded floats).

**Evidence:** the constants are shared (`OVERLAY_ROW_INSET`), but GDI rounds `panel.left/top/right/bottom` and each `row.y`/`row.y + row.height`, while `row_at`/`is_inside_panel` compare against the floats. Whenever the centered panel origin is fractional (`(client_height - panel_height) / 2` with an odd remainder, e.g. `y = 23.5`), the painted band and the clickable band differ by up to one pixel at the top/bottom and left/right edges: a click on the outer 0.5 px of the selection fill may miss, and 0.5 px of unpainted area may select. With the default 400x240 `MockMetrics` window everything is integral, which is why the tests never see it.

**Repro:** static - `gdi.rs:819-825` (`top: row.y.round()`, `bottom: (row.y + row.height).round()`) vs `paint.rs:359-361` (`y >= rect.y && y < rect.bottom()`).

**Expected / actual:** expected painted geometry == hit geometry exactly (the plan's stated risk); actual equal up to rounding.

**Fix:** round the panel/row geometry once when building the paint plan (store integer-aligned floats) so the painter and the hit test consume identical numbers.

### F-AR-006 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/overlay_mouse.rs:512-632` (seeded randomized driver), `:612-621` (wheel expectation), `:109-146` (`assert_paint_window`).

**Evidence:** the wheel oracle only asserts monotonic direction (`after >= before` / `after <= before`); clamping, the exact row step and the fractional remainder are not checked by the randomized test, and the driver keeps no model of `press`, so "second click accepts" / "press that moves selection never accepts" are only covered by the hand-written tests. The `DownOnRow` events also never send a matching `Up`, leaving a press pending that later random `Up`s can act on without an expectation. The row oracle is a round trip through the same `row_rect`/`row_at` geometry it validates (good against a constant offset error, circular against a consistent geometry error). My probe `p15`/`p25` adds an independent policy model (press state, accept, exact wheel accumulation from a pixel accumulator) over six window/list configurations and found no mismatch.

**Repro:** `.swarm/scratch/KU-win-036/review-adversarial/tests/probes.rs::p15_seeded_model_based_mouse_driver`, `::p25_model_driver_matrix`.

**Expected / actual:** expected the randomized test to pin the wheel step and the accept policy; actual it pins direction only.

**Fix:** assert the exact clamped selection after each wheel (with the remainder) and send `Up`s paired with the `Down`s in the random driver.

## What held up

- **Row hit test vs paint geometry.** Half-open bands (`[top, bottom)`, `[left, right)`) match the Win32 `RECT` convention the GDI fill uses; the band is the painted selection band (panel inset by the shared `OVERLAY_ROW_INSET`); the query row, footer, empty-message slot, panel margins and the 2 px inter-row gap behave exactly as documented. `row_at` returns filtered positions (`window_start + offset`) and `offset_of` inverts it. Probed at both row edges, both panel edges, the inset boundary, NaN/±infinity, zero/negative panel extents and negative row heights.
- **Scrolled windows.** `window_start` centers the selection and always keeps it visible; every painted row hit-tests back to its own filtered position in quick open, outline and command palette, with capacities of 0, 1, 2, 6 and 10, lists of 2-40 items, and fractional line heights.
- **Wheel.** Sign matches the editor (positive delta moves down), clamping never wraps at either end, fractional deltas accumulate (0.6 + 0.6 -> 1 row, remainder kept across sign changes), huge/NaN/infinite deltas and an empty list are total no-ops, the editor does not scroll under the picker, and the selection stays visible because the window follows it.
- **Accept policy.** One click selects, a second click on the selected row accepts, double click accepts in one gesture, a press that moved the selection never accepts, a drag to another row never accepts, a page switch while pressed resets the press, a query change that empties the list does not accept, and click-away cancels without moving the editor caret.
- **Stacking and routing.** The settings sheet swallows mouse and wheel over the picker; the picker owns both over find/editor; with no overlay the same events reach the editor unchanged (verified against the existing suite).
- **Coordinates and totality.** Negative, non-finite and far-out coordinates never hit a row (a `Down` there just cancels); `select`/`offset_of`/`move_clamped` are total for `usize::MAX`/`i32::MIN`/`i32::MAX`; no panic was reachable from empty rows, NaN or extreme deltas.
- **Repo gates in this checkout.** `cargo test -p kern-shell` passes (including all 15 `overlay_mouse` tests) and `cargo clippy -p kern-shell --all-targets -- -D warnings` is clean; the changed files are all inside the unit's OWN scope.

**Verdict: pass-with-findings.** No S1/S2 defect: the shared paint-derived hit test, the wheel arithmetic and the press/accept state machine are correct under model-based and boundary probing across all three picker pages. The S3 is the triple-click leak into the editor after an accept (the report's stated mitigation does not hold); the S4s are the press surviving sheet/drag/wheel round trips (contradicting the report's drag claim), the double-click-away word selection, the split click over the find strip, the float-vs-rounded GDI geometry, and the randomized wheel oracle checking direction only.
