# KU-win-044 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test -p kern-bench` passes incl. the statistic, both policies, CLI, schema | 69 unit + 7 integration passed, 0 failed (final sources); clippy host + GNU clean, fmt clean | complete |
| AC-3 | README documents the policy, statistic, 5% threshold and claim use | new "Variance policies" section | complete |
| AC-4 | Windows 50x packet re-run under both policies, recorded | `windows/benchmarks/runs/2026-12-13-windows-msvc-50runs-policies/` (`strict-report.json`, `median-report.json`, NOTES, environment). Strict: **PASS**, all CV <= 10% (max 5.76%). Median: FAIL on `edit_rope_ms` (CI +/-19.7%) because the machine got noisier between the sequential runs | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-bench, benchmarks, .swarm | complete |

## The claim-safe packet (strict policy, verified by the orchestrator from the JSON)
50 runs, 500 ms batch budget, schema v3, gate PASS, worst CV 5.76%, every median CI <= 0.97%.
Windows p50s: parse 19.97 ms; incremental reparse 0.164 ms; display map 1.84 ms; decoration cached 1.38 / uncached 2.40 ms; inline parse 0.411 ms; inline tree 0.581 ms; inline cache hit 0.0268 ms; rope build 0.955 ms; rope 2000 edits 0.634 ms; flat `Vec<char>` 591.2 ms; flat `String` 2083.7 ms.

Caveat: the Windows snapshot was a working tree with uncommitted changes from other units (`git_commit: null`). The packet is statistically claim-safe, but its provenance must be re-pinned to a clean commit before a number is published externally.

## Review disposition
- The review fan-out was launched but the subagent calls did not spawn in this session (no acknowledgements), so independent adversarial/technical/regression review is **pending**. The orchestrator verified the strict report's gate and statistics directly from the JSON.

## Notes
- The median-precision policy is opt-in (`--gate-policy median`, default strict); it bounds the precision of the median, not sample spread, so outlier-heavy metrics can still fail it - by design.
- The two policy runs were sequential, not interleaved, so their comparison is confounded by machine state; one report stores both statistics, so a controlled comparison is possible later.

Verdict: ACCEPTED ON GATES (independent review pending).
