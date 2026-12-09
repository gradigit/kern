# KU-win-022 regression review

Role: REGRESSION REVIEWER (replace / replace-all)
Base: `11739a7` ("Add find bar with smart-case search (KU-win-021)")
Tree: working tree of `~/Projects/kern` (uncommitted KU-win-022 changes)
Date: 2026-12-10

## Verdict

**pass-with-findings** - no regression attributable to KU-win-022. The two findings are
informational (F-RR-001: the documented pre-existing `kern-bench` timing flake reproduced
under load; F-RR-002: the `key_from_vk` Alt-chord broadening is reasoned safe but host-only
and untested). All previous find/selection/editing suites pass with their assertions intact.

## Checks

| # | Check | Result |
|---|---|---|
| 1 | Previous tests pass, assertions intact, none weakened | PASS - no existing test file was modified (see below); all prior suites green |
| 2 | All previous suites pass (`--no-fail-fast`) | PASS - 46/47 targets ok; the one failure is the known `kern-bench` flake (F-RR-001), which passes on retry |
| 3 | No `Cargo.toml` / `Cargo.lock` change | PASS - `git diff` for both files is 0 lines; neither appears in `git status` |
| 4 | GNU-target check still passes | PASS - `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 |
| 5 | Scope: only OWN paths (+ orchestrator `program.md`) | PASS - all changed paths are `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `.swarm/units/KU-win-022/**` and `.swarm/program.md` |

## Findings

### F-RR-001 - `kern-bench` timing flake reproduced under load (pre-existing)

- **Severity:** S4 (informational; pre-existing, documented, excluded from Windows CI)
- **Confidence:** high
- **Evidence:**
  - Full run `.swarm/scratch/KU-win-022/regression-workspace-test.log`: 47 `test result` lines,
    633 passed, 1 failed. The failure is exactly
    `json_combines_with_save_and_compare_baseline` at `crates/kern-bench/tests/cli_contract.rs:156`
    (`assertion left == right failed: left: Some(1), right: Some(0)` - the variance-gate exit code).
  - First isolated rerun (`regression-kern-bench-rerun.log`) failed again; second isolated rerun
    (`regression-kern-bench-rerun2.log`) passed in 24.36 s.
  - `.swarm/program.md:11` already records this test as timing-flaky under load.
  - `windows/crates/kern-bench/Cargo.toml` depends only on `kern-core`, `ropey`, `serde`,
    `serde_json`, `sha2` - not on `kern-view` or `kern-shell`; `git status` shows `kern-bench`
    untouched by this unit.
  - Machine load average was 13.06 on 16 cores during the run.
- **Expected:** `cargo test --workspace --no-fail-fast` fully green.
- **Actual:** the known flaky variance-gate test failed under external load, then passed on retry;
  no other target failed. Not attributable to KU-win-022.

### F-RR-002 - `key_from_vk` now translates Alt-only chords; new path is host-only and untested

- **Severity:** S4 (informational)
- **Confidence:** high that behavior is unchanged outside the find bar; medium in real Windows
  runtime behavior (the host has never run on Windows).
- **Evidence:**
  - `windows/crates/kern-shell/src/win32.rs`: `key_from_vk(vk, shortcut: bool)` became
    `key_from_vk(vk, modifiers)` with `let shortcut = modifiers.ctrl ^ modifiers.alt;`. Ctrl-only
    and AltGr (Ctrl+Alt) chords behave exactly as before; Alt-only chords (`VK_H`, `VK_R`, and the
    other letters) are now translated to `Key::Char(..)` + Alt and dispatched.
  - No double insert: `shell_shortcut` returns `None` unless Ctrl is held without Alt
    (`app.rs:1975-1978`); `keymap` returns `None` whenever Alt is set (`kern-view/src/input.rs:130-133`);
    the Win32 host handles `WM_CHAR` but not `WM_SYSCHAR` (`win32.rs`), so Alt+letter produces no text.
  - With the find bar open the event is routed to `handle_find_key`, which handles Alt+R/Alt+A;
    other Alt chords are swallowed as before.
  - `win32.rs` has no unit tests, so this host change is type-checked only (matches the build
    report's "only type-checked" section).
- **Expected:** pre-existing key handling is unchanged.
- **Actual:** unchanged by code-path analysis; the only functional delta is the intended Alt+R /
  Alt+A handling inside the find bar. Recorded so a Windows bring-up knows to exercise it.

## No-weakening evidence

- `git status --porcelain` lists only two **new** test files
  (`windows/crates/kern-view/tests/replace.rs`, `windows/crates/kern-shell/tests/replace.rs`);
  every pre-existing test file is byte-identical to HEAD (no `M`, `D` or `R` entries).
- Per-file `#[test]` counts at HEAD vs the working tree are identical for all pre-existing files;
  the only deltas are the two new files (+14 kern-view, +12 kern-shell).
- The previously existing suites all pass in the full log, including the ones closest to this
  unit: `kern-shell/tests/find.rs` 18, `kern-view/tests/find.rs` 12,
  `kern-view/tests/selection.rs` 19, `kern-shell/tests/editing.rs` 18, `kern-shell/tests/repro.rs` 8,
  `kern-shell/tests/paint_plan.rs` 10, `kern-shell/tests/app.rs` 6, all `randomized.rs` suites.
- The one ignored test (`kern-core/tests/spec_conformance.rs:1527`, golden regenerator) is
  pre-existing and unchanged.

## Comparison table (test functions per crate, HEAD vs working tree)

| Crate | HEAD (`11739a7`) | Worktree | Delta |
|---|---:|---:|---:|
| kern-bench | 62 | 62 | 0 |
| kern-core | 231 | 231 | 0 |
| kern-layout | 81 | 81 | 0 |
| kern-shell | 126 | 138 | +12 (new `tests/replace.rs`) |
| kern-view | 109 | 123 | +14 (new `tests/replace.rs`) |
| **Total** | **609** | **635** | **+26** |

Full workspace run: 633 passed, 1 failed (F-RR-001), 47 result lines. The failed test passed on
retry, so every suite is green; the counts match the build report's kern-view 123 / kern-shell 138.

## Artifacts

- `.swarm/scratch/KU-win-022/regression-workspace-test.log`
- `.swarm/scratch/KU-win-022/regression-kern-bench-rerun.log`
- `.swarm/scratch/KU-win-022/regression-kern-bench-rerun2.log`
- `.swarm/scratch/KU-win-022/regression-check-gnu.log`
