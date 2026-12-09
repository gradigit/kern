# KU-win-018 plan

## Approach A (chosen)
- `App` keeps `saved_text: String` (or a revision/hash) and computes `dirty = document_text != saved_text`.
- New events: `OpenRequested`, `OpenPath(PathBuf)`, `SaveAsRequested`, `SaveAsPath(PathBuf)`, `CloseRequested`, `CloseConfirmed(Save|Discard|Cancel)`, `Saved`, `SaveFailed`.
- New effects: `OpenDialog`, `SaveAsDialog`, `ShowError`, `SetTitle`, `Close`, `Repaint`, `ConfirmClose`.
- Atomic write helper in `kern-shell/src/file.rs`: write to `<name>.tmp-<pid>` in the same directory, fsync, rename over the target; on error remove nothing (leave the temp for inspection) and return an error.
- Host: `GetOpenFileNameW` / `GetSaveFileNameW` via `windows-sys` in `cfg(windows)`; WM_CLOSE routes through `CloseRequested`.
- Smoke script: PowerShell that runs cargo test, the release build, and launches the app with a fixture, then checks the process started (GUI automation is out of scope).
- CI: `.github/workflows/windows.yml` on `windows-latest` (test, check GNU? MSVC is native there; check the default target and the release build).

## Approach B (rejected)
- Keeping dirty as a boolean toggled by effects: the KU-win-017 review showed it drifts.

## Risks
- Dialog APIs are Windows-only: headless tests use the event/effect boundary.
- Rename-over-target on Windows fails if the target is open; handle the error.
- CI changes cannot be run here; keep the workflow minimal and syntax-check it with a YAML parser.

## Rollback
Revert the commit; the KU-win-017 path remains.
