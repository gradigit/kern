# KU-win-056 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Public single-slot `InlineChildren`/`InlineRanges` wrappers with iteration/membership/len/empty and `PartialEq<Vec<_>>`; in-place `shift_and_merge` with unsorted fallback | new `inline::tests::single_slot_storage_supports_iteration_and_membership` and `shift_and_merge_merges_sorted_and_unsorted_ranges` pass; 33/33 inline tests pass | complete |
| AC-2 | Inline folding/escape/span/tree/subtree-text fast paths avoid per-block temporary allocations | `IndexStack`, `RangeBuf`, in-place escape raw merge, 0/1-child span fast path, ordered `build_parse`; public parse probe 2,390,980 allocs (8.8/blk) / 5,119.2 MB vs 10.5 allocs/blk earlier; code inspected | complete |
| AC-3 | `InlineCache` reuses one fold buffer; cache parse <10 allocs/blk and `LayoutEngine::new` <20 allocs/blk on 37.9 MB fixture | `enginealloc` after: cache parse 2,624,191 allocs (9.68/blk) / 4,410.3 MB (was 17.41 allocs/blk / 4,934.4 MB); `LayoutEngine::new` 5,381,628 allocs (19.86/blk) / 6,474.6 MB (was 27.59 / 6,998.7 MB); `abbench` LayoutEngine::new 5,381,628 allocs | complete |
| AC-4 | Reference-link resolution authoritative from map with no duplicate clones; reference tests pass | callback returns empty borrowed strings; `link_target` uses `CowStr::into_string` and definition destination/title with event fallback; `reference_links` 15/15 passed standalone; lib tests reference/image/epoch tests pass | complete |
| AC-5 | Regression tests for wrappers, merge fallback, scratch reuse; core/layout suites incl. golden digest; host+GNU clippy, GNU check, fmt clean | new `scratch_frame_buffer_reuse_matches_fresh_parses` passes; `kern-core` lib 230 passed; `kern-layout` full suite passed incl. `wrap_equivalence` golden digest + doc-test; host clippy exit 0; GNU check exit 0; GNU clippy exit 0; `cargo fmt --all -- --check` exit 0 | complete |
| AC-6 | Paired before/after probe shows allocation/byte reduction with identical output and checksum | `abbench` after: blocks 270960, lines 547440, height 11095800.000, checksum 053c2612e7444c7b identical to HEAD; LayoutEngine::new 7,476,193 -> 5,381,628 allocs, 6,998.7 -> 6,474.6 MB; cache parse 17.41 -> 9.68 allocs/blk | complete |
| Scope | Only OWN paths and unit docs/wiki | modified `windows/crates/kern-core/src/inline.rs`, `windows/crates/kern-core/src/cache.rs`; `.swarm/units/KU-win-056/**`; `.swarm/program.md`; `wiki/log.md` | complete |

## Review disposition
- Orchestrator review (subagent reviews unavailable): accepted. Audited
  range merge sorted/fallback paths, span fast paths against
  `own_regions_into`, escape raw-region scanning against the removed
  `escape_ranges`, ordered tree construction/parent links, scratch clearing
  across cache hits/code-block skips, and reference-link callback resolution.
  Fixed one clippy `needless_borrow` (`escape_is_text(frames, ..)`) and
  re-ran host/GNU clippy and GNU check clean.

## Residual risk
- Shared-host load affects wall-clock timings; deterministic allocation
  counts, exact layout checksum/height, and the golden wrap digest are the
  primary evidence.
- Remaining inline-parse allocations are dominated by `pulldown-cmark`'s
  per-block fixed parser tree (6,144 B + 10,240 B + 32 B) and per-link
  public `String` fields (`LinkTarget`/`LinkInfo::text`); further cuts need a
  dependency-policy decision or API changes. Decoration, DisplayMap and
  layout slot allocations are now the larger remaining engine cost
  (13.69 - 9.68 = 4.01 allocs/blk decoration, 4.37 display, 1.80 engine) and
  are the next unit candidate.
- Earlier full `kern-core` run saw two pre-existing load-timing flakes
  (`fixture_line_perf` 8 ms wall budget, `reference_links` scaling ratio);
  both passed standalone. Final workspace run result: 1,393 passed, 4
  ignored, 1 pre-existing load-timing flake
  (`kern-bench --test cli_contract::json_combines_with_save_and_compare_baseline`
  cross-run baseline regression threshold under shared-host load, load
  average ~33); reran standalone and it passed (exit 0, manual save+compare
  also exit 0).
