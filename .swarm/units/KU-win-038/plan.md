# KU-win-038 plan

## Approach A (chosen)
- `Event::New`, `Event::NewConfirmed(Choice)` where `Choice::{Save, Discard, Cancel}`, and `Effect::ConfirmNew`.
- Reuse the existing close-confirmation machinery if it is already generic (`CloseChoice` / `ConfirmClose`); otherwise add a pending-action enum so one prompt serves Close and New.
- Reset: `EditorState::new(empty text, width, metrics)`, path `None`, saved_text empty, history cleared, scroll 0, caret 0.
- `Action::New` in the command registry; `Ctrl+N` in `shell_shortcut`.
- Win32: translate Ctrl+N (type-checked).

## Approach B (rejected)
- Opening a new window per document: tabs/multi-window are a product decision.

## Risks
- The prompt must be re-entrant-safe with an in-flight save and with the settings sheet/find bar open.
- Losing the "pending path" for save-after-prompt.
- Undo history must not leak across documents.
- Recents must not gain an Untitled entry.

## Rollback
Revert the commit; New is additive.
