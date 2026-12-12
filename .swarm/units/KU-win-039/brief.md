# KU-win-039 brief

## Objective
Optimize the interactive path on large documents, with A/B evidence and no correctness regression:
1. Steady-state edit latency (measured on Windows: ~15 ms at 3.8 MB, ~32 ms at 19 MB, ~50-64 ms at 38 MB).
2. Memory footprint (~180 MB RSS for a 3.8 MB document, ~654 MB at 19 MB).
3. The O(n) remainder in `LayoutEngine::sync` (slot-vector rebuild + prefix arrays).

## Why
The app opens huge files instantly but every keystroke costs tens of ms on large documents and the memory is ~48x the document size. That is the gap between "fastest to open" and "fastest to edit".

## Non-goals
- No new features, no UI changes.
- No Windows host changes.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-view/**`, `.swarm/units/KU-win-039/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test --workspace --no-fail-fast` passes with no weakened tests.
- AC-3: A/B on the 3.8 MB fixture, p50 over >= 3 runs, same command mix as KU-win-014:
  - command-bench mixed throughput improves by >= 2x over the KU-win-016 result (~124 cmd/s), or the report explains with a profile why the remaining cost is irreducible;
  - layout-bench one-block sync improves (target <= 2 ms);
  - a memory measurement (RSS or allocated bytes) shows a documented reduction, or the report explains where the bytes go with numbers.
- AC-4: no regression in the full differential suites (incremental == full, cached == uncached, engine == fresh layout).
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Method requirements
- Profile first (phase timers or perf counters), record the top costs in the report.
- Each optimization: hypothesis -> measurement -> change -> re-measure -> regression suite.
- Prefer structural fixes (order-statistic slots, in-place permutation, allocation reuse, block-relative caches) over micro-tuning.
- Memory: investigate attribute/decoration storage per char and staged-promotion retention; report retained vs transient.

## Output contract
`.swarm/units/KU-win-039/build/report.md` with the profile, each optimization's A/B numbers, memory accounting, and remaining costs.
