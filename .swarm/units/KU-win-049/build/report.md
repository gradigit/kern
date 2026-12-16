# KU-win-049 build report - per-event attribution of the command mix

Status: **COMPLETE** (instrumentation + attribution).

## Change
`shell-bench`'s `command_mix` times each script event class and prints the totals to stderr
(`mix/<name> <ms> total over 20 steps`). No production code changed.

## Evidence (10x fixture, 37.9 MB, runs 3, later runs under load)
First run: text 205.04, left 0.54, right 0.26, backspace 272.09, down 59.26, up 55.91,
undo 185.29, redo 270.84 ms. Later runs ~15-25% higher under load; the shape is stable.
command_mix p50 1,257 ms.

Reading (per event, dividing by 20): text ~10-12 ms, backspace ~14-16, undo ~9-12,
redo ~14-16, down/up ~2.5-3.6, left/right ~0.01-0.03. `command-bench` measures the same
editor commands at 2.3 ms (edit) and 0.5 ms (move), so the App layer adds roughly 4-6x
on top of each edit, spread across every edit event.

## Conclusion
No single dominant phase remains: backspace and redo are the worst (same-length edits,
where the exact dirty comparison scans the whole document). The next optimization is the
dirty comparison itself (a content digest maintained by the block index) or an
incremental text mirror, followed by the remaining App per-edit bookkeeping.
