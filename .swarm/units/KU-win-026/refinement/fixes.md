# KU-win-026 finding triage (2026-12-11)

## Accepted (fix now)
- **F-TR-001 / F-AR-002 (Medium/S3)** `hit_spans` resolves the match end with `x_at` (Before). Under shaped metrics a match ending inside a cluster under-highlights or paints nothing (query `"e"` on `"e\u{301}x"` -> no hits). Fix: use `x_at_with(end, Affinity::After)` and add a clustered-metrics coverage test.
- **F-AR-001 / F-TR-006 (S3)** A zero-display (hidden-only) line loses its first source preimage: `source_at(Before)` returns the line end instead of the smallest preimage (fence line: `Some(4)` vs `Some(0)`). Fix: seed the walk with the line start.
- **F-AR-003 / F-TR-007 (S3)** A contract-legal shaped run with a kerning residual larger than the last cluster yields a negative line width and non-monotone stop x, and the `f32::clamp(0.0, line.width)` sites in kern-view panic. Fix: validate/shape-run invariants (clamp residual distribution so per-cluster advances and cumulative x are non-negative and monotone), and harden the clamp call sites.
- **F-TR-005 (Medium)** The stop walk (and `segments()`) is rebuilt per query and skips to the visual line linearly: O(k^2) per wrapped display line. Fix: cache `LineStops` per line (beside `AtomCache`) or compute once per line in `paint_plan`.
- **F-TR-002 (Medium)** `CachingMetrics` is never used by the host (`App<GdiMetrics>`). Either use it in the host or document why the deliverable is library-only.
- **F-TR-003 (Medium)** Layout measures regular while the painter selects bold/italic variants. Decide the seam (style-aware metrics) and document the Windows probe needed to validate cell compatibility.
- **F-AR-004 (S4)** The stop-walk differential tests never use clustered metrics. Add a shaped/clustered case.
- **F-AR-005 / F-TR nits (Low)** Fix the report's wrapper nesting order, the stale replay module doc, the tab-in-cluster fixture, and the remaining doc nits.
- **F-TR lower** GDI ASCII average-width assumption, unshaped GDI run drawing/tabs, test circularity, degenerate-width/DPI font-failure handling, cache/inner immutability contract.

## Deferred
- DirectWrite backend (windows-sys does not expose DirectWrite; a `windows` crate or hand-rolled COM decision is needed) - next renderer unit after bring-up.
- Settings/theme model-first, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
