# KU-win-025 regression review

- Unit: KU-win-025 (TextMetrics shaping hooks + golden replay)
- Reviewer: regression reviewer (independent re-run, not the builder)
- Date: 2026-12-10
- Baseline: `f4bd9fe` (KU-win-024 accepted)
- Evidence: `.swarm/scratch/KU-win-025/{workspace-test.log, head-capture.log, reviewer-*.log}`, the
  independent HEAD tree at `.swarm/scratch/KU-win-025/head/`, and the loader probe at
  `.swarm/scratch/KU-win-025/panic-probe/`

## Verdict

**pass-with-findings** - no regression found. All six regression checks pass; the four findings are
advisory (one low, three info), none blocks acceptance and none is a regression of pre-existing
behavior (they are nits in new loader/test-infrastructure code or in edited docs, plus one
pre-existing untracked scratch tree).

## Checks

| # | Check | Evidence | Result |
|---|---|---|---|
| 1 | Previous layout/view/shell tests still pass, assertions intact, no test weakened | `cargo test --workspace --no-fail-fast` (56 targets): **747 passed, 1 failed, 3 ignored** (`workspace-test.log`). The single failure is the known `kern-bench` timing flake (`json_combines_with_save_and_compare_baseline`, `cli_contract.rs:156`), which passes alone (`cargo test -p kern-bench --test cli_contract`: 7 passed); `kern-bench` depends on `kern-core` only, not `kern-layout`. `git diff f4bd9fe -- '*/tests/*'` is empty: no tracked test file changed, no assertion edited, no `#[ignore]` added to an existing test. | pass |
| 2 | Default wrapping/hit testing unchanged | **Independent A/B**: `git archive f4bd9fe` extracted to scratch, the unit's `wrap_equivalence.rs` copied in (it compiles against HEAD's public API), `KERN_CAPTURE_AB=1 cargo test -p kern-layout --test wrap_equivalence -- --ignored regenerate_wrap_defaults` ran on the pristine HEAD tree (70.63 s, `head-capture.log`) and rewrote the oracle. `diff` against the committed `tests/golden/wrap_defaults.txt`: **all 34 digests identical**; only the header comment line differs (F-RR-002). The working tree's `default_hooks_reproduce_the_pre_change_layout` passed in the full run (169.06 s). | pass |
| 3 | All previous suites pass | Same run as #1: every other suite is ok (kern-layout, kern-view, kern-shell, kern-core, kern-markdown, ...). The only failure is the documented flake, reproduced and cleared in isolation. | pass |
| 4 | No `Cargo.toml`/lock change | `git status --porcelain -- windows/Cargo.toml windows/Cargo.lock` is empty and no Cargo file appears in `git diff f4bd9fe`. The new tests need no dev-dependency: the JSON loader is hand-written in `kern-layout` and the paint golden is text-rendered by the test. | pass |
| 5 | GNU-target check still passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0, only the pre-existing `windres` warning (`reviewer-check-gnu.log`); `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` exit 0 (`reviewer-clippy-gnu.log`). | pass |
| 6 | Scope: only OWN paths modified (+ orchestrator `program.md`) | Tracked: the five `windows/crates/kern-layout/src/*.rs` files (OWN) and `.swarm/program.md` (orchestrator). Untracked new: `kern-layout/src/replay.rs`, `kern-layout/tests/{shaping.rs, wrap_equivalence.rs, golden/}`, `kern-shell/tests/{paint_plan_golden.rs, golden/}`, `.swarm/units/KU-win-025/` - all OWN paths or unit artifacts. `windows/.swarm/` is pre-existing (F-RR-003). | pass |

Supporting gates re-run by the reviewer, all exit 0: host clippy `-D warnings`
(`reviewer-clippy-host.log`), `cargo fmt --all -- --check`, and `cargo build --release`
(`reviewer-build-release.log`).

## Comparison: KU-win-024 baseline (f4bd9fe) vs KU-win-025

| Item | Baseline (f4bd9fe) | KU-win-025 | Delta |
|---|---|---|---|
| Test sources | - | no tracked test file modified | additive only |
| New tests | - | +8 `shaping.rs`, +1 wrap A/B, +1 paint-plan golden, +4 `metrics.rs` unit tests (2 regenerate tests ignored) | +14 active, +2 ignored |
| Workspace run | - | 747 passed, 1 failed (known flake), 3 ignored | flake only |
| Default layout + hit-test output | HEAD oracle, independently re-captured | identical to the committed oracle, 34/34 digests | none |
| `windows/Cargo.toml` / `Cargo.lock` | - | unchanged | none |
| Release build | succeeded | succeeded | unchanged |
| GNU `cargo check` / clippy / fmt | exit 0 | exit 0, same `windres` warning | unchanged |
| Tracked files modified | - | `program.md` (orchestrator) + 5 `kern-layout` src (OWN) | within scope |

## Findings

### F-RR-001 - `Json::hex4` panics on a malformed `\u` escape instead of returning `ReplayError` (advisory)

- **Severity:** low (S4) - **Confidence:** high (reproduced)
- **Evidence:** `windows/crates/kern-layout/src/replay.rs:451-460` slices `&rest[..4]` before
  validating. A probe crate depending on the working-tree `kern-layout`
  (`.swarm/scratch/KU-win-025/panic-probe`) given `{"text":"\u0é中", ...}` panics with
  `byte index 4 is not a char boundary; it is inside '中' (bytes 3..6)` at `replay.rs:456`
  (exit 101).
- **Expected:** malformed JSON is an error, not a panic - the loader's own contract, and
  `shaping.rs::the_fixture_loader_rejects_inconsistent_records` asserts exactly that for other
  malformed inputs.
- **Actual:** panic for this input class.
- **Impact:** no regression - the loader is new, test-only infrastructure and fixtures are
  developer-supplied. The fix is small: check that the next four bytes are ASCII hex digits before
  slicing.

### F-RR-002 - committed `wrap_defaults.txt` header is stale versus the current generator (advisory)

- **Severity:** info - **Confidence:** high
- **Evidence:** `wrap_equivalence.rs:212-215` renders
  `# KERN_CAPTURE_AB=1 cargo test -p kern-layout --test wrap_equivalence -- --ignored`, while the
  committed golden's third line omits `-- --ignored`. The independent HEAD re-capture emitted the
  current header, and that comment line is the only difference from the committed file.
- **Expected:** the checked-in oracle is byte-identical to what the test renders.
- **Actual:** one comment line differs (the comparison filters `#` lines, so it is cosmetic).
- **Impact:** none functionally; a reader following the golden's instruction would run the capture
  without `--ignored` and silently regenerate nothing.

### F-RR-003 - pre-existing `windows/.swarm/` untracked tree appears in `git status` (scope hygiene)

- **Severity:** info - **Confidence:** high
- **Evidence:** `windows/.swarm/scratch/` holds KU-win-021/023 logs and a `debug_probe.rs`, newest
  item 2026-12-10 09:07, while KU-win-025 artifacts start 17:05 - it predates the unit. The same
  tree was already noted in KU-win-024's regression review.
- **Expected:** the unit's change set contains only OWN paths.
- **Actual:** an extra untracked tree exists under `windows/`, not attributable to KU-win-025.
- **Impact:** none for the unit, but staging must stay path-scoped, not `git add windows`.

### F-RR-004 - `Atom::break_after` doc still describes the old whitespace rule (advisory)

- **Severity:** info - **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/layout.rs:582-583`: "Whether a line may break after
  this atom (it is whitespace)." After this unit `break_after` comes from
  `TextMetrics::break_opportunities`, which need not be whitespace (custom metrics, cluster
  snapping).
- **Expected:** the doc matches the new contract.
- **Actual:** stale parenthetical.
- **Impact:** doc-only; could mislead a future reader into assuming `break_after` implies
  whitespace.

## Notes (not findings)

- `wrap_equivalence` costs 169 s in the default debug suite (the brief mandates the 3.8 MB A/B);
  the HEAD capture in a warm-target copy took 70 s.
- Its hit-test digest samples `caret_rect` (Before affinity) only. The After-affinity path with
  default metrics is covered by pre-existing `hit_testing.rs` / `incremental.rs` assertions (all
  passing), and with default clusters every valid target is a stop, so affinity cannot change the
  default result.
- The paint-plan golden is a forward guard, not an A/B oracle (the file does not exist at HEAD);
  determinism rests on `App<MockMetrics>` with no time/randomness in the paint path, and it passed
  in the full run.
- The known `kern-bench` timing flake triggered exactly once in the full run and passed alone; it
  is documented in `program.md`, and `kern-bench` does not depend on `kern-layout`.
- Windows-only execution remains out of scope on this host; this unit needs none (GNU target
  type-checks and lints clean).
