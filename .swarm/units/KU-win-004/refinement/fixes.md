# KU-win-004 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 (S1)** Convergence predicate is unsound: it compares only container stacks, against a snapshot taken after the block's first line. Fix: compare the full parser state (container stack + block kind/state + line context) and take the snapshot at the correct point (before the block's first line). Add each validated repro from `.swarm/units/KU-win-004/reviews/adversarial.md` as a regression test (table promotion with an open paragraph, lazy paragraph becoming an HTML block, quote pushed on the same line).
- **F-AR-002 (S1)** `is_safe_boundary` assumes a blank line cannot leave a re-engageable construct. Lists survive blank lines and indented code continues across them. Fix: remove the shortcut or make it conservative (no open list/indented code, and the following line cannot continue them). Add the two repros as regression tests.
- **F-TR-012 / brainstorm (Medium)** The invariant oracle is the same scanner. Add a differential test against pulldown-cmark block structure (block-start lines/tags projected to a comparable form with a frozen allowlist of known divergences), plus grammar-based property tests with shrinking if cheap.
- **F-TR-004/005/006 (Medium/Low)** Scanner deviations from CommonMark/pulldown-cmark: HTML type-7 interruption, list interruption (ordered start != 1, empty items), lazy setext underlines. Fix any confirmed by the differential test; record the ones intentionally kept.
- **F-RR-001 (S3)** The incremental benchmark is not truly mid-document (midpoint falls in an ordered list, so it falls back to the first paragraph). Fix: pick a real paragraph near the midpoint, or measure the edit at a chosen block id. Re-state the ratio honestly.
- **F-RR-002 (S4)** Restore a meaningful metric-count assertion (do not replace it with the tautological `Metric::ALL.len()`).
- **F-AR-003 (S3)** Report the worst-case honestly: add a worst-case metric or a comment with the measured ~1x full-rebuild for a 100k-item no-blank-line list; update the report's claims to fixture-specific.
- **Report wording**: correct "3 seeds" and any other inaccurate claims.

## Deferred (later units)
- **F-TR-001** reparse whole container on list/quote edits (9.88 ms) - performance unit with resume checkpoints.
- Block model v2 (leaf kind + container path + content hash, marker/list-start/checkbox spans) - next model unit.
- Id-stability contract, O(suffix) splicing, index-build measurement, single-edit benchmark scope - later.

## Rejected
- None.
