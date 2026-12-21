# KU-win-051 build report - rope-snapshot dirty check + bench stderr contract

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
- `kern-core/src/buffer.rs`: `TextBuffer::eq_buffer` compares two ropes chunk by
  chunk, skipping the byte comparison for chunks that share the same allocation
  (a rope snapshot's untouched leaves); still byte-exact for every chunk.
  New unit test `eq_buffer_is_exact_and_skips_shared_snapshot_chunks`.
- `kern-shell/src/app.rs`: `saved_text: String` -> `saved_text: TextBuffer`;
  initialized from a snapshot of the live rope at construction, open, new
  document and confirmed save (on save, snapshot the live rope only when the
  current text equals the written text; otherwise build a buffer from the
  pending write). `refresh_dirty` uses `eq_buffer`.
- `kern-shell/src/bin/shell-bench.rs`: per-event `mix/*` stderr attribution is
  gated behind `KERN_BENCH_MIX_ATTRIBUTION`, restoring the empty-stderr / one
  JSON document contract asserted by `tests/shell_bench.rs`.

## Evidence
- `cargo test -p kern-core --lib buffer::tests`: 18 passed.
- `cargo test -p kern-shell --test file_lifecycle`: 20 passed (including
  `dirty_is_exactly_the_difference_from_the_saved_text`).
- `cargo test -p kern-shell --test shell_bench`: 5 passed (was 3 failures from
  KU-win-049's unconditional stderr attribution).
- Full workspace gate: 1,373 passed; 0 failed; 4 ignored; clippy host + GNU
  `-D warnings`, GNU check and fmt clean.
- `shell-bench` 10x fixture (37.9 MB), 10 runs / 2 warmup, before the
  KU-win-052 splice: command_mix_ms p50 **126.445 ms** (min 121.282, max
  131.346, CV 2.78%) vs KU-win-050's **207.311 ms** and KU-win-049's
  **1,257 ms**; variance gate passed. Per-event mix: text 25.98, backspace
  34.43, undo 25.66, redo 33.97, down 0.62, up 0.40, left 0.20, right 0.15 ms
  over 20 steps (backspace/redo now ~1.7 ms/event vs ~3.5 ms/event).

## Review disposition
- Orchestrator review: `eq_buffer` returns false on any byte mismatch and
  requires equal byte lengths; the pointer shortcut can only skip a comparison
  for identical addresses, so it cannot hide a difference. Save-point updates
  keep the exact contract when edits happen during an in-flight write.
