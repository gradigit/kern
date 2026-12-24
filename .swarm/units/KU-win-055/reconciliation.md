# KU-win-055 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Scanner reuses one line buffer and hashes/scans each block directly from rope chunks with identical hashes, `]:` marker detection, relevance, including across a chunk boundary | `cargo test -p kern-core --lib block_index::` passes incl. new `fragmented_rope_chunks_hash_and_scan_like_the_block_slice` (`]:` split across chunk 0 offset 500 / chunk 1 offset 0); 37.9 MB fixture checksum `053c2612e7444c7b` and height `11095800.000` unchanged; `BlockIndex::new` allocs 1,393,350 -> 557,594, bytes 255.9 -> 165.4 MB | complete |
| AC-2 | `DefinitionMap::from_index` skips full-document parse when `]:` only lives in non-paragraph leaves; all real definition sites match `from_text` exactly | new `definitions::tests::index_prefilter_matches_whole_document_parse_for_definition_candidates` passes (top-level/container/multi-line/setext/table/heading/fence differential + empty-map checks); 37.9 MB `definitions` 1,653.9 ms / 3,542 allocs / 983.3 MB -> 0.5-0.7 ms / 0 allocs / 0 MB | complete |
| AC-3 | Inline single-slot children/ranges, streaming decoration segments, paragraph-like claim fast path, pre-sized display lines, lazy span slices, pre-sized slot lines | `kern-core` lib 225 + integration suites pass; `kern-layout` suites pass incl. `wrap_equivalence` golden digest; `LayoutEngine::new` allocs 14,521,263 -> 7,476,193, bytes 8221.4 -> 6998.7 MB; `breakdown` decorate inline 238,246 -> 25,401 allocs | complete |
| AC-4 | Regression tests for prefilter edges + chunk-straddling scanner; workspace tests, host + GNU clippy `-D warnings`, GNU check, fmt clean | new chunk + prefilter tests pass; 14/14 cache tests pass after single-lookup span fix; host clippy `-D warnings` clean; GNU check and GNU clippy `-D warnings` clean (env `windres` warning only); `cargo fmt --all -- --check` clean; full workspace: 1,390 passed, 4 ignored, 1 pre-existing load-timing failure (`fixture_line_perf` 15.37 ms vs 8 ms budget at load ~52-57; standalone rerun passed 0.11 s); `cli_contract` passed | complete with noted shared-host timing flake |
| AC-5 | Paired before/after 37.9 MB benchmark shows material time/allocation reduction with identical checksum and height | `abbench` before `/tmp/opencode/ku055-ab-before1.log` vs after `/tmp/opencode/ku055-ab-after1.log` + final `/tmp/opencode/ku055-ab-final2.log`: allocs and output exact, wall time 29224.1 -> 13636.9 ms (noisy shared host); final run confirms allocs/checksum; `cli_contract` trial 0 `inline_cache_hit_ms` -12.0% | complete |
| Scope | No file outside OWN | only `windows/crates/kern-core/src/{block_index,buffer,cache,decoration,definitions,display,inline}.rs`, `windows/crates/kern-layout/src/engine.rs` + unit docs/wiki | complete |

## Review disposition
- Orchestrator review: accepted. Audited the chunked scanner state for `]:`
  and bracket depth across chunk boundaries (regression test forces a boundary
  between `]` and `:`), verified `line_into` matches `TextBuffer::line`, and
  confirmed the definition prefilter against real definition sites and
  non-prose marker leaves. Audited `visit_segments` ordering against the old
  `segments` algorithm, the `block_claims` fast path against the generic leaf
  arms, lazy span materialization, and display line pre-sizing arithmetic.
  Fixed clippy `needless_borrow`/`useless_conversion`. The review drafts also
  caught and fixed a real `InlineCache::parse` double-lookup regression via the
  `cli_contract` variance gate.

## Residual risk
- Shared-host load (load average 26-66) makes wall-clock benchmarks noisy;
  deterministic allocation counts and exact checksums/heights are the primary
  evidence. Strict variance-gated `shell-bench` claims remain unclaimable
  under this load.
- `kern-core --test fixture_line_perf` (8 ms wall budget) and `kern-bench
  --test cli_contract` (variance gate) are pre-existing load-sensitive tests;
  in the final workspace run `cli_contract` passed and `fixture_line_perf`
  failed at 15.37 ms under load ~52-57, then passed standalone (0.11 s).
- Remaining per-block allocations are mostly inside `pulldown-cmark`'s
  `Parser`/`Tree` fixed capacities and per-block base vectors; the next
  optimization unit can target those and the engine's cache clear behavior.
