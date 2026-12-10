# KU-win-028 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: open/close, modal capture, navigation/adjust, save-on-success, paint rows, seeded randomized | 865 tests, 0 failures; 15 settings-sheet integration tests + independent seeded oracle | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (0 S1/S2, 2 S3, 6 S4). Palette-only metric rebuild, stale brushes, and the S4 list fixed.
- Technical: approve with changes. Ctrl-comma double toggle, brush rebuild path, warning spam, save coalescing, IME over the sheet and nits fixed.
- Regression: pass, no findings.
- Brainstorm: next units link handling + status line, readable-width insets, DirectWrite decision.

## Notes
- Deferred: dedicated chrome roles, apply-on-close, mouse editing, readable-width application, custom palette persistence, link handling/status/quick open/outline/tabs/images/math/mermaid, DirectWrite backend, benchmark packet, bring-up.
- Coalesced saves mean a crash while the sheet is open loses the last settings changes (the document is unaffected).
- GDI/host behavior remains type-checked only.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
