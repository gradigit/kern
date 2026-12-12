# KU-win-036 regression review - overlay mouse interaction

Scope reviewed: working tree over c928751 ("Add DirectWrite shaping seam and UTF-16 clusters (KU-win-035)"), uncommitted changes in `windows/crates/kern-shell/**` plus the new `tests/overlay_mouse.rs`; `.swarm/program.md` is orchestrator bookkeeping.

Verdict: **pass**

## Findings

No regression findings (no F-RR entries).

## Check comparison

| # | Check | Expected | Actual | Status |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact, none weakened | No existing test changed or removed; all suites green | `git diff -U0` removes only 4 lines: one import (replaced), the two GDI literals `4` (replaced by `OVERLAY_ROW_INSET`), and one doc line (extended). No test body or assertion removed. Full run: 1,144 passed, 0 failed, 4 ignored | pass |
| 2 | Overlay keyboard behavior unchanged | Key/Text arms and `handle_overlay_key` untouched | Picker arm only gained `Event::Mouse`/`Event::Wheel`; `handle_overlay_key`, `move_by` (wrapping) unchanged. `quick_open` 25, `outline` 23, `settings` 23, `settings_sheet` 22 - all pass | pass |
| 3 | Editor mouse behavior unchanged with no overlay | `handle_mouse` untouched; no overlay routes to editor | `handle_mouse` has no diff. New test `no_overlay_means_clicks_reach_the_editor_as_before` passes. The only global addition (`swallow_next_double_click`) starts false and is set only by an overlay click-accept; it is documented and covered by `the_double_click_after_a_click_accept_is_swallowed` | pass |
| 4 | Goldens changed only deliberately | No golden re-recorded | `git status` clean under `windows/crates/kern-shell/tests/golden/`; `paint_plan_matches_the_golden`, `shaped_paint_plan_matches_the_golden`, `curated_golden_subset_matches_exact_decoration`, `golden_documents_tile_every_construct` all pass; regeneration tests remain ignored | pass |
| 5 | All previous suites pass (`--no-fail-fast`) | 0 failed | `cargo test --workspace --no-fail-fast`: 1,144 passed, 0 failed, 4 ignored (74 result lines). Count is exactly KU-win-035's 1,124 + 20 new (15 integration + 2 overlay + 3 paint). No flakes observed. The 4 ignored are the pre-existing golden regeneration tests (KU-win-034 log also had 4 ignored) | pass |
| 6 | Cargo.toml / Cargo.lock unchanged | No diff | `git status --porcelain windows/Cargo.toml windows/Cargo.lock` is empty | pass |
| 7 | GNU-target check still passes | exit 0 | `cargo check --workspace --target x86_64-pc-windows-gnu`: exit 0 (only the pre-existing `windres` build-script warning) | pass |
| 8 | Scope: only OWN paths (+ orchestrator program.md) | kern-shell only | Modified: `kern-shell/src/{app,gdi,overlay,paint,win32}.rs`; added: `kern-shell/tests/overlay_mouse.rs`. `windows/Cargo.*` untouched; `.swarm/program.md` is the allowed orchestrator edit; `windows/.swarm/` and `.swarm/units/KU-win-036/` are untracked bookkeeping/scratch | pass |

## Evidence

```
$ git status --porcelain
 M .swarm/program.md
 M windows/crates/kern-shell/src/app.rs
 M windows/crates/kern-shell/src/gdi.rs
 M windows/crates/kern-shell/src/overlay.rs
 M windows/crates/kern-shell/src/paint.rs
 M windows/crates/kern-shell/src/win32.rs
?? .swarm/units/KU-win-036/
?? windows/.swarm/
?? windows/crates/kern-shell/tests/overlay_mouse.rs

$ git log --oneline -3
c928751 Add DirectWrite shaping seam and UTF-16 clusters (KU-win-035)
0002600 Add bring-up readiness packet (KU-win-034)
97d3c0e Add command palette (KU-win-033)

$ cd windows && cargo test --workspace --no-fail-fast
75 binaries + 4 doc-test suites -> 1144 passed; 0 failed; 4 ignored

$ cargo check --workspace --target x86_64-pc-windows-gnu
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.03s   (exit 0)

$ cargo clippy --workspace --all-targets -- -D warnings                    (exit 0)
$ cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings   (exit 0)
$ cargo fmt --all -- --check                                               (exit 0)
```

Logs: `.swarm/scratch/KU-win-036/regression-test.log`, `.swarm/scratch/KU-win-036/regression-gnu-check.log`.

## Notes (non-blocking, not regressions)

- Wheel sensitivity is rows-per-text-line (`delta / line_height`) while a painted row is `line_height + OVERLAY_ROW_GAP` (2 px); a host notch moves three rows. Deliberate per the build report and asserted by the tests, but not pixel-exact.
- The build report's "75 suites" is one more than the 74 result lines cargo actually prints (70 test binaries + 4 doc-test suites); the passed count (1,144) matches exactly.
- `swallow_next_double_click` is cleared by any intervening event, not only a fresh press. In real Win32 the derived `WM_LBUTTONDBLCLK` immediately follows the accepting release, so the flag is a safety net; it is documented as such.
- `wheel_rows` remainder survives a query change (only reset on page open); a fractional remainder can carry into a re-filtered list. Cosmetic, no test or previous behavior depends on it.
