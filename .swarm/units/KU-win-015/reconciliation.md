# KU-win-015 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | differential vs fresh Layout, reuse identity, height summary, reveal/definition invalidation, anchoring | 426 tests, 0 failures; differential over seeded edit sequences; 15 incremental tests; all six S2/S3 repros pass; idle sync 0.066 ms | complete |
| AC-3 | bench full vs one-block vs multi-block sync, >= 20x | one-block sync 4.16 ms vs 247.5 ms full build = 59.5x (gate 20x); 16-block 6.2 ms; marker-block 31.1 ms (claimed-block limitation) | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-layout + .swarm only | complete |

## Review disposition
- Adversarial: FAIL (3 S2, 2 S3, 1 S4). Delta derivation, reveal key, zero-block definitions, moved-block maps, caret clamping and infinite height all fixed and re-verified.
- Technical: changes requested (1 High, 3 Medium, 12 others). High and Mediums fixed except the kern-core seam (deferred, DENY crate); idle early-out, mapping surface, anchor pinning, key completeness, dead cache and report issues fixed.
- Regression: pass, no findings (wrap extraction byte-identical over 731,728 lines).
- Brainstorm: next units kern-view integration, then the kern-core definition seam, shell M0 runner-up.

## Notes
- One-block sync rose from ~1.3 ms to ~4.2 ms after the fix round because keys and delta rules are more conservative; still 59.5x a full build. Order-statistic slots are the next optimization.
- Claimed blocks still pay a ~30 ms definition-map rebuild until the kern-core seam lands.
- `BlockHeights` duplicates the Fenwick in `HeightSummary` (deferred cleanup).

Verdict: ACCEPTED.
