# KU-win-051 brief

## Objective
Remove the remaining O(n) dirty comparison on same-length edits by keeping the save point as a rope snapshot and comparing rope chunks (pointer-equality shortcut for shared chunks), and restore the shell-bench stderr contract by making per-event mix attribution opt-in.

## Why
KU-win-049 attribution and KU-win-050 shell-bench data showed backspace/redo (which return the document to the saved length) were ~2.8 ms slower than text/undo per event because `App::refresh_dirty` scanned all 38 MB with `eq_str` whenever the byte length matched the save point.

## File scope
- OWN: `windows/crates/kern-core/src/buffer.rs`, `windows/crates/kern-shell/src/app.rs`, `windows/crates/kern-shell/src/bin/shell-bench.rs`, `.swarm/units/KU-win-051/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `TextBuffer::eq_buffer` is byte-exact, allocation-free, and uses shared-chunk pointer equality only as a proof of equality; unit tests cover cancelled edits, separate allocations, multibyte and fragmented ropes.
- AC-2: `App::saved_text` is a rope snapshot taken at open/new/save confirmation (snapshot of live rope when unchanged during save); dirty contract tests still pass.
- AC-3: `shell-bench` default stderr is empty and stdout is one JSON document; attribution remains available behind `KERN_BENCH_MIX_ATTRIBUTION`.
- AC-4: `shell-bench` at 37.9 MB shows the same-length event cost drop.
