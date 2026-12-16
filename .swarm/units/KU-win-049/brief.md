# KU-win-049 brief

## Objective
Attribute the remaining linear share of the shell-bench command mix by timing each script event class, then record the result.

## File scope
- OWN: `windows/crates/kern-shell/**`, `.swarm/units/KU-win-049/**`
- DENY: everything else

## Outcome
Per-event totals at 10x (37.9 MB, 20 steps, p50-ish run): text 205, backspace 272, undo 185, redo 271, down 59, up 56, left/right < 1 ms. Edits are 10-16 ms each while the editor command itself is ~2.3 ms (command-bench), so the residual cost is App-level per-edit bookkeeping and is spread across every edit event - there is no single dominant phase left. Backspace/redo (same-length edits) are the worst because of the exact dirty comparison over 38 MB.
