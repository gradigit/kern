# KU-win-022 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: replace-one advance, non-cascading replace-all, single undo, edge replacements, cap, selection, seeded randomized + undo | 653 tests, 0 failures; kern-view 132 + kern-shell 148; 90/200-round widget/CRLF repros now pass; exact Selection equality on undo | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-view, kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 2 S3, 2 S4). Widget/CRLF replace-one corruption fixed via an exact `ReplaceRange` edit; undo selection drift fixed; identity replace reporting fixed; wrap-into-output fixed; precondition validated.
- Technical: accept with revisions (1 Medium, 6 Low). The same S2 fixed; AltGr guard, redo caret, cap refusal channel, tests and report corrected.
- Regression: pass-with-findings (2 S4). No test weakened; +26 tests; the known kern-bench flake reproduced.
- Brainstorm: next units Windows bring-up and packaging basics, with the DPI seam after; regex/streaming replace deferred.

## Notes
- `Command::ReplaceAll` has no truncation channel back to the shell (documented; the shell reports from `FindState::truncated()`).
- The post-replace-one selection can still widen to a widget/CRLF edge (the edit is exact).
- Hidden-source replace policy and undo-while-bar-focused remain deferred/by design.
- Win32 strip changes remain type-checked only.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
