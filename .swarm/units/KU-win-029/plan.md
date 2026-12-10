# KU-win-029 plan

## Approach A (chosen)
- kern-view: `EditorState::link_at(offset) -> Option<&LinkInfo>` (walk the inline tree links; nearest enclosing link wins), `link_url(link) -> &str`.
- kern-shell: `Event::LinkClick { offset, modifiers }`; policy `Ctrl+Click` opens (plain click positions the caret); `Effect::OpenUrl(String)`; scheme allowlist (http/https/mailto; `file:` refused for now).
- Status: `StatusInfo { path, dirty, line, column, selection_chars, encoding, line_ending }` computed from App state; `PaintPlan.status: Option<StatusPaint { rect, items: Vec<(label, value)> }>`; viewport height reduced by `STATUS_HEIGHT`.
- Win32 host: `ShellExecuteW` for OpenUrl, `IDC_HAND` cursor over links, status bar painting in GDI.
- Tests per the brief.

## Approach B (rejected)
- Clicking links directly without a modifier: conflicts with caret placement in an editor.

## Risks
- Link offsets are absolute bytes from the inline parse; the click point maps through layout to a source offset first.
- Reference link URL comes from the DefinitionMap (already resolved in LinkTarget).
- Status line path may be long: elide in the middle, test.
- Viewport shrink must interact with the find strip and the settings sheet.
- Scheme policy must be tested (no `javascript:` etc.).

## Rollback
Revert the commit; link spans and status data remain in the core.
