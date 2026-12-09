# KU-win-018 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: save-point dirty, dialog effects, close prompt, atomic write | 505 tests, 0 failures; kern-shell 54 tests incl. 20 file-lifecycle and 11 atomic-write units; host-effect replay tests for title ordering | complete |
| AC-4 | smoke script + Windows CI workflow | `windows/scripts/smoke-windows.ps1` (asserts exit code, `--locked`), `.github/workflows/windows.yml` (fmt, clippy, tests excluding the timing flake, GNU check, release build); both executable only on Windows | complete (type-checked/documented, not run here) |
| AC-5 | clippy `-D warnings` and fmt clean (host + GNU) | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-shell, windows/scripts, workflow, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 7 S3, 5 S4). Title-ordering S2 fixed with replay tests; save/close races fixed; atomic-write metadata/symlink/temp policy fixed; WM_QUERYENDSESSION handled.
- Technical: request changes (2 S2 latent, 1 S3 reachable, plus minors). All three fixed and re-verified; remaining minors fixed or documented.
- Regression: pass-with-findings (1 S3 metadata loss, fixed; S4s fixed/documented).
- Brainstorm: next units Shell editing M1 and File fidelity M2; App shell UX runner-up.

## Notes
- Windows-only behavior (dialogs, `ReplaceFileW`, `WM_QUERYENDSESSION`, the smoke script) is type-checked but not yet run on Windows.
- Documented limitations: hard links, special files, external changes, encoding/newline fidelity, `WM_ENDSESSION`.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
