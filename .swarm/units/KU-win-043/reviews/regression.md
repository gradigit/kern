# KU-win-043 regression review

Role: regression reviewer (subagent).
Tree: `HEAD` is `0d16485` (docs-only: `wiki/windows-bring-up.md`) on top of `92a322b` (KU-win-042);
the KU-win-043 changes are uncommitted in the working tree. `92a322b` is the code baseline.
Scope reviewed: `windows/crates/kern-shell/**` (src, examples, tests), `windows/LIMITATIONS.md`,
`.swarm/program.md` (orchestrator). `windows/Cargo.toml` and `windows/Cargo.lock` are untouched.
Evidence logs: `.swarm/scratch/KU-win-043/` (`test-default.log`, `test-no-uia.log`, `clippy-host.log`,
`clippy-gnu.log`, `build-release.log`). The Windows-native evidence is the recorded log
`.swarm/units/KU-win-043/build/gates/windows-test-shell-lib.log` plus `build/uia-probe.log`; no
Windows host is registered in this review environment, so those could not be re-run here.

Severity legend: S1 blocker · S2 major · S3 moderate · S4 minor/nit.

## Findings

### F-RR-001 - `dispatch` raises UIA events while it still holds the `&mut Host` borrow
- **Severity**: S4 (latent; no observed failure)
- **Confidence**: Low
- **Evidence**:
  - `windows/crates/kern-shell/src/win32.rs:934-946`: `with_host(hwnd, |host| { let effects = host.app.handle(event); host.a11y.after_event(&host.app); effects })`; `with_host` (`win32.rs:920-931`) hands out `&mut Host` for the duration of the closure.
  - `windows/crates/kern-shell/src/uia.rs:204-222`: `after_event` publishes the snapshot and calls `UiaRaiseAutomationEvent` (focus/selection/text) through COM.
  - The file's own rule for effects (`apply_effects` doc comment, `win32.rs:950-953`): "no borrow of the host is held across an effect that pumps messages", with each arm taking what it needs before the blocking call.
- **Expected**: the event raise happens after the `with_host` closure returns (the `A11yChanges` can be computed inside), so a synchronous COM callback cannot re-enter `wndproc` and derive a second `&mut Host` from the same pointer.
- **Actual**: the borrow is held across the COM calls. The provider callbacks themselves only read the shared `A11ySnapshot` (so a direct callback is safe), and UIA event delivery is normally asynchronous; the aliasing needs an in-process client handler that synchronously sends a message to the same HWND while handling the event. Not demonstrated - hence low confidence - but the failure mode would be UB rather than a panic, and the fix is small.

## Comparison table

| Check | Baseline | Current (KU-win-043) | Result |
|---|---|---|---|
| Full suite, Linux host (`cargo test --workspace --no-fail-fast`) | 1,258 passed (KU-win-042 reconciliation) | **1,270 passed, 0 failed, 0 ignored**, exit 0 (my run; matches the build report) | pass (+12: exactly the new `a11y` tests) |
| Known flake `kern-bench cli_contract` | timing-flaky under load (program.md backlog) | did not occur in this run | pass |
| Test functions removed/weakened | - | none: `git diff` touches no test code and deletes no test lines (only a LIMITATIONS sentence, an import list and one dispatch line). Name diff vs the KU-win-042 intermediate log shows only that unit's own image-test renames, nothing lost by this unit | pass |
| `kern-shell` tests with `uia` OFF (`cargo test -p kern-shell --no-default-features --no-fail-fast`) | 588 tests (UIA tests are Windows-only) | **588 passed, 0 failed**, exit 0; 12 `a11y` tests still run, 0 `uia` tests | pass (unchanged) |
| Host check with `uia` OFF (`cargo check -p kern-shell --no-default-features`) | passed | exit 0 | pass |
| GNU-target check, `uia` ON (`cargo check --workspace --target x86_64-pc-windows-gnu`) | passed with the pre-existing `windres` warning | exit 0, same warning | pass |
| GNU-target check, `uia` OFF (`cargo check -p kern-shell --no-default-features --target x86_64-pc-windows-gnu`) | passed | exit 0, same warning | pass |
| Release build (`cargo build --release`) | passed | exit 0 | pass |
| Clippy `-D warnings` (host and GNU target) | clean | exit 0 both (my runs) | pass |
| `cargo fmt --all -- --check` | clean | exit 0 | pass |
| Native Windows suite (`cargo test -p kern-shell --lib --release`, recorded) | 158 native tests (old LIMITATIONS line) | **175 passed, 0 failed, 1 ignored** (pre-existing DirectWrite recording probe); 17 of them are `a11y`/`uia` (12 + 5) | pass on the recorded log; not re-run here (no Windows host) |
| `WM_GETOBJECT` flow | every object id fell through to `DefWindowProcW` | with `uia` ON, only `lparam == UiaRootObjectId` (-25) is answered with `UiaReturnRawElementProvider`; every other id (e.g. MSAA `OBJID_CLIENT`) still reaches `DefWindowProcW`. With `uia` OFF the arm is exactly `DefWindowProcW`, identical to the old fallthrough | pass |
| Panics in the new production paths | - | none: no `unwrap`/`expect`/`panic!` in `a11y.rs`/`uia.rs` outside tests; snapshot locks recover poison; offsets are clamped to char boundaries; failure policy is `Error::empty()` (S_OK, null) or ignored event errors | pass |
| `Cargo.lock` | unchanged since KU-win-042 | **unchanged** (features do not alter the lock; no new packages) | pass |
| `Cargo.toml` | - | only `kern-shell/Cargo.toml` adds `[features] default = ["uia"]` enabling `windows/Win32_UI_Accessibility`, `Win32_System_Ole`, `Win32_System_Variant`; `windows/Cargo.toml` untouched | pass |
| Scope (OWN paths + orchestrator `program.md`) | - | modified: `.swarm/program.md` (orchestrator), `windows/LIMITATIONS.md`, `kern-shell/Cargo.toml`, `lib.rs`, `win32.rs`; new: `kern-shell/src/a11y.rs`, `src/uia.rs`, `examples/uia_probe.rs`, `.swarm/units/KU-win-043/**`. `windows/.swarm/` is pre-existing untracked scratch (mtimes before the unit start). No DENY path touched | pass |

Cross-checks on the recorded evidence: the native count rose by exactly 17 (12 `a11y` + 5 `uia`),
the Linux count rose by exactly 12 (`a11y` only, because `uia` is `cfg(windows)`), and the probe log
shows the document text, Value pattern, selection/caret offsets (0 → 4 after four RIGHT, 4..6
selection `"A "`, caret 5 after typing, back to 4 after undo) matching the build report's table.
The managed-client range crash is documented as a .NET client bug with an upstream issue and a
client-side stack, while the native `IUIAutomation` probe works on the same ranges.

## Verdict

**pass-with-findings**

No regression was found: the full Linux suite (1,270 passed), the `uia`-off host and GNU checks,
the GNU-target check, clippy on both targets, fmt and the release build all pass, no existing test
was removed or weakened, the lockfile is unchanged, `WM_GETOBJECT` only intercepts the UIA root id
(and is the old fallthrough when the feature is off), and the scope is clean. The single S4
finding (F-RR-001) is a low-confidence latent borrow-across-COM-call hazard, non-blocking. The
Windows-native suites and the UIA probe are accepted on the recorded logs, which are internally
consistent with the reported counts; they could not be independently reproduced in this review
environment.
