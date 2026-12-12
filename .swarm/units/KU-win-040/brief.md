# KU-win-040 brief

## Objective
Restore large-document edit latency by bounding the layout fast path's audit to the region the block index actually reparsed, instead of scanning every slot on every sync.
Measured regression: steady edit latency ~47 ms at 19 MB and ~94 ms at 38 MB (was ~31/~55 before KU-win-039), while 3.8 MB is unchanged and memory improved.

## Why
The audit was added to catch distant reparse after four S2 findings. But parsing is forward-only from the edit: blocks before it cannot change, and blocks after the point where the block scanner converged cannot change either. Auditing the whole document is therefore unnecessary work. Bounding the audit to the actual reparse range keeps the correctness guarantee and removes the O(n) per-keystroke cost.

## Non-goals
- No new features.
- No Windows host changes.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-view/**`, `.swarm/units/KU-win-040/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test --workspace --no-fail-fast` passes with no weakened tests.
- AC-3: `BlockIndex` exposes the block range actually reparsed by the last edit (e.g. `last_reparse_range() -> Option<Range<usize>>`), exact and tested: a local edit reports a small range; an edit that changes a fence/list/container reports through the last affected block; a full rebuild reports the whole document.
- AC-4: the layout fast path audits only `[max(edit_start, reparse_start)..=reparse_end]` plus definition-overlap blocks, and shifts the remainder by the net delta. The verifier's repros and seeds (616, 54, 2452, F-VF-001 20-byte case) still pass, plus a broad fuzz sweep.
- AC-5: A/B on the 3.8 MB fixture: one-block sync and command mix not worse than KU-win-039's final numbers by more than noise; a large-document measurement (e.g. the 10x fixture in the layout bench or a synthetic 38 MB stress test) shows edit cost back near or below the pre-039 baseline (~55 ms at 38 MB) while memory stays at the improved level.
- AC-6: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-7: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-040/build/report.md` with the reparse-range contract, the bounded-audit design, fuzz evidence, and the before/after latency table.
