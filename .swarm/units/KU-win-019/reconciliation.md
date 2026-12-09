# KU-win-019 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: selection model, DeleteSelection, mouse policy, clipboard, paint spans, focus, scrollbar, seeded reference model | 547 tests, 0 failures; kern-view selection 11 tests; kern-shell editing 10; multi-block select-line and widget-selection regressions added | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, kern-view, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 1 S3, rest S4). Widget-selection S2 fixed with the keyboard repro; bounded clipboard read; S4s fixed.
- Technical: request changes (1 High, Lows). The `select_line` coordinate bug fixed with multi-block tests (also repaired Indent/Outdent on later blocks); advisory items addressed.
- Regression: pass-with-findings (2 S4). kern-view changes additive; +25 tests, none removed.
- Brainstorm: next units Windows bring-up + smoke extension, File fidelity M2, Find bar.

## Notes
- The Win32 host half is type-checked only; a manual validation matrix is in the report.
- Cut is fire-and-forget if the host clipboard write fails; whole-document copy re-decorates unrevealed blocks; caret blink is out of scope.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
