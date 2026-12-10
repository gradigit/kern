# KU-win-028 brief

## Objective
Add a painted, in-window settings sheet and runtime switching: open with Ctrl+comma, navigate rows, change theme, font size, tab width and readable width, apply immediately, persist through the existing config path, and close with Escape.

## Why
KU-win-027 built the settings model but nothing can change it at runtime: there is no menu, dialog, shortcut or CLI producer for `SettingsChanged`. A keyboard-driven painted sheet is headless-testable and needs no Windows-only chrome.

## Non-goals
- No native dialog, no menu bar, no mouse editing of the sheet (next unit).
- No theme editor (custom palette stays host-provided).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-028/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - open/close (`Ctrl+,` / Escape), modal key capture (editor commands are suppressed while open);
  - row navigation (Up/Down/Tab) and value changes (Left/Right or `-`/`+`) for theme (cycle), font size (clamped, applied through metrics), tab width (clamped), readable width (toggle/off);
  - every change emits `SaveConfig` only after a successful apply, and the config round-trips through load;
  - paint plan: the sheet overlay contains one row per setting with label and current value, the selected row is distinguished, and it covers the expected rect without breaking editor tiling underneath;
  - a seeded randomized test of sheet events asserting config/app/paint invariants.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-028/build/report.md` with the sheet layout, key map, apply/persist semantics, headless-vs-Windows-only split, and limitations.
