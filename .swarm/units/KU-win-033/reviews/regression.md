# KU-win-033 regression review

- Unit: KU-win-033 - command palette (registry, exhaustive dispatch, Ctrl+Shift+P)
- Role: regression reviewer (subagent)
- Baseline: `52afe65` "Add outline overlay with heading jumps (KU-win-032)" (accepted)
- Tree under review: baseline + uncommitted KU-win-033 changes in `windows/crates/kern-shell`
- Environment: Linux host, headless (`MockMetrics`); Windows side type-checked through the GNU target only
- Date: 2026-12-12

## Findings

None. No regressions were found (`F-RR`: no entries).

The one user-visible shortcut change - Ctrl+Shift+P now opens the command palette
instead of quick open - is the unit's intended, documented feature (brief AC-3,
`app.rs` module docs, `tests/commands.rs::the_shortcut_table_routes_ctrl_shift_p_to_the_palette`),
not a regression.

## Checks

### 1. Previous tests still pass with assertions intact; none weakened

- No tracked test file changed: `git diff --name-only 52afe65` lists only
  `windows/crates/kern-shell/src/{app,gdi,lib,overlay,paint}.rs` (plus the
  orchestrator's `.swarm/program.md`). `windows/crates/kern-shell/tests/**`
  (including `tests/common/`) is unchanged.
- No `#[test]` was removed from any tracked file (`git diff 52afe65 | grep '^-.*#\[test\]'`
  is empty).
- The only new tests are the untracked `src/commands.rs` unit module (5 tests) and
  `tests/commands.rs` (10 tests).
- Cross-check against the baseline count: KU-win-032's reconciliation records
  1,025 passing tests; this run reports 1,040 = 1,025 + exactly the 15 new ones.
  A dropped existing test would break that arithmetic.

### 2. Quick open and outline behavior preserved

- `tests/quick_open.rs`: 25/25 pass, file unchanged since baseline.
- `tests/outline.rs`: 23/23 pass, file unchanged since baseline.
- The Picker refactor is additive: `PickerKind::Commands` and
  `AcceptAction::Run(Action)` are new arms; the `Files`/`Outline` arms of
  `accept_action`, `empty_message`, `footer` and `overlay_accept` are unchanged
  (`git diff` of `overlay.rs` is doc-only; `paint.rs`/`gdi.rs` doc-only).
- Shortcut table (`shell_shortcut`, verified in source and by test):
  Ctrl+P -> `QuickOpen`, Ctrl+Shift+O -> `Outline`, Ctrl+Shift+P -> `Commands`
  (the Shift arm precedes the plain Ctrl+P arm; Alt is never a chord).
- Win32 path: `key_from_vk(VK_P, ctrl+shift)` yields `Key::Char('p')` with the
  ctrl+shift modifiers, `shell_shortcut` maps it to `Commands`, and `WM_CHAR`
  swallows the chord (`ctrl ^ alt`), so no double dispatch. `win32.rs` needed no
  change; this is type-checked only (no Windows host here), same as before.

### 3. Goldens changed only deliberately

- `git diff 52afe65 -- windows/crates/kern-shell/tests/golden` is empty: no
  golden was touched.
- `tests/paint_plan_golden.rs`: 2 passed, 2 ignored (the pre-existing
  regeneration helpers). The palette adds a page, not a new paint shape, so no
  existing golden is invalidated.

### 4. All previous suites pass

`cd windows && cargo test --workspace --no-fail-fast`:

- 68 test targets, **1,040 passed, 0 failed, 4 ignored**, exit 0.
- kern-shell: 95 unit (5 new in `commands.rs`) + 10 integration in
  `tests/commands.rs`.
- Known flake: the documented `kern-bench cli_contract` timing flake
  (`json_combines_with_save_and_compare_baseline`, `.swarm/program.md:11`)
  passed in this run. `kern-bench` does not depend on `kern-shell`.

### 5. Cargo.toml / Cargo.lock unchanged

- `git diff 52afe65 -- windows/Cargo.toml windows/Cargo.lock` is empty. The
  palette adds no dependency.

### 6. GNU-target check still passes

- `cargo check --workspace --target x86_64-pc-windows-gnu`: exit 0
  (the pre-existing "no `windres` resource compiler" warning only).
- Also re-verified: `cargo clippy --workspace --all-targets -- -D warnings`
  exit 0; the same on the GNU target exit 0; `cargo fmt --all -- --check`
  exit 0; `cargo build --release` exit 0.

### 7. Scope: only OWN paths modified

| Path | Kind | Scope |
|---|---|---|
| `windows/crates/kern-shell/src/app.rs`, `gdi.rs`, `lib.rs`, `overlay.rs`, `paint.rs` | modified | OWN (kern-shell) |
| `windows/crates/kern-shell/src/commands.rs` | new | OWN (kern-shell) |
| `windows/crates/kern-shell/tests/commands.rs` | new | OWN (kern-shell) |
| `.swarm/units/KU-win-033/{brief,plan}.md`, `build/report.md`, `refinement/ideas.md`, this review | new | unit artifacts |
| `.swarm/program.md` | modified | orchestrator (allowed) |

No other tracked path differs from the baseline. `windows/.swarm/` shows as
untracked, but it predates this unit (contents are scratch logs/probes from
KU-win-011..030; latest mtime 2026-12-11 14:34, none dated 2026-12-12) and is
not attributable to KU-win-033.

## Comparison table

| Area | Baseline (52afe65 / KU-win-032) | KU-win-033 tree | Result |
|---|---|---|---|
| Workspace tests | 1,025 passed (KU-win-032 reconciliation) | 1,040 passed, 0 failed, 4 ignored | PASS - +15 new, none lost |
| Quick open suite | 25 tests | 25 tests, unchanged file, pass | PASS |
| Outline suite | 23 tests | 23 tests, unchanged file, pass | PASS |
| Golden files | - | byte-identical (no diff) | PASS |
| `windows/Cargo.toml` / `Cargo.lock` | - | no diff | PASS |
| GNU `cargo check` | pass | pass (pre-existing windres warning) | PASS |
| Clippy host / GNU, fmt, release build | pass | pass | PASS |
| Ctrl+P | quick open | quick open | PASS |
| Ctrl+Shift+O | outline | outline | PASS |
| Ctrl+Shift+P | quick open (Shift not distinguished) | command palette | INTENDED (brief, documented) |
| Scope | - | OWN paths + orchestrator `program.md` | PASS |

## Notes (not findings)

- `Quit` from the palette goes through the `WM_CLOSE` path
  (`request_close`), so a dirty document gets `Effect::ConfirmClose` instead of
  a silent discard; a clean one gets `Effect::Close`. The `Event::Close`
  refactor is behavior-identical to the old inline arm.
- The palette's rows are a snapshot of availability while the page stays open
  (documented limitation in `build/report.md`); it does not affect quick open
  or the outline, which rebuild their rows on open.
- `.swarm/units/KU-win-033/refinement/ideas.md` is advisory ("Nothing here is
  committed scope") and describes follow-up work, not pending fixes to this
  tree.
- The known `kern-bench` timing flake may fail under load on a rerun; it is
  pre-existing and unrelated to `kern-shell`.

## Verdict

**pass** - all seven regression checks pass; existing tests and goldens are
intact, quick open and the outline are unchanged, all suites pass on the final
tree, and the only shortcut behavior change (Ctrl+Shift+P) is the unit's
intended, documented feature.
