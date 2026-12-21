# KU-win-052 brief

## Objective
Remove the per-edit suffix drain/re-push allocations in `BlockIndex::apply_edit` by splicing the replaced block range in place and shifting the kept suffix in one pass.

## Why
KU-win-050 left `command-bench` edits at ~0.65-0.72 ms at 270,960 blocks; `apply_edit` drained the suffix into three temporary vectors (`blocks`, `convergeable`, `checkpoints`) and pushed them back on every edit, an O(suffix) allocation/copy even for a one-character edit.

## File scope
- OWN: `windows/crates/kern-core/src/block_index.rs`, `.swarm/units/KU-win-052/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `apply_edit` preserves ids when the replaced block kinds line up, keeps suffix checkpoints/convergeability aligned, and shifts suffix ranges by the edit delta.
- AC-2: All kern-core, kern-view randomized/undo-redo and workspace tests pass.
- AC-3: `command-bench` at 37.9 MB shows the edit path improvement.
