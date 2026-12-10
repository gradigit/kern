# KU-win-026 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 with the documented windres warning | complete |
| AC-3 | tests: stop walk vs line boxes, shell agreement, CachingMetrics identity/counters, shaped golden, seeded randomized | 788 tests, 0 failures; stop-walk differential incl. clustered metrics and an independent per-char oracle; shaped find scenario; both goldens current | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout, kern-view, kern-shell, Cargo.lock (dev-only testkit edge), .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (all S3/S4). Hit-span cluster end, hidden-only preimage, non-monotone stops, clustered differential and report nesting all fixed.
- Technical: approve with changes (16). All accepted items fixed: hit spans, cached stops, host CachingMetrics, style seam documented, guards, contract/docs, clustered coverage.
- Regression: pass-with-findings (S4 bookkeeping). Default layout unchanged (A/B oracle passes); no test weakened.
- Brainstorm: next units GDI R1b plan chrome (or the pure half of a DirectWrite shaper), settings/theme model-first, bring-up readiness packet.

## Notes
- GDI host changes remain type-checked only; the painter still draws unshaped runs and passes tabs through (the DirectWrite unit's job).
- Style-aware metrics seam deliberately not added without a Windows probe.
- windows/BRING-UP.md was added by the orchestrator in this unit's window.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
