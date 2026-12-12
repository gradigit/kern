# KU-win-036 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: row rects/hit test, click/accept/cancel, wheel clamp/visibility, all pages, no-overlay passthrough, seeded randomized | 1,151 tests, 0 failures; overlay_mouse 21 tests incl. the double-click target repro and a model-based driver with coverage counters | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S3, 5 S4). Triple-click suppression, press lifetime, double-click-away, find-strip ownership, GDI/hit-test rounding and the wheel oracle all fixed.
- Technical: accept with F-TR-001 (Medium) fixed. The double-click wrong-target bug was reproduced and fixed by press-time row capture; lows addressed.
- Regression: pass, no findings. Keyboard overlay behavior and editor mouse unchanged; no golden changed.
- Brainstorm: next units Windows docs + packaging truth, then New document; bring-up prep (panic hook first) replaces docs if a session is scheduled.

## Notes
- Wheel moves the selection (selection-driven window) rather than an independent scroll offset.
- No hover highlight; drag selection is a declared non-goal.
- Real Windows behavior remains unobserved until a bring-up session.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
