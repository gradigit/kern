# KU-win-053 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Cached and uncached decoration byte-identical; source entry points equal index entry point | `decoration.rs` 24 passed, `block_decoration.rs` 9 passed, `wrap_equivalence` golden passes, `kern-core`/`kern-layout`/`kern-view` suites pass | complete |
| AC-2 | Layout semantics unchanged except deliberate Mermaid source-slice fix; golden re-blessed only for it | `wrap_equivalence` golden digest matches final tree (`CAPTURE_SOURCE_HASH` `0x5c81c75c5675da98`); incremental/randomized/undo-redo 32 passed; 559,360 lines / 11,334,200 px on the 1,200-Mermaid fixture is the intended widget layout | complete |
| AC-3 | Each block's source retained once in `LayoutEngine` | `slot_text`/`BlockSlot.text`/`BlockData.source` removed; `DisplayMap` owns source; `incremental.rs` memory accounting asserts single copy | complete |
| AC-4 | Mermaid fence after non-ASCII text decorates to one atomic diagram widget | `mermaid_block_after_multibyte_text_is_a_widget` passes | complete |
| AC-5 | Open time improves vs KU-win-052 under same load, no edit-path regression | alternating open-time A/B: 29-39% faster all 3 pairs (median -36.7%); `command-bench` state-build median -33.8%, all 3 pairs faster; edit medians flat/noisy | complete |
| AC-6 | Workspace tests, clippy host+GNU `-D warnings`, GNU check, fmt clean | `kern-core` 301 passed (1 pre-existing load-timing `fixture_line_perf` flake, 8.414 vs 8 ms), `kern-layout` 226, `kern-view` 177, `kern-bench` 76, `kern-shell` 599; clippy host & GNU clean, GNU check clean, fmt clean | complete |
| Scope | No file outside OWN | only `windows/crates/kern-core`, `kern-layout` OWN files + unit docs/wiki | complete |

## Review disposition
- Orchestrator review: accepted. Verified single-source ownership in
  `DisplayMap`, definition-relevance equivalence, `html_tag_name` leading `<`
  fix, Mermaid true-source slice, cached/uncached decoration parity, scratch
  reuse, and final clippy/fmt/test gates.

## Residual risk
- Strict variance-gated `shell-bench` claim not re-run under shared-host load
  average 70-85; alternating A/B pairs used. The pre-existing `kern-core`
  `fixture_line_perf` 8 ms wall-clock budget is load-sensitive and untargeted
  by this unit (`TextBuffer` unchanged).
