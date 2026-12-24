# KU-win-055 build report - cold open/build allocation and scanner reduction

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-core/src/buffer.rs`:
- Added `TextBuffer::line_into` (reuse a scratch `String`) and
  `pub(crate) for_each_char_range_chunk` (visit a char range as borrowed rope
  chunks without flattening).

`windows/crates/kern-core/src/block_index.rs`:
- The scanner reuses one line `String` across a scan (`process`, `full_scan`,
  `scan_until`), eliminating a per-line allocation.
- `close_current` computes the block's FNV-1a hash, detects `]:` (carrying the
  previous byte across rope chunks) and counts unmatched `[` in a single
  borrowed-chunk pass over the rope range. Removed per-block `slice()` and the
  separate `unmatched_bracket_depth` pass; added `fnv1a64_update`.
- Added a regression test building a fragmented rope where `]:` straddles a
  chunk boundary and asserting the marker flag, relevance flag and content hash
  equal the contiguous slice.

`windows/crates/kern-core/src/definitions.rs`:
- `DefinitionMap::from_index` only triggers the whole-document pulldown parse
  when `]:` appears in a `Paragraph` or `ReferenceDefinition` leaf. Pulldown
  never recognizes a definition in a fence, heading, table, HTML block or
  thematic break, so such markers (e.g. Python `List[int]`/slice annotations)
  no longer cause a full parse.
- Added a differential test comparing `from_index` with `from_text` across
  top-level, container, multi-line, setext/table/heading boundaries, fenced
  code, and non-prose `]:` documents.

`windows/crates/kern-core/src/inline.rs`:
- Added inline single-slot `Children` and `Ranges` storage so the common
  leaf/single-child node allocates no child/content `Vec`.
- Refactored frame folding, span derivation and tree construction around
  `frame_precedes`, `own_regions_into` and `merged_content`; range merging is
  in place; `math_content`/`code_content` return one `Range`; removed
  allocation of temporary vectors on the common path.

`windows/crates/kern-core/src/decoration.rs`:
- Pre-size the decoration piece vector (`2 + 4 * nodes`).
- Replaced `segments` (allocated a `Vec<Segment>` per node) with
  `visit_segments`, which streams markers/content for leaf nodes without
  allocating and only builds child/content lists when a node has nested
  constructs; added `subtract_into` and an in-place content merge.
- `block_claims` has a streaming fast path for paragraph-like leaves
  (`Paragraph`, `IndentedCode`, `HtmlBlock`, `ReferenceDefinition`): those
  leaves have no leaf marker claims (the generic match arm is `_ => {}`), so
  only container prefixes and definition spans are claimed. This avoids the
  `lines` and `content_starts` vectors per block. Removed unused `merge_ranges`.

`windows/crates/kern-core/src/cache.rs`:
- `CacheEntry.spans` is lazy (`Option<Arc<[InlineSpan]>>`), materialized on the
  first `parse` call. Tree-only callers (layout decoration) no longer allocate
  a duplicate shared span slice. `parse` stays a single hash lookup on a
  materialized hit (one `Arc` clone); the first span call after a tree parse
  materializes the slice once. `entry_tree` is tree-only and allocation-free
  for spans; hit and miss accounting and parse results are unchanged.

`windows/crates/kern-core/src/display.rs`:
- `build_lines` pre-sizes the line vector from the entry line-break count and a
  trailing content line.

`windows/crates/kern-layout/src/engine.rs`:
- `slot_lines` pre-sizes the line vector to the display map's line count
  (minimum 1).

## Tests added
- `kern-core/src/definitions.rs`: `index_prefilter_matches_whole_document_parse_for_definition_candidates`
  (11 differential cases plus explicit empty-map checks for fence/heading/table
  markers).
- `kern-core/src/block_index.rs`: `fragmented_rope_chunks_hash_and_scan_like_the_block_slice`
  (asserts the marker straddles chunks and hash/flags/range match the slice).

## Evidence
- Paired before/after on the 37.9 MB fixture (270,960 blocks, 547,440 lines,
  `abbench`; shared-host load average 53-61 at measurement time). Deterministic
  counts and output are exact; wall-clock varies with host load, so one
  before/after pair is shown with the allocation reduction as primary evidence:

| Phase | Before (ms / allocs / MB) | After (ms / allocs / MB) | Delta |
|---|---|---|---|
| `BlockIndex::new` | 3915.4 / 1,393,350 / 255.9 | 2455.8 / 557,594 / 165.4 | -60.0% allocs, -35.4% bytes |
| `definitions` | 1653.9 / 3,542 / 983.3 | 0.5 / 0 / 0.0 | -100% allocs, 3,300x faster |
| `LayoutEngine::new` | 21893.9 / 14,521,263 / 8221.4 | 10593.2 / 7,476,193 / 6998.7 | -48.5% allocs, -14.9% bytes |
| total | 29224.1 ms | 13636.9 ms | -53.3% |

  Output invariant: blocks `270960`, lines `547440`, height
  `11095800.000`, checksum `053c2612e7444c7b` identical before and after.
- A mid-build run (before the cache lazy-span and decoration/display
  pre-sizing changes) already showed the scanner/definition gains
  (`BlockIndex::new` 557,594 allocs; `definitions` 0 allocs) with the same
  checksum; the final run includes the remaining changes.
- `breakdown` sampling first 20,000 blocks (final tree, shared-host load):
  `decorate (inline only)` 25,401 allocs / 22.9 MB (was 238,246 / 69.9 MB
  before `visit_segments` and pre-sizing); `decorate_block_with_source`
  360,124 allocs (was 636,053); `DisplayMap::from_pieces_owned` 93,954 allocs
  (was 97,500).
- `kern-layout` full test suite: all passed including
  `wrap_equivalence` golden digest (1 passed, 1 ignored `regenerate_wrap_defaults`
  generator) and incremental/randomized layout tests.
- `cargo test -p kern-core --tests`: all passed (including
  `reference_links` 15, `spec_conformance` 2 passed + 1 ignored generator,
  `randomized_buffer` 3).
- A final post-fix `abbench` run (load 26.3) confirmed the same deterministic
  allocation counts and output: `BlockIndex::new` 557,594 allocs / 165.4 MB,
  `definitions` 0 allocs, `LayoutEngine::new` 7,476,193 allocs / 6998.7 MB,
  height `11095800.000`, checksum `053c2612e7444c7b`.
- `kern-bench` `cli_contract` load-noise evidence: a 3-trial manual
  `--runs 3 --warmup 0 --max-cv 100` save/compare pair on `stress-test.md`
  passed trial 0 (all metrics improved: `inline_cache_hit_ms` 1.0385 ->
  0.9141 ms (-12.0%), `parse_ms` -31.4%, `inline_tree_parse_ms` -15.5%,
  `decoration_uncached_ms` -29.9%, `display_map_ms` -20.8%); trials 1-2 failed
  the regression gate on unrelated metrics swinging +70-111% with pooled noise
  47-84% (e.g. `edit_rope_ms` 7.45 -> 15.14 ms, `incremental_reparse_ms`
  0.151 -> 0.302 ms) - shared-host load noise, not a code delta.
- Full workspace gate (`cargo test --workspace --no-fail-fast`,
  `/tmp/opencode/ku055-workspace-tests-final.log`): **1,390 passed, 4 ignored,
  1 failure** - the pre-existing load-sensitive `kern-core --test
  fixture_line_perf` 8 ms wall-clock budget (15.37 ms under load average
  52-57). Standalone rerun passed (`0.11 s`). `kern-bench --test cli_contract`
  passed in this run.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (host).
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  clean (only the environment `windres` warning from the build script).
- `cargo check --workspace --target x86_64-pc-windows-gnu`: clean.
- `cargo fmt --all -- --check`: clean.

## Review disposition
- Orchestrator review (subagent reviews unavailable): audited the chunked
  scanner state for `]:` and bracket depth across chunk boundaries (regression
  test forces a boundary between `]` and `:`), verified line reuse matches
  `TextBuffer::line`, and confirmed the definition prefilter against all real
  definition sites and non-prose marker leaves. Audited `visit_segments` output
  ordering against the previous `segments` algorithm (leaf streaming, child
  overlay, content subtraction/merge), the `block_claims` fast path against the
  generic `_ => {}` leaf arms (paragraph, indented code, HTML block,
  reference definition), lazy span materialization (key exists immediately
  after `entry_tree`), and pre-sizing arithmetic (`line_count` counts breaks
  plus a trailing non-break line). Fixed clippy `needless_borrow` issues from
  the scanner `&str` line buffer and `useless_conversion` in `Ranges`.
- The first review draft of the lazy span change made `InlineCache::parse`
  call `entry_tree` then `entry_spans`, adding a second hash lookup and an
  extra tree `Arc` clone per hit; the `kern-bench` `cli_contract` variance gate
  flagged `inline_cache_hit_ms`. Fixed by rewriting `parse` to a single lookup
  on the materialized fast path, materializing once on the first span hit, and
  keeping `entry_tree` tree-only; targeted cache tests (14/14) and the manual
  save/compare pair confirmed the regression was removed (`-12.0%`).
