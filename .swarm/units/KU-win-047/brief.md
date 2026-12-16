# KU-win-047 brief

## Objective
Attribute and reduce the app-level per-keystroke cost at large document sizes: replace the full-document text materialization in the shell's dirty check with an exact, allocation-free rope comparison.

## Attribution (measured 2026-12-17, Linux release, MockMetrics)
- `command-bench` (kern-view, 37.9 MB / 270,960 blocks): insert 2.85 ms, backspace 3.20, undo 3.33, move-right 5.21, move-down 7.04 - the view engine is ~3 ms/edit, ~5-7 ms/move.
- `shell-bench` (kern-shell, command mix of 160 events): 1x 70 ms, 5x 794 ms, 10x 1,915 ms - linear in document size, i.e. the shell event path, not the engine, carries the O(n) cost.
- `App::refresh_dirty` ran `state.text() != saved_text` on every same-length edit (backspace to the save point, undo, redo): a full document copy (38 MB at 10x) per such event.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-shell/**`, `.swarm/units/KU-win-047/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `TextBuffer::eq_str` compares exactly (equal, prefix, suffix, same length different content, multibyte, fragmented rope), allocation-free, early exit.
- AC-2: `refresh_dirty` uses it; the existing dirty semantics tests (type+backspace clears dirty, undo to save point clears, redo dirties) pass unchanged.
- AC-3: `cargo test -p kern-core`, the kern-shell dirty tests, clippy `-D warnings` and fmt pass.
- AC-4: shell-bench command_mix re-measured at 1x/5x/10x and recorded, win or wash.
- AC-5: No file outside OWN scope.
