# KU-win-037 brief

## Objective
Make the shipped Windows app honest and debuggable: install a panic hook that records panics and shows them even in the console-less release build, correct the packaged user docs (no startup file dialog; document the real shortcuts), ship a Windows-focused README instead of the macOS one, refresh stale limitations in `BRING-UP.md`, and define what `ThemeChoice::Custom` does when no custom palette is installed.

## Why
The release binary has no console, so a panic currently vanishes. The packaged docs claim behavior the app does not have, and `Custom` silently paints the light palette - all trust bugs in a product whose identity is honesty.

## Non-goals
- No new editor features.
- No installer/signing.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/scripts/**`, `windows/USAGE.md`, `windows/README.windows.md` (new), `windows/BRING-UP.md`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-037/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - a panic-hook module: formats a panic record (message, location, backtrace hint), appends to a log path resolved from the environment (LOCALAPPDATA on Windows, XDG on Unix, injected in tests), and is idempotent (installing twice does not duplicate entries or chain hooks infinitely);
  - `ThemeChoice::Custom` with no custom palette falls back to a defined palette (Dark) and the sheet indicates it; with a palette installed it uses it; a test asserts the fallback;
  - doc-consistency tests: `USAGE.md` does not claim a startup open dialog, lists the real primary shortcuts (Ctrl+O/S/Shift+S/F/H/P/Shift+P/Shift+O/,/Z/Y/C/X/V), and `BRING-UP.md`'s known-limitations entries are not contradicted by a shipped capability list (a simple allowlist check).
- AC-4: `package-windows.ps1` stages `README.windows.md` and `USAGE.md` (not the macOS README), and its contents are asserted by a structural test.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-037/build/report.md` with the panic-hook behavior, doc corrections, packaging layout, and limitations.
