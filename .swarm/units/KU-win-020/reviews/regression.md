# KU-win-020 regression review

- Role: regression reviewer (subagent)
- Unit: KU-win-020 (file fidelity M2: encoding + line endings)
- Repository: `~/Projects/kern` @ `02d134e` + working-tree changes
- Date: 2026-12-09
- Scope reviewed: `windows/crates/kern-shell/**` changes plus the `.swarm` unit artifacts.
- Method: diffed every changed test against `02d134e`, counted tests per suite,
  ran the full Windows workspace suite with `--no-fail-fast`, re-ran the one
  failing test alone, and ran the release build, host/GNU clippy, GNU check and
  fmt.

## Commands and outcomes (from `windows/`)

| Command | Outcome |
|---|---|
| `cargo test --workspace --no-fail-fast` | 43 suites: 569 passed, **1 failed**, 1 ignored, exit 101. The single failure is the known `kern-bench` timing flake (F-RR-001); every other suite is green. |
| `cargo test -p kern-bench --test cli_contract json_combines_with_save_and_compare_baseline` | 1 passed, 0 failed (24.66 s) - the flake passes alone. |
| `cargo build --release` | exit 0 |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | exit 0 |
| `cargo fmt --all -- --check` | clean |

The full-run log is kept at `.swarm/scratch/KU-win-020/regression-cargo-test.log`
(git-ignored scratch).

## Findings

### F-RR-001 - kern-bench variance-gate test flakes under full-workspace load

- Severity: S4 (informational; known pre-existing flake)
- Confidence: high
- Evidence: `crates/kern-bench/tests/cli_contract.rs:156` (`json_combines_with_save_and_compare_baseline`, a `--max-cv` variance-gate test) panicked once during the parallel full-workspace run. Re-run alone: pass in 24.66 s. `git status` shows no changes under `windows/crates/kern-bench`; the unit does not touch it.
- Expected: full-workspace run green.
- Actual: one transient failure in a timing-sensitive benchmark test, green on re-run.
- Disposition: per the task instructions this known flake is excluded from the aggregate; it is not a regression of this unit and does not mask other suites (`--no-fail-fast` was used, all 42 other suites ran and passed).

### F-RR-002 - Invalid-UTF-8/binary files now open instead of being refused

- Severity: S3 (moderate; brief-mandated and documented, guard recommended later)
- Confidence: high
- Evidence: at `02d134e`, `App::open_path` used `std::fs::read_to_string`, so non-UTF-8 bytes returned an `io::Error` and no document opened. Now it uses `std::fs::read` + `decode`, whose Latin-1 fallback never fails (`windows/crates/kern-shell/src/encoding.rs`). The build report lists "Binary files are not refused" as a limitation; the brief's AC-3 explicitly requires the Latin-1 fallback.
- Expected (before): open of invalid UTF-8 fails with an error; the file cannot be edited or saved.
- Actual: the file opens as Latin-1 mojibake; a later save rewrites it (line endings normalized; encoding may change for non-Latin-1 edits). A user who opens and saves a binary file can corrupt it.
- Disposition: not a test regression (no lifecycle test covered the old error path), and it is the direct consequence of the brief. Recommend the binary/NUL guard the report already names as a separate product decision before this ships to users.

### F-RR-003 - `App::open_text` now normalizes line endings

- Severity: S4 (informational API semantics change)
- Confidence: high
- Evidence: `open_text` previously installed the passed text verbatim; it now runs `normalize_line_endings` and records the detected style (documented on the method). Only test callers exist in-repo (`tests/editing.rs:415` passes `"b"`, unaffected); the Win32 host never calls it.
- Expected: text is installed as given.
- Actual: buffer text is LF and the dominant style is remembered for save. Consistent with `open_path`; no in-repo caller is affected.

No finding blocks the unit.

## Comparison table

Test counts are `#[test]` items per suite; baseline counts were read from
`02d134e` with `git show` (no checkout, no repo modification).

| Check | Baseline `02d134e` | KU-win-020 tree | Result |
|---|---|---|---|
| kern-shell unit tests (`src/file.rs` + `src/paint.rs`) | 12 (11 + 1) | 13 (12 + 1) | pass, +1 |
| `tests/app.rs` | 6 | 6 | pass, assertions adapted and contents pinned |
| `tests/editing.rs` | 18 | 18 | pass, file unchanged |
| `tests/file_lifecycle.rs` | 20 | 20 | pass, save effects now pinned where exact |
| `tests/paint_plan.rs` | 10 | 10 | pass, file unchanged |
| `tests/randomized.rs` | 3 | 3 | pass, file unchanged |
| `tests/repro.rs` | 8 | 8 | pass, save effects now pinned where exact |
| `tests/encoding.rs` | 0 | 22 | pass, new suite |
| kern-shell total | 77 | 100 | pass |
| Full workspace | - | 569 pass + 1 known flake + 1 ignored | pass excluding F-RR-001 |
| `windows/Cargo.toml`, `windows/Cargo.lock` | - | no change (`git status`/`git diff` empty) | pass |
| GNU-target check | - | exit 0 | pass |
| OWN-scope discipline | - | only `windows/crates/kern-shell/**` plus `.swarm/program.md` (orchestrator) and `.swarm/units/KU-win-020/**` | pass |

## Were the updated tests weakened?

No. Every removed assertion line in the test diff was one of the old
`Effect::Save(path)` shapes (6 lines total), and each was replaced by either:

- the same path assertion (`matches!(effect, Effect::Save { path: saved, .. } if saved == &path)`) - equivalent strength, since the old variant carried no contents; or
- a stricter exact equality that now pins both the path **and** the encoded bytes (`contents: b"xabc".to_vec()`, `b"alpha!?\nbeta\n".to_vec()`).

No test was deleted or renamed, and no assertion was dropped. The
`save_as_during_a_pending_save_waits_for_the_write` negative check
(`no second write before the first confirms`) is preserved.

## Verdict

**pass-with-findings**

No regression blocks the unit: all KU-win-018 lifecycle tests still pass,
every updated assertion is equivalent or stronger, the previous shell suites
are intact and green, the Cargo files are untouched, the GNU-target check
passes, and the changes stay inside the OWN scope. F-RR-001 is the known
external kern-bench flake, F-RR-002 is an accepted, brief-mandated behavior
change worth a later binary guard, and F-RR-003 is informational.
