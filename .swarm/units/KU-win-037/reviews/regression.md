# KU-win-037 regression review

Role: regression reviewer (subagent).
Tree: `ed24251` (KU-win-036) + uncommitted KU-win-037 changes (dirty working tree).
Scope reviewed: `windows/crates/kern-shell/**`, `windows/scripts/package-windows.ps1`,
`windows/BRING-UP.md`, `windows/USAGE.md`, `windows/README.windows.md`, `.swarm/program.md`.
Evidence log: `.swarm/scratch/KU-win-037/regression-reviewer-test.log` (fresh full run).

Severity legend: S1 blocker · S2 major · S3 moderate · S4 minor/nit.

## Findings

### F-RR-001 - The `RUST_BACKTRACE=1` hint promises a backtrace the installed hook never prints
- **Severity**: S3
- **Confidence**: High
- **Evidence**:
  - `windows/crates/kern-shell/src/panic_hook.rs` (`report_panic`, lines 154-178) never captures or prints a backtrace; it formats message + location + hint only.
  - `install_panic_hook` (lines 187-200) replaces the process hook with `std::panic::set_hook` and deliberately does not chain the previous/default hook (documented at lines 13-16). The standard hook is the thing that prints a backtrace when `RUST_BACKTRACE` is set, so it no longer runs.
  - The record's own hint (`panic_hook.rs:113`) and `windows/USAGE.md:125-126` ("Set `RUST_BACKTRACE=1` and run from a terminal for a full backtrace") say the backtrace is available.
  - Reproduced: `RUST_BACKTRACE=1 cargo test --test panic_hook` prints `panic at ...: boom 37` and `hint: set RUST_BACKTRACE=1 ...`, but no backtrace.
- **Expected**: either the hook captures a backtrace when `RUST_BACKTRACE` is set (`std::backtrace::Backtrace::force_capture()`), or the hint and `USAGE.md` state honestly that the custom hook does not print one.
- **Actual**: the advice is printed but has no effect; compared with the default hook this also loses the backtrace that console/debug runs had before the unit.

### F-RR-002 - Panic-hook test scratch directories are PID-keyed only, so a stale log can fail the exact-content assertions
- **Severity**: S4
- **Confidence**: High (latent flake, not observed in this run)
- **Evidence**:
  - `windows/crates/kern-shell/src/panic_hook.rs:293-299` and `windows/crates/kern-shell/tests/panic_hook.rs:13-19` build `.swarm/scratch/KU-win-037/panic-hook[-append]-<pid>` with no per-invocation counter and no cleanup.
  - `appending_creates_the_directory_and_never_truncates` asserts exact equality (`"first\nsecond\n"`); `the_hook_logs_shows_and_installs_once` asserts `count("panic at") == 1`. A leftover `panic.log` in a reused-PID directory would break both.
  - The existing settings/settings-sheet tests avoid exactly this with an `AtomicU64` counter in their scratch-dir helper.
- **Expected**: a unique directory per test invocation (or truncation before use).
- **Actual**: PID-only naming; correct in practice almost always, but a rerun under PID reuse would fail spuriously.

### F-RR-003 - CI workflow comment still says the zip contains `README.md`
- **Severity**: S4 (informational; follow-up outside this unit)
- **Confidence**: High
- **Evidence**: `.github/workflows/windows.yml:55-56` comment: "LICENSE, README.md and USAGE.md". After this unit the zip stages `README.windows.md` (`windows/scripts/package-windows.ps1:124`).
- **Expected**: the comment names the shipped file.
- **Actual**: stale comment. `.github/` is outside the unit's OWN scope (DENY), so the builder correctly did not touch it; it needs a follow-up change by whoever owns CI.

### F-RR-004 - `sheet_value_helpers_match_the_painted_rows` hardcodes `custom_installed = false`
- **Severity**: S4 (informational)
- **Confidence**: High
- **Evidence**: `windows/crates/kern-shell/tests/settings_sheet.rs:1222-1231` passes `false` rather than deriving it from the app. The app in that test installs no custom palette, so the assertion is correct today, and the `true` branch is covered by the new `custom_theme_values_name_the_fallback_until_a_palette_is_installed` unit test. If the test ever installs a palette, it would silently compare against the wrong branch.
- **Expected**: derive the flag from app state (or comment why `false` is the app's state).
- **Actual**: literal `false`.

No regression findings: no previous test was weakened or removed, no golden changed, no unintended runtime behavior change was found.

## Comparison table

| Check | Baseline (036, `ed24251`) | Current (037) | Result |
|---|---|---|---|
| Full suite (`cargo test --workspace --no-fail-fast`) | 1,151 passed, 0 failed (036 reconciliation) | 1,165 passed, 0 failed, 0 ignored, 76 binaries | pass (+14 new tests) |
| Known flake `kern-bench cli_contract` | documented flake under load | did not occur in this run | pass |
| Golden files | unchanged | unchanged (no golden file modified) | pass |
| Removed assertion lines in diff | - | 6 lines, all replaced: 4 `value(...)` calls gain the new `false` parameter with identical expected strings, `for_choice(Custom)` oracle LIGHT→DARK (intended), `value(...)` in one helper test gains `false` | pass (no test weakened) |
| Seeded oracles | `expected_palette(Custom)` = LIGHT | DARK (matches the intended fallback) | pass (deliberate) |
| `windows/Cargo.toml` / `Cargo.lock` | unchanged | unchanged (no new dependencies) | pass |
| GNU target `cargo check --workspace --target x86_64-pc-windows-gnu` | passes (windres warning) | passes (same pre-existing windres warning) | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean | clean | pass |
| `cargo fmt --all -- --check` | clean | clean | pass |
| `cargo build --release` | succeeds | succeeded in the unit's own gate log (not re-run here; tests build the same code) | pass |
| Scope | kern-shell + `.swarm` | 11 modified files: kern-shell src/tests, `windows/scripts`, `windows/BRING-UP.md`, `.swarm/program.md` (allowed); untracked `windows/USAGE.md`, `windows/README.windows.md`, new tests/src under kern-shell. `windows/.swarm/` predates the unit (files from KU-win-021/030/034). | pass |

## Runtime behavior check

- `Palette::for_choice(Custom)`: LIGHT → DARK. Intended (AC-3, brief: "falls back to a defined palette (Dark)").
- `Palette::for_choice_with(Custom, custom)`: uses the installed palette, else DARK; built-in choices ignore `custom` entirely (unchanged for Light/Dark/HighContrast).
- `App::set_palette` now also remembers the palette (`custom_palette`), so returning to `Custom` restores it. Intended per the plan; built-in themes still replace the painted palette and emit `Effect::SetPalette` exactly as before.
- `with_config` / `SettingsChanged` resolve through `for_choice_with`; the only behavior deltas are for `Custom` (the stale-palette case is gone). The Win32 host's startup palette (`win32.rs:778`, `for_choice(config.theme)`) now agrees with the app's fallback instead of diverging.
- Panic hook: one `std::panic::set_hook` at `run()` startup; normal execution is unaffected. The only behavior concern is F-RR-001 (backtrace hint).

## Verdict

**pass-with-findings**

All regression gates pass (suite, goldens, Cargo manifests, GNU target, clippy, fmt, scope). One S3 finding (F-RR-001: unfulfilled backtrace promise) and three S4 observations (F-RR-002 test hygiene, F-RR-003 stale CI comment, F-RR-004 hardcoded test flag); none blocks acceptance of the unit, but F-RR-001 should be fixed (capture the backtrace or correct the hint and `USAGE.md`) in this unit or the next.
