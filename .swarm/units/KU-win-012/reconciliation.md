# KU-win-012 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: tiling, widths, monotonicity, round trip, surrogate clamp, affinity, lines, naive differential, spec sweep | 282 tests, 0 failures (1 ignored golden regen); 8,537 display maps over all 1,322 spec examples; piece-derived oracle; astral/CRLF/tab cases | complete |
| AC-3 | `display_map_ms` in bench | p50 1.6195 ms via `build_cached` (cached decoration + display build); variance gate PASS | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-core, kern-bench/src/bench.rs, .swarm (program.md orchestrator bookkeeping) | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S3, 3 S4). The CR/CRLF line bug was fixed; the oracle now derives from pieces; overflow is rejected; widget-owned CR is documented.
- Technical: accept with minor revisions (1 Medium, 10 others). All accepted items fixed: CR bug, overflow, range/caret/display-string helpers, piece-derived oracle, cached construction, doc corrections.
- Regression: pass-with-findings (all S4). Previous conformance stats byte-identical; +19 display tests; harness schema unchanged.
- Brainstorm: next units kern-layout M0 over DisplayMap (with accessor/range prerequisites), then kern-view M0 + kern-shell Win32 skeleton (GNU target type-checks on this Linux host).

## Notes
- `display_map_ms` is not comparable to the pre-fix 0.288 ms because it now includes the cached decoration walk.
- Deferred: source identity beyond length, sentinel ambiguity, hidden-marker identity, per-entry memory, corpus CRLF/tab coverage, per-entry checkpoints.
- The fix subagent's final report write was malformed; the orchestrator verified the source fixes, re-ran the gates, and repaired the report.

Verdict: ACCEPTED.
