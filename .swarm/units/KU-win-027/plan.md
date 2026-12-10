# KU-win-027 plan

## Approach A (chosen)
- `kern-shell/src/config.rs`: `Config { theme: ThemeChoice, font_size: f32, tab_width: usize, readable_width: Option<f32>, version: u32 }` with serde (already a dependency) and `#[serde(default)]`; `Config::default`, `load(path) -> (Config, Vec<Warning>)`, `save_atomic(path, &Config)`, `config_path() -> PathBuf` from env (APPDATA / XDG_CONFIG_HOME / HOME).
- `kern-shell/src/theme.rs`: `ThemeChoice { Light, Dark, HighContrast, Custom }`, `Palette { background, text, caret, selection, find_hit, find_active, composition, marker, ... }`, `Palette::for_choice`.
- `App` owns `Config` and `Palette`; `Event::SettingsChanged(Config)` recomputes metrics (font size) and repaints. `Effect::SaveConfig`.
- `PaintPlan` uses palette colors; `Style` maps to palette entries.
- Tests per the brief, with a temp-dir helper under the repo scratch dir (no /tmp).

## Approach B (rejected)
- A Win32 settings dialog now: unverifiable on this host and much more surface for little value.

## Risks
- `set_metrics` with a changed font size must rebuild layout and clamp the caret (already tested in KU-win-023).
- Config path env tests must not leak between threads: use a serialized env guard or inject the base dir explicitly.
- Theme colors in goldens: update goldens deliberately.
- serde unknown-field behavior: default is ignore; assert it.

## Rollback
Revert the commit; hardcoded appearance remains.
