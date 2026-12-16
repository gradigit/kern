# KU-win-048 brief

## Objective
Make a caret move (reveal-only sync) O(window) instead of O(n) in `LayoutEngine`: when the index revision, width, metrics, inset and text sizes are unchanged, trust the documented lineage contract, skip the per-block unchanged scan and the candidates scan, and re-key only the blocks the old/new caret or a previous reveal key can touch.

## Why
KU-win-047 attributed the large-file per-event cost: at 37.9 MB, `move-right` was 5.21 ms and `move-down` 7.04 ms in `command-bench`, all of it O(n) slot auditing in the general path even though no edit had happened.

## File scope
- OWN: `windows/crates/kern-layout/**`, `.swarm/units/KU-win-048/**`
- DENY: everything else

## Acceptance criteria
- AC-1: A reveal-only sync re-keys only the caret window; `bounded_window` is at most 5 blocks in a 10k+ block document and `blocks_rebuilt <= 3` (new test `a_caret_move_in_a_large_document_touches_only_the_caret_window`).
- AC-2: The layout equals a fresh full `Layout` after the move (differential oracle).
- AC-3: All existing kern-layout tests pass (reveal semantics, incremental == full differential suite, summary round-trip).
- AC-4: `command-bench` at 1x/5x/10x shows the improvement; `shell-bench` command_mix re-measured.
- AC-5: Full workspace gate (release build, `cargo test --workspace`, clippy host + GNU, GNU check, fmt).
- AC-6: No file outside OWN scope.
