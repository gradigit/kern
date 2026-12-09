# KU-win-017 regression review - `kern-shell` M0

- **Reviewer:** regression-reviewer subagent
- **Baseline commit:** `545cc78` (KU-win-016, "Wire incremental layout into the view")
- **Working tree:** KU-win-017 changes (uncommitted)
- **Date:** 2026-12-09
- **Environment:** Linux, rustc 1.94.0, `x86_64-pc-windows-gnu` target installed, no linker/Wine
- **Method:** every gate was re-run in the working tree, and the baseline was
  re-established from a pristine `git archive HEAD` copy in
  `.swarm/scratch/KU-win-017/baseline` (own `CARGO_TARGET_DIR`) so test counts
  are compared like-for-like rather than trusted from the build report.

## Findings

### F-RR-001 - Workspace MSRV metadata is now internally inconsistent

- **Severity:** S4 (informational)
- **Confidence:** high
- **Evidence:** `windows/Cargo.toml` still declares
  `[workspace.package] rust-version = "1.71.1"`, while
  `windows/crates/kern-shell/Cargo.toml:5-6` overrides it with
  `rust-version = "1.85"`. `cargo metadata --locked --no-deps` confirms:
  `kern-shell 1.85`, every other member `1.71.1`.
- **Expected vs actual:** expected the workspace-level MSRV claim to stay true
  (or the bump to be called out in the unit report); actual is a silent
  effective workspace MSRV of 1.85 - `cargo build --workspace` on Rust < 1.85
  fails on `kern-shell` even on non-Windows hosts where `windows-sys` is not
  compiled. Only a comment in the crate manifest explains it; the build report
  does not mention it.
- **Impact:** none on this environment (1.94). Non-blocking metadata hygiene.

No other findings. Test scratch files under
`windows/crates/kern-shell/target/tmp/` are written via `CARGO_TARGET_TMPDIR`,
stay inside the repo (not `/tmp`) and are gitignored by `windows/.gitignore`
(`/target`), so they are not tracked and not a scope issue.

## Comparison table

| # | Check | Expected | Baseline (`545cc78`) | Working tree | Result |
|---|---|---|---|---|---|
| 1 | `kern-view` changes additive | new module/export only, no existing behavior or test touched | - | `git diff`: `lib.rs` +2 lines (`mod input;`, `pub use input::{keymap, Key, KeyAction, KeyEvent, Modifiers};`); `input.rs` is a new file; no existing test modified | pass |
| 2 | Previous suites still pass, counts unchanged except new shell tests | identical test names/results for kern-core, kern-layout, kern-view, kern-bench | 32 binaries, 447 passed + 1 ignored | 32 binaries, 450 passed + 1 ignored; name diff is exactly the 3 new `input::tests::*` tests; 0 removed/renamed | pass |
| 3 | `Cargo.lock` changes additive | only `windows-sys` and its tree | - | diff has only additions: `kern-shell`, `windows-link 0.101.0`, `windows-sys 0.101.0`; `grep '^-'` on the diff returns nothing (no version churn) | pass |
| 4 | Workspace membership; `cargo metadata --locked` | `kern-shell` is a member | - | members = kern-bench, kern-core, kern-layout, kern-shell, kern-view; `cargo metadata --locked` exit 0 | pass |
| 5 | `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 | - | exit 0, `Finished dev profile` | pass |
| 6 | Scope: only OWN paths (+ orchestrator `program.md`) | no other tracked changes | - | modified: `.swarm/program.md` (orchestrator), `windows/Cargo.lock`, `windows/Cargo.toml`, `windows/crates/kern-view/src/lib.rs`; untracked: `.swarm/units/KU-win-017/`, `windows/crates/kern-shell/`, `windows/crates/kern-view/src/input.rs`; nothing else | pass |

### Test counts

| Suite group | Baseline | Working tree | Delta |
|---|---|---|---|
| Previous crates (32 binaries: kern-core, kern-layout, kern-view, kern-bench) | 447 passed, 1 ignored | 450 passed, 1 ignored | +3 (`input::tests::binding_table`, `every_key_and_modifier_combination_is_defined`, `shift_tab_outdents_and_tab_indents`) |
| `kern-shell` (6 binaries) | absent | 11 passed | +11 |
| Full workspace (38 binaries) | 447 passed, 1 ignored | 461 passed, 1 ignored | +14, 0 failures |

The full-workspace run was re-executed here (`cargo test --workspace`, exit 0);
it matches the build report's 38 suites / 0 failures and the committed
`build/logs/test-workspace.log`.

## Verdict

**pass-with-findings** - all six regression checks pass; the only finding is
F-RR-001 (S4, MSRV metadata), which is non-blocking.
