# KU-win-035 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: style seam A/B, cache keys, clusters_from_utf16 errors/merges, replay v2, fallback table, seeded randomized | 1,124 tests, 0 failures; 7,200 randomized converter maps matched an independent reference; 1,008-pair bitwise layout A/B | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout, kern-shell metrics, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2; 2 S3, 6 S4). Fallback residual localization and v2 tab validation fixed; S4 batch fixed.
- Technical: accept with follow-ups (3 Medium, 9 Low). Styled hooks forwarded through TabbedMetrics, ShapeStyle threaded into layout/hit/engine, v2 provenance fields added, bidi-level input added, fallback localization fixed.
- Regression: pass, no findings. Default path bitwise identical; goldens unchanged.
- Brainstorm: next units overlay mouse rows, then styled layout + replay v3 + recorder; the COM adapter after recorded goldens.

## Notes
- LRU/per-style cache capacity remains FIFO (documented).
- Style-aware vertical metrics deferred.
- The RTL script list is heuristic without a bidi level; real bidi would use `unicode-bidi`.
- No recorded goldens yet: `source: "recorded"` fixtures and COM work wait for a Windows session.

Verdict: ACCEPTED (headless + Windows-target type check; recorded-DirectWrite validation pending a Windows host).
