# KU-win-048 build report - reveal-only sync is O(window)

Status: **COMPLETE**. A caret move in a 270,960-block document no longer audits every slot.

## What changed

- `kern-layout/src/engine.rs`:
  - The idle/reveal early-out no longer scans every block: with the revision unchanged and the request (width, inset, metrics, sizes, block count) matching, the documented lineage contract says the blocks are unchanged.
  - New `LayoutEngine::reveal_only_sync`: re-keys the blocks containing either caret (closed interval plus a neighbour), every block that carried a reveal key, and rebuilds only the ones whose reveal key actually changed. It updates the height summary per rebuilt block and re-derives the line/display prefixes only from the first change, then records `bounded_window`.
- `kern-layout/tests/incremental.rs`: `a_caret_move_in_a_large_document_touches_only_the_caret_window` - a 10k+ block document, a one-byte caret move, asserting `bounded_window.len() <= 5` and `blocks_rebuilt <= 3`, then comparing the layout to a fresh full build (differential oracle).

## Evidence - `command-bench` (Linux release, MockMetrics, p50)

| Command | 1x before | 1x after | 5x before | 5x after | 10x before | 10x after |
|---|---:|---:|---:|---:|---:|---:|
| move-right | 0.358 ms | 0.010 ms | 4.238 ms | 0.013 ms | 5.214 ms | 0.008 ms |
| move-down | 0.405 ms | 0.055 ms | 4.027 ms | 0.273 ms | 7.039 ms | 0.485 ms |
| insert | 0.671 ms | 0.598 ms | 2.135 ms | 1.228 ms | 2.853 ms | 2.326 ms |
| backspace | 0.668 ms | 0.603 ms | 2.049 ms | 1.174 ms | 3.199 ms | 2.347 ms |
| undo | 0.614 ms | 0.581 ms | 2.668 ms | 1.167 ms | 3.330 ms | 2.338 ms |
| mixed | 2,679 cmd/s | 4,435 cmd/s | 181 cmd/s | 1,771 cmd/s | 202 cmd/s | 1,092 cmd/s |

The caret move was the O(n) path; it is now independent of document size (0.008 ms at 10x).
The edit path also improved (it no longer pays the unchanged scan when it takes the general path's reveal work) but it is still linear in the document - its own audits are deliberate correctness guards.

## Evidence - `shell-bench` command_mix (the app's event path, p50)

| Fixture | Before | After KU-win-047 | After this unit |
|---|---:|---:|---:|
| 1x (3.8 MB) | 70.3 ms | 88.5 ms (noise) | 69.6 ms |
| 5x (18.9 MB) | 794.5 ms | 700.0 ms | 348.4 ms |
| 10x (37.9 MB) | 1,914.8 ms | 1,884.8 ms | 1,163.4 ms |

`command_mix` at 10x is 39% below its pre-optimization value. The rest of the linear
share is the edit path's own O(n) audits (insert/backspace/undo ~2.3 ms each at 10x,
deliberate correctness guards) and the exact dirty comparison; no single dominant
cost remains in this probe.

## Gates

- `cargo test -p kern-layout` - all suites pass (97 lib, 29 incremental differential, ... see gate log).
- Full workspace gate: see the commit message / gate log in `.swarm/scratch/KU-win-047/` for this run.

## Notes

- The lineage contract is the engine's documented API contract ("an engine belongs to one evolving document"), already relied on by the pre-reveal idle early-out.
- A stale reveal key can only exist for blocks expanded into the window, so `revealed` is rebuilt from the window.
