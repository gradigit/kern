# KU-win-039 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test --workspace --no-fail-fast` passes with no weakened tests | 1,196 tests, 0 failures; no test removed | complete |
| AC-3 | A/B: >=2x mixed throughput, one-block sync <=2 ms, memory reduction | mixed 146.8 -> 582 cmd/s = **4.0x** (4.7x over the 124 reference); one-block sync 3.58 -> **3.68 ms - target NOT met**; memory engine 133.3 -> **89.7 MB**, state 160.7 -> 107.6, RSS 167.4 -> 112.7 | partial (2 of 3) |
| AC-4 | No regression in the differential suites | incremental == full, cached == uncached, engine == fresh layout, view == fresh layout all pass; independent verifier's repros and fuzz sweeps pass (seed 1709 fails on HEAD too, pre-existing) | complete |
| AC-5 | clippy `-D warnings` (host and GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-core, kern-layout, kern-view (plus .swarm/wiki bookkeeping) | complete |

## What landed
- Checkpoint-resumed block reparse: `apply_edit` 16.6 -> ~0.4 ms (the dominant win).
- Definition-marker guard: no whole-document definition parse when no block can hold one.
- Widget payload boxing: display entries 87.1 -> 43.6 MB.
- In-place layout sync only where no range can move (conservative after four review rounds), with release-verified byte ranges on the general path.

## Why the one-block target was not met
Shifting a suffix after a length-changing edit requires either trusting a derived delta (rejected after the stop rule) or one rope conversion per suffix block (~2-4 ms). The report documents this; the <=2 ms target is not claimed.

## Review history (the interesting part)
Four independent rounds found real S2s in the aggressive fast path (moved-block staleness, definition-stamp window, distant reparse, byte-delta shortcut). Each was fixed; the final round triggered the stop rule and the fast path was made conservative. The checkpoint optimization and memory wins were never implicated.

## Notes
- Multi-edit batches take the general path (~30 ms for 16 blocks).
- Definition-block edits rebuild the document (~288 ms), by design.
- The `kern-bench` timing flake is pre-existing.

Verdict: ACCEPTED with a documented partial (throughput and memory goals met; one-block sync target not met).
