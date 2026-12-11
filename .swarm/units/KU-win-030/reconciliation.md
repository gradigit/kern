# KU-win-030 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: inset-0 A/B, centered column, clamp, hit-test round trip + margins, empty caret, strips unaffected, settings relayout with caret, seeded randomized | 942 tests, 0 failures; wrap_equivalence pre-change golden passes; insets 33 tests across layout/view/shell | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout, kern-view, kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2; 1 S3, 3 S4). `desired_x` rebasing fixed with the exact repro; IME fallback, randomized assertions and inset invariants fixed.
- Technical: accept (7 Low). All accepted items fixed: desired_x, docs/contract, constructor order, report A/B claim, non-zero-inset golden, single-layout path, unit semantics (logical px at 96 DPI).
- Regression: pass-with-findings (2 S4). Default path independently verified byte-identical against pristine HEAD in both directions; goldens unchanged.
- Brainstorm: next units quick open + list overlay, then the DirectWrite pure half; bring-up packet if a Windows host appears.

## Notes
- `with_config` on an already-constructed non-empty app still re-wraps once; a DPI monitor change may re-wrap twice (both documented).
- IME candidate-window placement remains type-checked until Windows bring-up.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
