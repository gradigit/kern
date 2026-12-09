# KU-win-018 brief

## Objective
Complete the file lifecycle in `kern-shell` and add the Windows validation scaffolding: open/save-as dialogs, save-point-based dirty tracking, close/quit prompts, atomic writes, plus a PowerShell smoke script and a Windows CI job.

## Why
KU-win-017 has a minimal save path with known gaps: no Save As, no Open dialog, dirty flag cleared optimistically, no close prompt, non-atomic writes, and no way to validate the Windows target in CI.

## Non-goals
- No selection/mouse/clipboard yet (next unit).
- No IME, DPI, or DirectWrite.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/scripts/**`, `.github/workflows/windows.yml`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-018/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - save-point dirty tracking: dirty iff document text differs from the last saved text (edits, undo back to saved, save, save-as to a new path);
  - open/save-as dialog effects: the headless app emits `Effect::OpenDialog` / `Effect::SaveAsDialog`, and a returned path updates the document path;
  - close/quit prompt: clean closes immediately; dirty emits a confirmation effect; "save" runs the save then closes; "discard" closes; "cancel" keeps the app;
  - atomic write: a helper writes via temp file + rename; a simulated failure leaves the original file intact (tested on Linux).
- AC-4: `windows/scripts/smoke-windows.ps1` exists and documents exactly what it runs on a Windows host (build, tests, launch with a fixture, expected exit path), and `.github/workflows/windows.yml` runs `cargo test --workspace`, the GNU/MSVC check, and the release build on `windows-latest`.
- AC-5: clippy `-D warnings` and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-018/build/report.md` with the API changes, test evidence, the Windows smoke instructions, and limitations.
