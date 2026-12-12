# KU-win-040 plan

## Approach A (chosen): audit the actual reparse range
- `BlockIndex` already reparses from the edit to a convergence point. Track and expose the block index range it touched (`last_reparse_range`), plus the existing `last_edit` envelope.
- Layout fast path: blocks
  - before `edit_start`: untouched (parsing is forward-only).
  - within `[edit_start, reparse_end]`: audited/rebuilt with the full key check.
  - after `reparse_end`: content provably unchanged, so reuse the slot and shift ranges by the net delta.
- Definition spans can reach outside the reparse range: keep the cheap overlap audit for blocks intersecting a definition span (bounded by the number of definitions).
- Multi-edit batches keep the general path.

## Approach B (rejected)
- Removing the audit: reopens the distant-reparse S2.

## Risks
- `reparse_end` must be conservative (never under-report). A checkpoint-resume convergence must include any block whose state was consulted. Tests compare against a full scan.
- The shift for the suffix must use the net delta only when block count is unchanged after `reparse_end` (assert).
- Definitions: a multi-line label crossing blocks; the overlap audit must be per definition span.

## Rollback
Revert the commit; the conservative full audit remains correct (just slower).
