# KU-win-016 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: seam identical output, rebase cases, view differential, no definition rebuild for claimed blocks | 447 tests, 0 failures; view replay 60,000 commands / 0 mismatches; engine 12,000 syncs fresh; rebase 14,271 accepted / 0 holes | complete |
| AC-3 | command throughput >= 10x over 3.9 cmd/s | mixed p50 123.8 cmd/s = 31.6x (runs 115.8-125.3); marker sync 6.1 ms (was 31-35), 60.7x one-block speedup | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-core, kern-layout, kern-view, .swarm | complete |

## Review disposition
- Adversarial: FAIL (2 S2, 2 S3, 1 S4). Multi-line-label stamp and crossing-span claim bugs fixed and re-verified; constructor revision fixed; work counter made falsifiable; idle map contract fixed.
- Technical: approved with minor findings (13 Low). Work-counter blindness, span consistency, rebase docs, fallback test, `EditorState::new` parse and caret assertion fixed.
- Regression: pass-with-findings (1 S2, 2 S3, 3 S4). The S2 is the same multi-line-label stamp bug (fixed); double-applied `last_edit` fixed.
- Brainstorm: next units Perf Tier 0+1 profiling and Shell M0; save/clipboard runner-up.

## Notes
- Definition edits still rebuild the map and all slots (~1 full layout).
- Multi-edit batch syncs refresh once.
- The 21 ms keystroke is dominated by `apply_edit` (~16.5 ms); profiling is the next performance unit.
- The known `kern-bench` load-dependent variance test appeared once in parallel runs and passes standalone.

Verdict: ACCEPTED.
