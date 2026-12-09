# KU-win-021 regression review

- Role: regression reviewer (subagent)
- Unit: KU-win-021 (find bar: smart-case matching, next/prev with wrap, hit paint, viewport strip)
- Repository: `~/Projects/kern` @ `2694a6b` + working-tree changes
- Date: 2026-12-10
- Scope reviewed: `windows/crates/kern-view/**` and `windows/crates/kern-shell/**` changes plus the `.swarm` unit artifacts.
- Method: diffed every changed tracked test file against `2694a6b`, counted `#[test]` items per suite at HEAD and in the tree, ran the full Windows workspace suite with `--no-fail-fast`, ran the two touched crates alone, and re-ran the release build, host/GNU clippy, GNU check and fmt.

## Commands and outcomes (from `windows/`)

| Command | Outcome |
|---|---|
| `cargo test --workspace --no-fail-fast` | exit 0. 45 suites: **596 passed, 0 failed, 1 ignored**. The known `kern-bench` timing flake did **not** reproduce (`json_combines_with_save_and_compare_baseline ... ok`); the single ignored test is the pre-existing golden-regen in `kern-core`. |
| `cargo test -p kern-view -p kern-shell --no-fail-fast` | exit 0. **223 passed, 0 failed** = kern-shell 117 + kern-view 106 (matches the build report). |
| `cargo build --release` | exit 0 (AC-1) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (AC-2) |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0, no warnings |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | exit 0, no warnings |
| `cargo fmt --all -- --check` | exit 0, no diff |

Logs: `.swarm/scratch/KU-win-021/workspace-test.log` and `.swarm/scratch/KU-win-021/view-shell-test.log` (git-ignored scratch).

## Findings

### F-RR-001 - `repro.rs` gained a `SetFindStrip` arm: exhaustive matching, not a weakened test

- Severity: S4 (informational; the check passes)
- Confidence: high
- Evidence: `windows/crates/kern-shell/tests/repro.rs` is the only pre-existing test file modified (`git diff` = one hunk). The `ReplayHost::apply` match at line 46 has **no wildcard arm**, so `Effect::SetFindStrip(_) => {}` is the compiler-forced exhaustiveness update for the new `Effect` variant. The arm carries no data the replay host observes (the strip is paint state), exactly like the adjacent `Effect::Repaint` / `Effect::SetScrollInfo(_)` arms. No assertion, fixture or test name changed; the second effect match in the file (line 177) already had a wildcard and is untouched. All 8 repro tests pass.
- Expected: a new `Effect` variant must be handled wherever `Effect` is matched exhaustively.
- Actual: handled; test strength is unchanged.

### F-RR-002 - `selection_lines` now delegates to `range_lines` (adds clamp/normalize)

- Severity: S4 (informational; no observable change)
- Confidence: high
- Evidence: `windows/crates/kern-view/src/state.rs` diff. The old body's geometry moved verbatim into the new public `range_lines`, which additionally orders the range and clamps it to `doc_end()`. `Selection::range()` is already ordered and `set_selection` normalizes/clamps both carets, so a reachable selection never hits the new branches. The pre-existing kern-view selection (19), reveal (5), viewport (9) and kern-shell paint (10) suites pass unchanged.
- Expected: identical selection highlight geometry.
- Actual: identical for every reachable selection; the clamp only guards a hand-built out-of-bounds range.

### F-RR-003 - `PaintPlan.height`/`width` are now documented as the editor area, not the client area

- Severity: S4 (informational)
- Confidence: high
- Evidence: `windows/crates/kern-shell/src/paint.rs` field docs changed; `gdi.rs` fills the background to `plan.height` and draws the strip below it; `tests/randomized.rs:71` asserts `plan.height == viewport.height`. With the find bar closed, `viewport_height == client height`, so nothing changes; with it open the strip fills the remainder.
- Expected: no paint regression for the no-find case.
- Actual: no regression - the only in-repo consumer (`gdi.rs`) was updated consistently and every paint-plan invariant test passes.

### F-RR-004 - native scrollbar page shrinks with the strip while its track spans the full window

- Severity: S4 (host-only, cosmetic)
- Confidence: medium
- Evidence: `App::set_client_height` shrinks the editor viewport by the strip; `scroll_metrics` reports `page: viewport_height`; the `WS_VSCROLL` scrollbar is non-client and still spans the full client height beside the strip. `win32.rs` is GNU-target type-checked only (no Windows box in this project).
- Expected: the thumb roughly reflects the visible editor fraction.
- Actual: with the bar open the page is the editor viewport while the track includes the strip, so the thumb is slightly smaller than the track proportion implies. Cosmetic, no functional impact; defer to Windows bring-up.

No finding blocks the unit.

## Comparison table

Test counts are `#[test]` items per suite; baseline counts were read from `2694a6b` with `git show` (no checkout, no repo modification).

| Check | Baseline `2694a6b` | KU-win-021 tree | Result |
|---|---|---|---|
| kern-shell src unit tests (`file.rs` 12 + `paint.rs` 1) | 13 | 13 | pass |
| `kern-shell/tests/app.rs` | 6 | 6 | pass, file unchanged |
| `kern-shell/tests/editing.rs` | 18 | 18 | pass, file unchanged |
| `kern-shell/tests/encoding.rs` | 30 | 30 | pass, file unchanged |
| `kern-shell/tests/file_lifecycle.rs` | 20 | 20 | pass, file unchanged |
| `kern-shell/tests/find.rs` | 0 | 9 | pass, new suite |
| `kern-shell/tests/paint_plan.rs` | 10 | 10 | pass, file unchanged |
| `kern-shell/tests/randomized.rs` | 3 | 3 | pass, file unchanged |
| `kern-shell/tests/repro.rs` | 8 | 8 | pass, only the exhaustive `Effect` arm added (F-RR-001) |
| **kern-shell total** | **108** | **117** | **pass, +9** |
| kern-view src unit tests (`caret` 1, `history` 2, `input` 4) | 7 | 7 | pass |
| `kern-view/tests/commands.rs` | 14 | 14 | pass, file unchanged |
| `kern-view/tests/edit_roundtrip.rs` | 11 | 11 | pass, file unchanged |
| `kern-view/tests/find.rs` | 0 | 9 | pass, new suite |
| `kern-view/tests/motion_matrix.rs` | 19 | 19 | pass, file unchanged |
| `kern-view/tests/randomized.rs` | 3 | 3 | pass, file unchanged |
| `kern-view/tests/reveal.rs` | 5 | 5 | pass, file unchanged |
| `kern-view/tests/selection.rs` | 19 | 19 | pass, file unchanged |
| `kern-view/tests/undo_redo.rs` | 10 | 10 | pass, file unchanged |
| `kern-view/tests/viewport.rs` | 9 | 9 | pass, file unchanged |
| **kern-view total** | **97** | **106** | **pass, +9** |
| Full workspace | 578 passed + 1 ignored | 596 passed + 1 ignored, exit 0 | pass (+18), known kern-bench flake green this run |
| `windows/Cargo.toml`, `windows/Cargo.lock` | - | no change (`git status` clean for both) | pass |
| GNU-target check | - | exit 0 | pass |
| OWN-scope discipline | - | only `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, plus `.swarm/program.md` (orchestrator) and `.swarm/units/KU-win-021/**` | pass |

## Were any previous tests weakened?

No. `git status` shows exactly one modified pre-existing test file (`kern-shell/tests/repro.rs`), and its whole diff is the one exhaustive-match arm in F-RR-001. Every other test file is byte-identical to `2694a6b`; no test was deleted, renamed, ignored or had an assertion removed. The new suites only add coverage.

## Verdict

**pass-with-findings**

No regression blocks the unit: every previous kern-view and kern-shell suite passes with its assertions intact, the repro test change is compiler-forced exhaustive matching rather than a weakened assertion, the full workspace is green, the Cargo files are untouched, the GNU-target check passes, and the changes stay inside the OWN scope. All four findings are S4 informational: F-RR-001 answers the repro-test question, F-RR-002/F-RR-003 are semantics-preserving refactors with unchanged behavior, and F-RR-004 is a cosmetic host-only scrollbar detail to revisit at Windows bring-up.
