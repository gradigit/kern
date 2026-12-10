# KU-win-028 plan

## Approach A (chosen)
- `kern-shell/src/settings_sheet.rs`: `SettingsSheet { open: bool, selected: Row, rows: [Theme, FontSize, TabWidth, ReadableWidth] }`, `SettingsRow` with label/value/step/apply.
- Events: `SettingsOpen`, `SettingsClose`, `SettingsMove(i32)`, `SettingsAdjust(i32)`, `SettingsActivate`.
- The App routes keys to the sheet while open (modal), applies changes through the KU-win-027 path (palette, metrics, config), and emits `SaveConfig` only on a successful apply.
- Paint: `PaintPlan.sheet: Option<SheetPaint { rect, rows: Vec<SheetRowPaint { label, value, selected }>, footer }>`; the GDI host draws it after the editor.
- Keymap (kern-view input or shell): Ctrl+, opens; while open: Up/Down/Tab, Left/Right or -/+, Enter, Escape.
- Tests per the brief.

## Approach B (rejected)
- A child window/dialog: Windows-only, unverifiable here.

## Risks
- Modal routing must not swallow Ctrl+S (save) or Escape semantics incorrectly; define the matrix.
- Font size changes re-layout (~230 ms on the 3.8 MB fixture); acceptable for a settings action, document it.
- Paint sheet over the find strip and composition; define stacking.
- Config save failure must be visible, not silent.

## Rollback
Revert the commit; the settings model remains.
