# KU-win-033 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: registry, filtering, dispatch per action, reverse table, stacking, seeded randomized | 1,045 tests, 0 failures; 5 command unit + 10 integration palette tests; 64-context availability matrix; independent seeded driver (mutation-checked) | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (all S4). Chord selection, predicates, Replace behavior, weak dispatch assertions and driver independence fixed; ClosePicker no-op documented and directly tested.
- Technical: accept (8 Low). All accepted items fixed: exact-detail ranking, predicates, unobservable arm, accessor/bridge consolidation, docs, ALL-order test, report wording.
- Regression: pass, no findings. Quick open and outline pages unchanged; shortcut change documented.
- Brainstorm: recommends stopping feature work and building the bring-up readiness packet; palette polish and DWrite pure half as exceptions.

## Notes
- Exact-detail ranking applies to all overlay pages (quick open/outline suites pass).
- Chord display strings remain hand-written, tied to `shell_shortcut` by a parsing test.
- GDI palette paint and the Win32 shortcut path remain type-checked only.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
