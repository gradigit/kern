# KU-win-017 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds on Linux | exit 0 | complete |
| AC-2 | `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds | exit 0 (host + all targets clippy also clean) | complete |
| AC-3 | tests: keymap, app state machine, paint plan viewport, seeded randomized | 471 tests, 0 failures (1 ignored); kern-shell + kern-view 88+ tests; empty-document, dirty-guard, save-ordering and width-tiling regressions added | complete |
| AC-4 | clippy `-D warnings` and fmt clean (host and GNU target) | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, kern-view input, Cargo.toml/lock, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (3 S2, several S3/S4). Save-title drift, empty-document paint, unsaved-work loss, WM_CHAR policy, resize storm and paint scan all fixed and re-verified with the review vectors.
- Technical: accept with follow-ups (15, none critical). S2-adjacent Mediums fixed; renderer seam partly extended (the metrics break hook needs a kern-layout change outside scope); GDI/inline style limits documented.
- Regression: pass-with-findings (1 S4 MSRV metadata). Additive kern-view change; 447 -> 450 tests at the time, lockfile additions only.
- Brainstorm: next units file lifecycle M1 and shell editing M1 (selection paint, mouse, clipboard), with a Windows smoke script + CI job.

## Notes
- Only type-checked, not run: window/message ordering, GDI metrics/DPI, real save, IME, surrogate recombination. A Windows machine is required.
- Deferred: tab/widget advance verification, metrics break hook, strikethrough, bold+italic fallback, DirectWrite/D2D, DPI, selection/mouse/clipboard, file dialogs.

Verdict: ACCEPTED (headless + Windows-target type check; runtime validation pending a Windows host).
