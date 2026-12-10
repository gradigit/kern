# KU-win-029 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: link_at resolution, URL extraction, click policy, scheme refusal, status content, paint strip, seeded randomized | 909 tests, 0 failures; 7 link + 11 shell link + 9 status tests; independent construction-time link oracle | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-view, kern-shell, Cargo.toml (one feature), .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (4 S3, 4 S4). Status-row routing, blank-space click, widget targeting, save repaint, URL policy and the seeded oracle all fixed.
- Technical: approve with changes. The two user-visible bugs (status-row routing, save repaint) were fixed, plus the perf follow-ups (link_at 8.58 ms -> ~20 us; encoding scan 2.52 ms -> ~170 ns).
- Regression: pass-with-findings. Goldens changed only for the intended 24 px status row, viewport shrink, and scroll clamp.
- Brainstorm: next units readable-width insets, then the bring-up readiness packet; DirectWrite should use the `windows` crate (measured ~4 s marginal compile cost).

## Notes
- Status line remains always-on (product decision); typed status items and pixel-accurate layout are future polish.
- `ShellExecuteW`, hand cursor, and GDI status painting remain type-checked until a Windows bring-up.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
