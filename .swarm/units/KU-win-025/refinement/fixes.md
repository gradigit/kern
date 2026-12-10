# KU-win-025 finding triage (2026-12-10)

## Accepted (fix now)
- **F-TR-001 / F-AR-003/004 (high design risk/S3)** `run_advance` is called per cluster substring, so cross-cluster kerning/ligatures are lost and `ShapedRun::advance` is ignored for multi-cluster runs; the AC test is tautological (line width 12 vs true 10 for "AV"). Fix: introduce a shaped-run API, e.g. `fn shape(&self, text: &str) -> ShapedRun { clusters: Vec<Cluster { range, advance }>, total_advance: f32 }`, with a default implementation from per-char `advance`. Layout consumes cluster advances and the total; caret x uses the cluster prefix. Update docs to match reality.
- **F-AR-001 / F-TR-002 (S2)** `ReplayMetrics` keys clusters by exact text and keeps the first occurrence, so repeated clusters with different advances replay wrong (`"aba"` fixture width 4 vs run advance 6). Fix: key by occurrence/position, not text.
- **F-AR-002 / F-TR-003 / F-RR-001 (S2/low)** The hand-written JSON parser panics on a malformed `\u` escape whose 4-byte window cuts a multibyte char. Fix: return `ReplayError`, never panic; add the fuzz inputs as tests.
- **F-AR-005 (S3)** Replayed tabs ignore the fixture and use mock tab stops. Fix: tab width from the fixture (or document).
- **F-AR-006 (S4)** NaN/negative advances (or loader-valid `f32::MAX` overflowing through a tab) produce NaN/negative line widths and a panic in `offset_at_point`'s clamp. Fix: validate fixture advances (finite, non-negative, bounded) and guard.
- **F-TR-004/005 (Low)** Replay lives in the production library with a hand-rolled parser; the fixture is per-char with no vertical metrics. Fix: move replay to test support or a dev-only module, use the shaped-cluster format, add vertical metrics/font identity, and fix the silent mock fallback.
- **Contract/doc issues** Break at run end is meaningful, `cluster_starts` end-offset ambiguity, stale `Atom::break_after` and trait docs.
- **A/B coverage gaps** Add After affinity and incremental edits to the oracle.
- **Shaping cache in hit testing** (F-TR).
- **Scope** Attribute `.swarm/program.md` to the orchestrator.

## Deferred
- Bidi (a separate architecture item), DirectWrite backend, GDI R1 host polish, settings/theme, benchmark harness, Windows bring-up - later units.

## Rejected
- None.
