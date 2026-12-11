# KU-win-033 plan

## Approach A (chosen)
- `commands.rs`: `Action` enum (one variant per command), `Command { action, label, detail, when: fn(&CommandContext) -> bool }`, `CommandContext { has_document, is_dirty, picker_open, read_only_config }`, `COMMANDS: &[Command]`, `command_for(action) -> &Command` (reverse table), `available(ctx) -> Vec<&Command>`.
- `PickerKind::Commands`; the palette page lists available commands, filters on label+detail, and accept dispatches via an exhaustive `match action`.
- Dispatch reuses existing App entry points (the same ones the shortcuts use) so behavior can't diverge.
- Tests per the brief.

## Approach B (rejected)
- A dynamic `Vec<Box<dyn Command>>` registry: harder to test exhaustively; a static table with an exhaustive match is better.

## Risks
- Dispatch duplication with shortcut handlers: route both through one function.
- Availability predicates need a context that is cheap to compute.
- Palette action side effects (quit, open dialogs) in tests: use effects, not real Win32.
- Ordering/stability of the list.

## Rollback
Revert the commit; shortcuts remain.
