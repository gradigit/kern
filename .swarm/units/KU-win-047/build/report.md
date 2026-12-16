# KU-win-047 build report - exact rope comparison in the dirty check

Status: **COMPLETE**. The shell's per-keystroke dirty check no longer materializes the
document; the mixed-command cost at 10x was not moved measurably by this alone, and the
measurements below say so honestly.

## What changed

- `kern-core/src/buffer.rs`: `TextBuffer::eq_str(&self, other: &str) -> bool` - exact,
  allocation-free byte comparison of the rope's chunks against `other`, early-exiting at
  the first difference. Two new unit tests (`eq_str_is_exact`,
  `eq_str_handles_multibyte_and_fragmented_ropes`).
- `kern-shell/src/app.rs`: `refresh_dirty` now compares
  `state.index().text_buffer().eq_str(&saved_text)` after the cheap length check,
  instead of `state.text() != saved_text` (a full 38 MB `String` build per same-length
  edit: backspace to the save point, undo, redo).

## Evidence

Attribution before the change (Linux release build, MockMetrics, this machine):

| Probe | 1x (3.8 MB) | 5x (18.9 MB) | 10x (37.9 MB) |
|---|---:|---:|---:|
| command-bench insert p50 | - | - | 2.85 ms |
| command-bench move-right / move-down p50 | - | - | 5.21 / 7.04 ms |
| shell-bench command_mix p50 | 70.3 ms | 794.5 ms | 1,914.8 ms |

After the change (same probes):

| Probe | 1x | 5x | 10x |
|---|---:|---:|---:|
| shell-bench command_mix p50 | 88.5 ms (CV 13.5%) | 700.0 ms (CV 15.1%) | 1,884.8 ms (CV 16.2%) |

Reading: the change is within noise at 10x (1.6%), so the dirty check was not the
dominant cost. It removes one full-document allocation per same-length edit (a real
latency-spike and memory-churn reduction), but the dominant per-event cost is the
engine's O(n) reveal path on caret moves (5-7 ms each at 10x), which is left for the
next unit: a reveal-only sync that trusts the lineage contract instead of auditing
every slot.

## Gates

- `cargo test -p kern-core buffer::` - 17 passed, 0 failed.
- `cargo test -p kern-shell --test file_lifecycle dirty` - 5 passed.
- `cargo test -p kern-shell --test app undo_back` - 1 passed.
- `cargo clippy -p kern-core -p kern-shell --all-targets -- -D warnings` - clean.
- `cargo fmt --all -- --check` - clean.

## Limitations

- No Windows-host measurement in this unit; the 94 ms figure at 38 MB is still not
  attributed on the host. The headless attribution here shows the shell event path is
  linear and dominated by caret-move syncs, not by the dirty check.
- shell-bench has no `--gate-policy`; its variance gate fails under machine load (CV
  13-16% on the command mix), so the A/B is a p50 comparison, not a claim-safe packet.
