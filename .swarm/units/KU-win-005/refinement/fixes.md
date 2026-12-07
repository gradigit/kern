# KU-win-005 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 (S2/High, blocking)** Autolink frame is pushed as `InlineKind::Autolink` but `TagEnd::Link` pops `InlineKind::Link`, so the frame is never removed and later leaves overlap it. Fix the frame matching (pop the innermost matching frame; treat autolink/link ends correctly). Add regression tests for `<https://x> *a\*b*`, `~~<https://x> \`c\`~~`, `[a <https://x> *b*](u)`, email autolinks, and the fuzz seed `0xfeed5eed` case if reproducible.
- **F-AR-003 / F-TR-004 (S4/Low)** `content_hash` docs claim container nesting is excluded; block slices include `> `/`- ` markers. Fix the wording (behavior is correct).
- **F-TR-005 (Low)** `parser.rs` claims autolink literals are enabled; correct the doc to the actual option set.
- **F-TR-006 (Low)** The 200-block bench sample contains no code/table blocks. Use a stratified sample across block kinds (paragraph, heading, list, quote, code, table) and keep the count fixed.
- **F-TR-007 (Low)** Inline tests assert structure only. Add an independent tiling oracle: spans sorted, non-overlapping, in-block, and the covered regions match the expected content regions for a set of golden documents.
- **Regression note** `Block` gained a private field; document that external struct-literal construction is no longer possible (no in-repo consumer).
- **Report** Re-derive the KU-win-004 ratio: `incremental_reparse_ms` improved from ~0.105 ms to ~0.051 ms after the block-index refactor (~580x vs full parse); record it with provenance.

## Deferred (own units)
- **F-AR-002 / F-TR-002 (S3/Medium)** Cross-block reference links: build a document-scoped definition map and pass a broken-link callback. Unit KU-win-006.
- **F-TR-003 (Medium)** Flat spans lose ancestor constructs (`**a *b* c**`): node arena with parent/open-close roles. Decoration-model unit.

## Rejected
- None.
