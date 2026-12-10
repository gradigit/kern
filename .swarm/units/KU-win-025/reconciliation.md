# KU-win-025 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: default equivalence, custom breaks, clusters, run advance, golden replay | 764 tests, 0 failures; 39 A/B entries identical against pristine HEAD; shaped-run kerning tests (AV -> 10); recording painter golden | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout, kern-shell golden/tests, Cargo files (dev-deps), .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (2 S2, 3 S3, 5 S4). Replay duplicate-key bug, JSON panic, per-cluster run advance, tab stops and invalid advances all fixed.
- Technical: approve with changes (14). The shaped-run API redesign fixed the central kerning defect; replay moved to dev-only with serde, validated fixtures, cache, docs and A/B coverage fixed.
- Regression: pass-with-findings (F-RR-001 hex4 panic fixed by the serde move). Default layout byte-identical.
- Brainstorm: next units renderer R1a, then settings/theme; bring-up first if Windows hardware appears.

## Notes
- Widths 0/+inf are covered by `layout_contract.rs`, not the big-fixture A/B.
- `ReplayMetrics` only replays runs equal to the fixture text.
- Duplicate JSON keys still last-win (serde default).
- Bidi remains a separate architecture item.

Verdict: ACCEPTED.
