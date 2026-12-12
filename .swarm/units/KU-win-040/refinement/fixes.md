# KU-win-040 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-001 (High)** The view path (caller-rebased map) is not reparse-bounded: `external_differs` alone widens the window to the whole document, so a block-count-changing edit rebuilds the tail. Measured 167.6 ms vs 16.97 ms on KU-win-039 final (13,561 blocks rebuilt vs 0) on the 3.8 MB fixture with definitions. Fix: only widen when the external map genuinely differs from the index's current map (compare identity/fingerprint and spans), not merely because it is external; or drop the external map in favor of the index's cached one on a stamp change. Add the regression test. Correct the report claim.
- **F-TR-002 (Medium)** The `last_reparse_range` contract says every block outside the range is shifted by the edit delta; prefix blocks are not shifted (the oracle asserts range equality for them), and `id` is omitted from the documented preserved properties. Fix the contract text and the oracle.
- **F-AR-001 (S4)** `randomized_edits_from_empty_document` does not assert the reparse contract while the other randomized walk and deterministic replays do; it is the only walk covering the no-checkpoint/whole-document path. Add the assertion.
- **F-TR-003..008 (Low)** The two new tests do not distinguish the bounded path from the general path (assert on a bounded-path counter/instrumentation); contract-oracle gaps and a duplicated helper; retain the referenced fuzz/bench evidence and commit the verifier seeds (or document where they live); `summary_updates` counts no-op height writes.

## Deferred
- O(n) suffix shift (~3.2 ms at 37.9 MB) - a document-level source origin would fix it but touches every slot read site.
- Multi-edit batch general path (~398 ms for 16 spread edits at 37.9 MB) - a per-edit delta ring.
- Definition-stamp changes re-key the whole document by design.
- Pre-existing seed 1709 definition-map divergence (fails on pre-039 baselines too).

## Rejected
- None.
