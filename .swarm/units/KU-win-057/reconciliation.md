# KU-win-057 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Compact `DecorationPiece`/boxed widgets; reusable `DecorationScratch`; public `*_into` APIs with source-compatible returning APIs | new `decoration_piece_stays_compact_with_boxed_widgets` and `into_entry_points_reuse_buffers_identically` pass; `decoration.rs` reviewed | complete |
| AC-2 | Decoration common paths avoid temporaries: borrow-free `BlockLine`, in-place merge/subtraction, stack-backed `visit_segments`, stable equal-range order, cached inline scratch | wide/equal-range segment tests, randomized `make_disjoint_in_place_matches_priority_sweep`, `subtract_widgets_in_place_carves_out_every_widget` pass; `InlineCache` owns scratch | complete |
| AC-3 | Display entries pre-sized and owned pieces consumed; newline/CRLF/widget behavior exact; math collapse fast path keeps allocation | `display` new-line/CRLF/widget tests and `math` fast/slow/pointer-stability tests pass; `kern-core --lib` 240 passed | complete |
| AC-4 | Layout threads one reusable output buffer through `WrapScratch` -> `block_map` -> `DisplayMap` | `layout.rs` `WrapScratch.pieces`; `engine.rs` `block_map(..., &mut scratch.pieces)`; `enginealloc`/`allocbreak` after numbers | complete |
| AC-5 | Focused regression tests; workspace, host + GNU clippy, GNU check, fmt clean | workspace 1,404 passed / 0 failed / 4 ignored (82 suites); host clippy exit 0; GNU check + clippy exit 0; fmt check exit 0; Windows MSVC rebuild + install succeeded | complete |
| AC-6 | Paired allocation probes show reduction with identical output/checksum | `enginealloc`: `LayoutEngine::new` 5,381,628 -> 3,963,772 allocs (-26.35%), 6,474.6 -> 5,316.7 MB (-17.88%); decoration 4.63 -> 1.67 allocs/blk; map 6.362 -> 4.256 allocs/blk; `abbench` checksum `053c2612e7444c7b` identical (blocks 270960, lines 547440, height 11095800.000) | complete |
| Scope | Only OWN paths and unit docs/wiki | modified `windows/crates/kern-core/src/{cache,decoration,display,lib,math}.rs`, `windows/crates/kern-core/tests/{block_decoration,spec_conformance}.rs`, `windows/crates/kern-layout/src/{engine,layout}.rs`; `.swarm/units/KU-win-057/**`; `.swarm/program.md`; `wiki/log.md` | complete |

## Review disposition
- Orchestrator review (subagent reviews unavailable): accepted after test and
  clippy fixes. Verified piece order/tiling invariants, equal-range stable
  ordering, `*_into` scratch clearing, display newline/CRLF/widget splitting,
  math allocation reuse, and layout buffer threading. Fixed randomized claim
  test to assert per-byte widget carving/coverage, a clippy `needless_borrow`
  in `Decorator` push helpers, and hex grouping; re-ran all gates clean.

## Residual risk
- Shared-host load makes wall-clock timings noisy; deterministic allocation
  counts, exact layout checksum/height and the wrap golden digest are the
  primary evidence.
- Remaining engine allocations are dominated by `pulldown-cmark` per-block
  parser/tree fixed buffers and per-block lookup/allocation overhead in
  cache/display/layout; further cuts require dependency-policy decisions or
  additional API changes. Strict variance-gated `shell-bench` claims remain
  unavailable under shared-host load.
