# KU-win-027 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: defaults, round trip, unknown/malformed fields, paths, atomic save failure, palettes, font size via metrics, tab width, seeded randomized | 834 tests, 0 failures; 15 settings tests plus contrast matrix and config-robustness regressions | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, Cargo.lock, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (0 S1/S2, 4 S3, 6 S4). Contrast, future-version re-save, relative paths, config-save-on-failed-apply, BOM, per-field fallback, oracle strength and no-op fast path fixed.
- Technical: approve with changes (1 medium, 5 low). Contrast matrix, read-only future config, per-field fallback, save-after-apply, unified host font/brushes all fixed.
- Regression: pass-with-findings. Goldens additive; no test weakened; lockfile additive.
- Brainstorm: next units settings surface + runtime switching, bring-up readiness packet, link handling + config v2 hardening.

## Notes
- Deferred: `readable_width` application, custom palette persistence, line-ending display policy, settings UI, Win32 dark chrome, `version: 0` migration.
- Windows/GDI paths remain type-checked only.
- Round-0 scratch dirs outside the repo (`~/Projects/.swarm/scratch/KU-win-027`) await the user's later cleanup.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
