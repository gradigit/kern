# KU-win-023 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: composition lifecycle/paint/outcome, DPI metrics seam, seeded randomized replay | 700 tests, 0 failures; 300 randomized `set_metrics` cases matched a fresh layout line-for-line; 500 randomized editor cases; headless IME message state machine | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-view, kern-layout, kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (14 findings). Empty-doc composition, empty-result-over-selection, identity edit, invalidated anchor, focus loss, find-focused cancel, anchor affinity, tab pen, and S4s fixed; WM_CHAR origin guard addressed with a headless IME state machine.
- Technical: accept with revisions (9). All accepted items fixed: empty-doc paint, IME origin/WM_IME_CHAR, anchor affinity, tab pen, find cancel repaint, set_composition validation, DPI normalization test, stale comment, wiki note.
- Regression: pass-with-findings (2 S4). Only additive tests; no dependency churn; one windows-sys IME feature.
- Brainstorm: next units packaging + manifest, bring-up validation, with IME/DPI host hardening as the headless fallback; renderer R1 next.

## Notes
- Real IME message order remains unverifiable without a Windows box and a CJK IME; the state machine encodes the documented order.
- Deferred: per-clause underline, in-composition caret, candidate window, find-field IME, multi-monitor DPI, renderer, packaging, benchmark harness.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
