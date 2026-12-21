# KU-win-051 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Exact allocation-free rope comparison | `buffer::tests::eq_buffer_is_exact_and_skips_shared_snapshot_chunks` passes; full kern-core suite passes | complete |
| AC-2 | Save point is a rope snapshot; dirty contract holds | `file_lifecycle` 20 passed incl. exact dirty contract and in-flight save tests | complete |
| AC-3 | Bench stderr contract restored | `shell_bench` 5 passed; attribution opt-in via `KERN_BENCH_MIX_ATTRIBUTION` | complete |
| AC-4 | Same-length event cost drops | shell-bench command_mix p50 207.311 -> 126.445 ms; backspace/redo ~3.5 -> ~1.7 ms/event | complete |
| Scope | No file outside OWN | buffer.rs, app.rs, shell-bench.rs only | complete |

## Review disposition
- Orchestrator review: accepted; also fixed the pre-existing KU-win-049
  shell_bench stderr regression uncovered by the full workspace run.
