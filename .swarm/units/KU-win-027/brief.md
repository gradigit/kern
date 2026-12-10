# KU-win-027 brief

## Objective
Add a persistent settings and theme model: a `Config` (theme choice, font size, tab width, readable width, line-ending display policy) loaded from and saved to a per-user config file, a `Palette`/`Theme` system (light, dark, high-contrast, custom), font size applied through the metrics seam, and the paint plan reflecting the active theme. No Win32 settings dialog yet.

## Why
The app has no user configuration: appearance is hardcoded and nothing persists between launches. This is fully headless-testable and unblocks dark mode and font sizing.

## Non-goals
- No settings window/dialog (model-first; a `Settings` event surface only).
- No theme editor UI.
- No Win32 dark-mode title bar plumbing (needs a Windows host).

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/crates/kern-layout/**` (only if `set_metrics` needs a public accessor), `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-027/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - defaults; save/load round trip; unknown fields ignored; malformed file falls back to defaults with a recorded warning; missing file creates defaults;
  - platform config path selection (Windows `%APPDATA%\Kern\config.json`, Linux `$XDG_CONFIG_HOME`/`~/.config/kern/config.json`) with an env-injected test;
  - atomic config save (temp + rename) and a failed-save path that leaves the old file intact;
  - theme palettes: light/dark/high-contrast resolve to distinct colors; the paint plan uses palette colors for background, text, caret, selection, and find hits;
  - font size changes go through `set_metrics` and change line height, with the caret preserved;
  - tab width affects layout (if part of the config);
  - a seeded randomized test of config changes + paint plan invariants.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-027/build/report.md` with the config schema, theme table, persistence rules, and limitations.
