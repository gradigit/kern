# KU-win-019 regression review

- Unit: KU-win-019 - Shell editing M1 (selection paint, mouse, clipboard, focus, scrollbar)
- Baseline: `60b08a5` "Complete file lifecycle and Windows CI (KU-win-018)"
- Reviewer: regression (read-only; no repo files modified)
- Date: 2026-12-09
- Evidence log: `.swarm/scratch/KU-win-019/cargo-test.log` (full `cargo test --workspace` output)

## Verdict

**pass-with-findings** - no regression found. Every previous suite passes with its
assertions intact and exactly 25 tests were added (505 -> 530). The two findings are
S4 process/coverage notes, not defects.

## Findings

### F-RR-001 - The seeded event-soup stream changed, so the old seeded sequence is no longer replayed

- Severity: S4
- Confidence: high
- Evidence: `windows/crates/kern-shell/tests/randomized.rs` - `match rng.below(29)` became
  `match rng.below(37)` (8 new event arms) and arm 15's char alphabet grew from
  `['a','z','y','s']` to `['a','z','y','s','c','x','v']`. Both consume the `SplitMix64`
  stream differently, so seed `0x50AB_0017` now generates a different sequence.
- Expected: extending the event menu keeps the previous sequence replayable (e.g. a second
  seeded soup) or the replacement is called out as deliberate.
- Actual: the old sequence is replaced. The test's assertions are unchanged (edit-trace
  replay, invariants, paint plan, full undo back to the start) and the new sequence covers
  8 more event kinds, so coverage is broader, but historical sequence continuity is lost.
- Recommendation: no action required; optionally record the reset in the build report.

### F-RR-002 - The Win32 host half of the change has no runtime regression evidence

- Severity: S4
- Confidence: high
- Evidence: `windows/crates/kern-shell/src/win32.rs` (+292/-15). `WM_KILLFOCUS` no longer
  calls `seal_history` directly - it dispatches `Event::Focus(false)` and the app seals.
  Capture, double/triple-click counting, clipboard ownership and `WM_VSCROLL` wiring are
  new. Only `cargo check`/`clippy --target x86_64-pc-windows-gnu` can run here; no Windows
  host exists in this environment.
- Expected (per the brief's validation split): headless policy tests on Linux, GNU-target
  type check for the host, runtime confirmation on a Windows desktop.
- Actual: headless tests pass and the GNU-target check/clippy pass; the host half remains
  unexecuted, exactly as KU-win-018 was accepted. Residual risk is unchanged in kind but now
  covers more host code (mouse, clipboard, scrollbar).
- Recommendation: keep the documented limitation; the Windows smoke script / manual matrix
  should confirm the host wiring.

## Comparison table

| Check | Baseline (60b08a5 / KU-win-018) | Current | Result |
|---|---|---|---|
| Workspace tests (Linux) | 505 passed, 0 failed | **530 passed, 0 failed** | +25, none removed |
| Static `#[test]` count in `windows/` | 506 | 531 | +25 (same static/runtime offset in both trees) |
| kern-shell test files | app 6, file_lifecycle 20, repro 8, randomized 2, paint_plan 6 | app 6, file_lifecycle 20, repro 8, randomized 3, paint_plan 9, editing 10 (new) | old counts intact |
| kern-view test files | no selection suite; all other files unchanged | selection.rs 11 (new); all other files unchanged | +11 only |
| `windows/Cargo.toml`, `windows/Cargo.lock` | unchanged | unchanged | ok |
| `kern-shell/Cargo.toml` | windows-sys feature list | + `Win32_System_DataExchange`, `Win32_System_Memory`, `Win32_System_Ole`, `Win32_UI_Controls` | within OWN scope, no lock change |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass | pass | ok |
| clippy `-D warnings` (host + GNU), fmt, release build | pass | pass | ok |
| File scope | - | only OWN paths + `.swarm/program.md` | ok |

## Check-by-check evidence

1. **kern-view changes additive/intentional.** `state.rs` is +245/-0, `command.rs` +2/-0,
   `lib.rs` only widens one export (`EditorState` -> `{EditorState, LineSelection}`). No
   keyboard editing, motion, undo or reveal code was touched (`input.rs`, `history.rs`,
   `caret.rs` are unchanged). All kern-view suites pass, including the 11 new selection tests.
2. **Previous shell tests pass with assertions intact.** `app.rs` and `file_lifecycle.rs`
   are untouched; `repro.rs` changed only an exhaustive effect match arm (new effects are
   ignored, no assertion touched); `paint_plan.rs` is purely additive (+3 tests);
   `randomized.rs` assertions are unchanged (see F-RR-001 for the sequence change).
   All of them pass: app 6/6, file_lifecycle 20/20, repro 8/8, randomized 3/3, paint_plan 9/9.
3. **All previous suites pass, counts unchanged except new tests.** 530 passed, 0 failed
   across 42 result lines (38 test binaries + 4 doctest suites). The 25 added tests are
   exactly editing.rs 10 + selection.rs 11 + paint_plan 3 + randomized 1.
4. **No workspace manifest changes.** `git diff --exit-code -- windows/Cargo.toml
   windows/Cargo.lock` is clean; only the kern-shell crate's windows-sys feature list grew
   (no new dependency, hence no lock change).
5. **GNU-target check still passes.** `cargo check --workspace --target
   x86_64-pc-windows-gnu` exit 0; GNU-target clippy with `-D warnings` exit 0.
6. **Scope.** Modified: `.swarm/program.md` (orchestrator) and only `windows/crates/
   kern-shell/**` + `windows/crates/kern-view/**`. New: `.swarm/units/KU-win-019/**`,
   `windows/crates/kern-shell/tests/editing.rs`, `windows/crates/kern-view/tests/selection.rs`.
   Nothing outside OWN scope.

## Non-blocking observations

- `App::open_text` leaves `reported_scroll` stale on purpose so the next `handle` emits
  `SetScrollInfo`; an embedder that opens a document and repaints without another event
  would show a stale scrollbar until then. This mirrors the pre-existing title behaviour
  and is documented on the method.
- The selection geometry has no span for a zero-width line when the selection *starts*
  exactly at it, while a zero-width line strictly inside the selection paints a one-space
  sliver. Cosmetic only, and only reachable on empty lines at the selection start.
