# KU-win-006 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-AR-002 (S2)** Block boundaries disagree with pulldown for reference definitions and tables:
  - a `ReferenceDefinition` block must include continuation lines (e.g. a title on the following line), not close at the first line;
  - a GFM table must include pipe-less continuation rows that pulldown keeps as table rows;
  - `[b] [c]: /x` must be classified consistently with pulldown.
  Add the exact repros as regression tests and extend the differential generator to emit them (bracketed multi-line titles, definition after a title continuation, table followed by a definition-looking line).
- **F-TR-001 / F-AR-005 / F-RR-001 (Medium/S3)** `parse_inlines` rebuilds the whole-document map per block (measured ~26-36 ms per build; 16x blocks -> 268x time). Fix: document-level cached map (e.g. `InlineContext` or `OnceCell` in `BlockIndex` invalidated by a revision), so the default entry point is not quadratic. Add a perf test asserting sub-linear per-block cost.
- **F-TR-002 / F-AR-003 / F-RR-002 (Medium/S3)** `normalize_label` diverges from CommonMark: whitespace folding must match (spaces/tabs, not NBSP/em-space), and case matching must use full Unicode case folding. Add a normalization parity test against pulldown/CommonMark for the known cases (Σ/ς, ß/SS, ẞ/ß, ﬁ/FI, NBSP).
- **F-AR-004 (S3)** First-wins is nondeterministic because `RefDefs` iterates a randomized HashMap. Make precedence deterministic by document order.
- **F-AR-006 (S4)** Epoch/fingerprint contract over-claims: an identical earlier duplicate changing block_id does not change epoch, and `title: None` hashes like `Some("")`. Either include definition identity/order in the fingerprint or correct the documented contract.
- **F-TR-003..006 (Low)** Fix inaccurate report wording (normalization limitations), the bench comment claiming definitions in containers, differential-generator gaps (ASCII-only, skipped constructs counted), and module docs overstating block attribution.

## Deferred
- None beyond the fixes above.

## Rejected
- None.
