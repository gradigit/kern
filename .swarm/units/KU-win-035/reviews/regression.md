# KU-win-035 regression review

Unit: DirectWrite pure half (KU-win-035). Baseline: `0002600` (KU-win-034 accepted).
Reviewer: regression reviewer. Scope of this review: no behavioral regression of the existing
layout/metrics/replay paths, no weakened tests, no dependency or scope drift.

## Findings

None. Every check below passed on a fresh rerun of the suite in this checkout
(`.swarm/scratch/KU-win-035/regression-test.log`).

Observations that are not findings (documented, non-regressive):
- `windows/.swarm/` is untracked in `git status`, but it is pre-existing scratch from earlier
  units (KU-win-011/021/023/027/030/034, mtimes 2026-12-08 .. 2026-12-12 07:05), older than this
  unit's gates (07:47+). It was not created by KU-win-035.
- `CachingMetrics` FIFO is now shared across styles, so a hot style can evict a cold one. The
  report documents this as a limitation/open question; it is not a regression of the
  pre-style behavior (single-style FIFO is unchanged).

## Comparison table

| # | Check | Expected | Actual | Verdict |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact, none weakened | No existing test removed or loosened | Diff has no removed/modified test lines: only implementation lines, docs, the `from_json` dispatch and the `shaped_len` accessor changed. Test-name set of the final KU-win-034 log is a subset of KU-win-035's (0 missing, 34 added). | pass |
| 2a | Default path unchanged: A/B evidence genuine | Styled hooks default to the plain ones and prove it | `shape_styled`/`advance_styled` defaults call `shape`/`advance`; `metrics::tests::{shape,advance}_styled_defaults_to_*` compare 2 metrics x 6 styles x 6 texts per char/run, advances as raw bits. `tests/styled_seam.rs` routes every measurement through the styled hooks over 14 documents x 6 widths x 2 mocks x 6 styles = 1008 layout pairs, comparing line fields as bits, block ranges/heights, display range, total height and every caret stop x as bits. Re-ran: passes. | pass |
| 2b | Default path unchanged: goldens | No golden/snapshot change | `git status`/`git diff` show no change under `windows/crates/kern-layout/tests/golden` (or any test asset); no existing test file touched. | pass |
| 3 | All previous suites pass (`--no-fail-fast`) | 0 failures | Fresh rerun: 73 test binaries, 1113 passed, 0 failed, 4 ignored (pre-existing platform-gated). Identical counts and identical test-name set to the build gate log. Known flakes (kern-bench `cli_contract`, pid-dependent quick-open) did not fail in this run. | pass |
| 4 | No `Cargo.toml`/`Cargo.lock` change | None | `git status`/`git diff` clean for both files. New code uses only existing deps (`serde_json::Value` from the existing serde_json, `kern_core::rng` in tests); no new dependency. | pass |
| 5 | GNU-target check still passes | exit 0 | `cargo check --workspace --target x86_64-pc-windows-gnu` -> exit 0 (only the pre-existing `windres` warning from kern-shell). Also re-ran GNU clippy `-D warnings`: clean (kern-layout re-checked, 0.14 s). | pass |
| 6 | Scope: only OWN paths (+ orchestrator `program.md`) | No foreign file | Tracked modifications: `.swarm/program.md` (orchestrator), `windows/crates/kern-layout/src/{lib,metrics,replay}.rs`. New: `src/{fallback,utf16}.rs`, `tests/styled_seam.rs`, `.swarm/units/KU-win-035/**`. No `kern-shell` wiring change (not needed) and no other crate touched. | pass |

Independent gates re-run in this review: `cargo test --workspace --no-fail-fast` (exit 0),
`cargo check --workspace --target x86_64-pc-windows-gnu` (exit 0), host and GNU `clippy -D warnings`
(clean), `cargo fmt --all -- --check` (clean), `cargo build --release` (exit 0), `git diff --check`
(clean).

## Verdict

**pass** (high confidence)

No S1–S4 findings. The change is additive: new defaulted trait hooks, style-qualified cache keys,
new modules, and a v2 replay schema; v1 replay and every existing backend keep their previous
behavior, and all previous tests pass with their assertions intact.
