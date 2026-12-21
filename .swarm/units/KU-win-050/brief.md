# KU-win-050 brief

## Objective
Make same-block-count edits O(window) in `LayoutEngine` instead of rewriting the trailing source/char ranges, line prefixes and display prefixes of every suffix block: lazy suffix range shifts (Fenwick trees) and Fenwick prefix counts for visual lines and display units, with point fixes for caret/reveal blocks outside the contiguous reparse window.

## Why
KU-win-048 made caret moves O(window), but every edit still shifted every trailing slot and rewrote two flat prefix arrays from the first changed block to the end (`command-bench` at 37.9 MB: insert/backspace/undo ~0.7 ms, `shell-bench` command_mix 1,257 ms before the dirty-snapshot unit). At 270k blocks, the suffix rewrite dominates the per-edit layout sync.

## File scope
- OWN: `windows/crates/kern-layout/**`, `.swarm/units/KU-win-050/**`
- DENY: everything else

## Acceptance criteria
- AC-1: A single-character edit in a >5k-block document takes the bounded path with a small window and rebuilds no suffix block (lazy shifts updated instead), tested by `typing_edits_do_not_touch_the_suffix_in_a_large_document`.
- AC-2: Source/char queries and all line/display lookups equal a freshly built `Layout` after mixed edits (same-count, multibyte, structural, deletions), tested by `line_and_display_lookups_match_a_rebuilt_prefix_after_edits` and the existing differential/randomized suites.
- AC-3: All existing kern-layout, kern-view randomized and kern-shell command suites pass.
- AC-4: `command-bench` and `shell-bench` at 37.9 MB show the expected improvement over KU-win-048/049.
