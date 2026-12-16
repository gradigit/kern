# KU-win-045 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: normalizer table, idempotence, decoration, export round trip, seeded randomized | 1,367 passed, 0 failed, 4 ignored on the combined 045+046 tree (83 suites; log `.swarm/scratch/KU-win-046/gate-tests.log`); 18 math unit tests; decoration/spec oracles extended with math options; wrap golden re-blessed deliberately | complete |
| AC-4 | Windows capture shows rendered math | 556 math-hue pixels in the math capture (inline rows 57-72, block 120-136) vs 0 in the `\$`-escaped control; rendered formula ends at x=276 vs x=400 raw inline, block 192 vs 314 | complete |
| AC-5 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-6 | No file outside OWN scope | kern-core, kern-layout, kern-shell, LIMITATIONS.md, .swarm | complete |

## Review disposition
- The subagent review fan-out could not run in this session ("free usage limit reached"), so the orchestrator did the
  review pass itself: parser/normalizer bounds (truncation at 4096 bytes is char-boundary safe), display-map atomicity
  (math entries are split at line breaks and each is atomic), paint/layout style agreement (math italic is in
  `ShapeStyle::from_set`, so paint shapes what layout measured), and the math palette contrast assertions.
- No S1/S2 found. Contrast-checked math and diagram roles are asserted in the theme tests.

## Notes
- The normalizer is an approximation, documented in the mapping table and LIMITATIONS.md: no math font or stacked
  fractions, display math not centered, a formula is one unbreakable atom in the hidden view, multi-line formulas
  normalize per line, formulas over 4 KiB truncate, unbalanced ones show source.
- The wrap-defaults golden was deliberately re-blessed because math changes layout.
