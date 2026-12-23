# KU-win-053 build report - single-copy block source and allocation-free open path

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-core/src`:
- `DisplayMap` owns the block's source text (`source()`, `from_pieces_owned`);
  `build_at`/`build_cached` hand the already-sliced `String` over instead of
  copying it again. `push_split` scans with `str::find('\n')`; `utf16_len` has
  an ASCII fast path.
- `decorate_block_with_source` and `decorate_block_with_parse_source_checked`
  take the caller's block byte range + source slice, avoiding a second rope
  slice and `char_to_byte` lookup per block. The Mermaid widget check runs
  once, before the cache lookup/parse; non-Mermaid fences exit on the opening
  fence + info word without building the line table.
- `block_claims` and `mermaid_block_widget` take the source slice and
  `caret_line`; line numbers (rope `char_to_line` lookups) are skipped when
  there is no caret line, which is the whole-document open path.
- `Block::definition_relevant` is computed once at block construction
  (`]:` marker or unmatched `[`); `Block::may_affect_definitions()` replaces
  per-block rope slicing and rescanning in layout's definition stamp/flags.
- `InlineCache::parse_tree_with_source`/`entry_with_source` reuse the sliced
  source and byte start; blocks with no inline Markdown (fences, indented
  code, thematic breaks) take an empty-parse fast path. (`HtmlBlock` is not
  skipped: the scanner's type-7 rule also classifies bare email autolink
  lines as HTML, and pulldown still parses their inline link.)
- `make_disjoint` early-returns already sorted disjoint claims.
- `html_tag_name` requires a leading `<`: list items like
  `- [Table Matrix](#table-matrix)` were misclassified as `HtmlBlock` because
  the tag-name scanner skipped the `[` and read `Table`.
- **Bug fix:** `mermaid_block_widget` now consumes the caller's true block
  source. It used to slice the char-indexed rope with the block's byte range,
  so Mermaid fences after non-ASCII text never rendered as diagrams.

`windows/crates/kern-layout/src`:
- Removed `BlockSlot.text` and `BlockData.source`; the block's source is
  retained once, inside its `DisplayMap` (`EngineMemory.slot_text` removed).
- `build_slot`/`block_map` thread the sliced source + byte range through
  parse/decoration and shift decoration pieces in place.
- `TextMetrics::shape_styled_into` and `break_opportunities_into` fill
  reusable buffers; defaults preserve existing backends, with direct
  implementations for `MockMetrics`, `CachingMetrics`, `CountingMetrics`.
- `WrapScratch` lives for a whole `Layout` build or engine sync; display-line
  atomization and wrapping reuse its cluster/break/atom/range/wrapped
  vectors. ASCII UTF-16 length fast path.
- `has_no_block_claims` binary-searches the sorted definition spans.
- Definition context stamp and sync flags use `Block::may_affect_definitions`.

## Tests added/updated
- `kern-core/src/block_index.rs`: bracketed labels named like HTML tags are not
  HTML blocks; `definition_relevant` flag coverage.
- `kern-core/tests/block_decoration.rs`: a Mermaid fence after non-ASCII text
  decorates to one atomic diagram widget.
- `kern-core/tests/decoration.rs`: source-slice entry point equals index entry
  point over fixture + generated + tricky documents; code/HTML/rule cached
  decoration equals uncached.
- `kern-layout/src/layout.rs`: reused `WrapScratch` equals fresh scratch per
  line across tabs/styles/widths.
- `kern-layout/src/metrics.rs`: `*_into` hooks equal allocating hooks for mock,
  proportional and caching metrics, including stale-buffer clearing.
- `kern-layout/tests/incremental.rs`: memory accounting asserts single source
  copy in the display map.
- `kern-layout/tests/wrap_equivalence.rs` + golden: re-blessed only for the
  deliberate Mermaid source-slice fix; `CAPTURE_SOURCE_HASH` refreshed for the
  final `kern-layout/src` tree.

## Evidence
- Unit/targeted: `kern-core` decoration 24 passed + block_decoration 9
  passed; `kern-layout --lib` 99 passed; `kern-layout` full crate 226 passed
  incl. `wrap_equivalence` (golden digest matches, final `CAPTURE_SOURCE_HASH`
  `0x5c81c75c5675da98`).
- Full per-crate suites on the final tree (`cargo test -p <crate>
  --no-fail-fast`): `kern-core` 301 passed / 1 ignored, with the pre-existing
  load-sensitive `fixture_line_perf` timing budget flake (8.414 ms vs 8 ms at
  load ~19; `TextBuffer` untouched); `kern-layout` 226 passed / 1 ignored;
  `kern-view` 177 passed; `kern-bench` 76 passed; `kern-shell` 599 passed /
  2 ignored. Zero logic/behavior failures.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (host).
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D
  warnings`: clean (only the environment `windres` warning from the build
  script); `cargo check --workspace --target x86_64-pc-windows-gnu`: clean.
- `cargo fmt --all -- --check`: clean.
- Open-time A/B against the KU-win-052 release binary on the same 37.9 MB
  fixture (270,960 blocks), alternating runs under shared-machine load
  (load average 20-85; strict variance gate not claimable under that load):

| Pair | KU-win-052 p50 | KU-win-053 p50 | Change |
|---|---:|---:|---:|
| 1 | 6,823.9 ms | 4,185.7 ms | -38.7% |
| 2 | 8,051.6 ms | 5,097.4 ms | -36.7% |
| 3 | 9,480.6 ms | 6,739.7 ms | -28.9% |

Three alternating pairs improve `open_to_first_layout_ms` by 29-39% (median
p50 8,051.6 -> 5,097.4 ms, -36.7%); `command_mix` stayed in the load noise
band.

- `command-bench` (37.9 MB, 270,960 blocks) alternating against the KU-win-052
  binary under load average 70-85:

| Pair | KU-win-052 state-build p50 | KU-win-053 state-build p50 | Change |
|---|---:|---:|---:|
| 1 | 28,873.3 ms | 16,415.0 ms | -43.2% |
| 2 | 23,295.8 ms | 12,220.1 ms | -47.5% |
| 3 | 24,780.1 ms | 18,889.2 ms | -23.8% |

Median of pair p50s: 24,780.1 -> 16,415.0 ms (-33.8%); all three pairs
improve. Edit-path medians stay flat (move-right 0.012 -> 0.007 ms,
move-down 0.037 -> 0.021 ms, insert 0.184 -> 0.161 ms, backspace 0.177 ->
0.164 ms, undo 0.155 -> 0.147 ms; timing noise dominates). The fixture has
1,200 `mermaid` fences after non-ASCII text; the deliberate source-slice fix
changes its rendered state from 564,260 lines / 11,285,200 px to 559,360
lines / 11,334,200 px (diagram widgets instead of fallback code).

## Review disposition
- Orchestrator review: audited the single-copy source ownership (DisplayMap
  owns it; slots/views read `map.source()`), definition-relevance equivalence
  with the old `may_affect_definitions` scan, HTML tag-name guard, Mermaid
  source slice, cache fast-path equivalence (cached vs uncached decoration
  over fixture + generated + targeted code/HTML/rule blocks), and scratch
  reuse. The HtmlBlock skip initially exposed the pre-existing
  `[Table ...]` misclassification; fixed at `html_tag_name` with a regression
  test. The Mermaid double-check in the source entry point was removed.
