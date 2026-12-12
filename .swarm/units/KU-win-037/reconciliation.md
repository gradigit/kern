# KU-win-037 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: panic hook, Custom fallback, doc consistency | 1,173 tests, 0 failures; panic hook via catch_unwind with injected path; Custom pinned at palette/app/sheet; shortcut chords resolved through the real keymap | complete |
| AC-4 | packaging stages Windows README + USAGE, structurally tested | `package-windows.ps1` stages LICENSE + README.windows.md + USAGE.md; staged-doc link test added | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-shell, scripts, USAGE, README.windows, BRING-UP, .swarm; the one-line CI comment fixed by the orchestrator | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2; 4 S3, S4s). Backtrace captured, panic box moved to a joined thread, palette invariant repaired, packaged links resolved, panic record identity/containment/scratch fixed, doc tests deepened.
- Technical: accept with non-blocking findings. All accepted items fixed.
- Regression: pass-with-findings (1 S3 backtrace hint, fixed; S4s fixed).
- Brainstorm: next units New document, then panic probe + automation policy; recorder/replay v3 and sheet mouse after.

## Notes
- A naive `catch_unwind` inside the panic hook cannot work (the runtime aborts on a second panic); the working shape is a helper thread with a `REPORTING` guard, pinned by a test.
- Windows `MessageBoxW`/zip behavior remains a bring-up check.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
