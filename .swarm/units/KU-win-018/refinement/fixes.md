# KU-win-018 finding triage (2026-12-09)

## Accepted (fix now)
- **F-TR-001 / F-AR-007 (S2 latent)** `Event::Saved` closes the window when `close_after_save` is set even if edits during the write left the document dirty. Fix: re-check dirty after the save completes; if dirty, do not close (keep the window and title dirty).
- **F-TR-002 / F-AR-008 (S2 latent)** `SaveAsPath` sets `self.path` before `save()` hits the one-write-in-flight guard, so Save As during a pending save writes nothing to the new path yet the app becomes clean there. Fix: queue the request or reject it, and never re-path until the write to the new path succeeds.
- **F-TR-003 / F-AR-001 (S2/S3)** After Save As from a dirty document the outer dirty `SetTitle` lands after the clean one from `Saved`, leaving a `*` while the app is clean (also the first save of an untitled document). Fix the effect ordering/batching so the final title matches the final state; add a host-effect replay test.
- **F-AR-002/003/004 / F-RR-001 (S3)** `write_atomic` loses the target's mode/ACL/attributes, replaces symlinks/hard links instead of writing through them, and leaves unbounded full-copy temps with default permissions on repeated failures. Fix: preserve metadata (copy mode/attributes, or `ReplaceFileW` on Windows and write-through for symlinks on Unix), bound the temp files, and document the policy.
- **F-AR-006 (S3)** `WM_QUERYENDSESSION` is unhandled, so OS shutdown discards unsaved work. Add the close prompt path.
- **F-TR/F-AR S4s** Smoke script must assert the app's exit code; dialog errors distinguishable from Cancel; a second close prompt's Cancel must cancel; document external file changes (watching is a later unit); fix the unreachable randomized `CloseConfirmed` arm (`below(28)` vs `28 =>`); recompute paint after a coalesced resize exposes new area; make the CI job not fail on the known timing flake (serialize or mark the variance test diagnostic in CI); open_text title bookkeeping.
- **F-RR-002 (S4)** Save As during a pending save (covered by F-TR-002).

## Deferred
- Encoding/newline fidelity (BOM, UTF-16, CRLF preservation), external change watching, background save, crash-recovery autosave - File fidelity M2.
- Shell editing M1 (selection paint, mouse, clipboard, focus/blink, scrollbar, find) - next product unit.
- IME, DPI, DirectWrite/D2D renderer, benchmark harness script, packaging.

## Rejected
- None.
