# KU-win-056 build report - inline parse allocation cut

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-core/src/inline.rs`:
- Added public single-slot `InlineChildren` and `InlineRanges` wrappers
  (`InlineNode`'s `children`/`content` fields) with `iter`, `IntoIterator`,
  `contains`, `len`, `is_empty` and `PartialEq<Vec<_>>` compatibility. The
  common leaf/single-child/single-content case allocates no child/content
  `Vec`.
- `InlineRanges::shift_and_merge` shifts every range and merges overlapping
  or adjacent ranges in place when events arrive in document order, with a
  sorting fallback for any unsorted input. `build_parse` uses it instead of
  rebuilding a fresh `merged_content` `Vec` per frame.
- Added `IndexStack` (inline `[usize; 8]`, spills only on deep input) for the
  event frame stack and raw block stack; replaced the temporary `merged` and
  `escapes` vectors with in-place raw-region sorting/coalescing and a direct
  source scan.
- `spans_from_frames` has allocation-free 0-child/1-child fast paths; the
  multi-child scratch vectors are only touched for constructs with 2+
  nested children. Escape leaf content directly overlaps the enclosing text
  region.
- `build_parse` takes `&mut [Frame]` and has a document-ordered fast path
  that skips the permutation/remap vectors; `subtree_text` uses `IndexStack`
  and a stack `RangeBuf` (4 inline ranges) with a single-range leaf fast
  path, avoiding the per-link temporary `Vec<Range>`.
- Fold buffer reuse: `parse_inline_tree_in_block_with_scratch` accepts a
  caller-owned `Vec<Frame>`; `fold_parse_into` clears it on entry and after
  building the result so capacity stays hot for the next block.
- Reference links: the broken-link callback returns empty borrowed
  destination/title strings (resolution only needs existence), and
  `link_target` uses `CowStr::into_string` plus the definition map's
  authoritative destination/title (falling back to event strings when no map
  entry exists), removing duplicate clones.
- Added regression tests: single-slot wrapper iteration/membership,
  sorted/unsorted/adjacent `shift_and_merge` cases (including empty and
  single-range), and scratch-buffer reuse producing byte-identical parses.

`windows/crates/kern-core/src/cache.rs`:
- `InlineCache` owns one `frames: Vec<Frame>` fold buffer reused across all
  block parses (including the span-only `parse` path). Hit/miss accounting,
  cache keys, lazy shared span materialization and results are unchanged.
- `parse_block_tree` threads the scratch buffer into the inline tree parse.

## Evidence
- Paired allocation probe on the 37.9 MB fixture (270,960 blocks) before
  KU-win-056 (HEAD KU-win-055) vs after, `enginealloc` (deterministic counts;
  wall time varies with shared-host load):

| Phase | Before (allocs/blk / bytes) | After (allocs/blk / bytes) | Delta |
|---|---|---|---|
| `cache.parse_tree_with_source` | 17.41 / 4,934.4 MB | 9.68 / 4,410.3 MB | -44.4% allocs, -10.6% bytes |
| `LayoutEngine::new ALL` | 27.59 / 6,998.7 MB | 19.86 / 6,474.6 MB | -28.0% allocs, -7.5% bytes |

  After-phase detail: slice source 1.27 allocs/blk / 51.2 MB; containers
  0.50 / 6.4 MB; `cache.parse_tree_with_source` 2,624,191 allocs / 4,410.3 MB;
  `block_map` 13.69 allocs/blk / 5,205.0 MB; `block_map + DisplayMap`
  18.06 allocs/blk / 5,963.9 MB; `LayoutEngine::new ALL` 5,381,628 allocs /
  6,474.6 MB, output `lines 547440 blocks 270960 height 11095800.000`.
- Full `abbench` run after the change (load average ~7.5):
  `BlockIndex::new` 557,594 allocs / 165.4 MB; `definitions` 0 allocs / 0.0 MB;
  `LayoutEngine::new` 5,381,628 allocs / 6,474.6 MB (down from 7,476,193
  allocs / 6,998.7 MB at HEAD); total 12,252.9 ms. Output invariant exact:
  `blocks 270960 lines 547440 height 11095800.000 checksum
  053c2612e7444c7b`.
- Public single-block API probe (`parsealloc`, 270,960 blocks):
  `parse_inline_tree_in_block_with` 2,390,980 allocs (8.8/blk) / 5,119.2 MB,
  down from 10.5 allocs/blk before the fold/span/tree fast paths; remaining
  fixed 6,144 B + 10,240 B + 32 B per block come from `pulldown-cmark`'s
  parser tree.
- `kern-core` lib tests: 230 passed, 0 failed (includes 33 inline tests,
  3 new); earlier full `kern-core --no-fail-fast` run had 2 load-timing
  flakes (`fixture_line_perf` and `reference_links` quadratic check), both
  passed standalone: `fixture_line_perf` 1 passed (0.06 s); `reference_links`
  15 passed (0.40 s).
- `kern-layout`: full suite passed, including `wrap_equivalence` golden
  digest (`default_hooks_reproduce_the_pre_change_layout` passed, generator
  ignored) and 1 doc-test passed.
- Workspace gate (`cargo test --workspace --no-fail-fast`,
  `/tmp/opencode/ku056-workspace-tests.log`): 1,393 passed, 4 ignored, 1
  failed — pre-existing load-timing flake
  `kern-bench --test cli_contract::json_combines_with_save_and_compare_baseline`
  (saved baseline then compared under shared-host load with load average ~33
  and tripped the default 10% baseline regression threshold despite
  `--max-cv 100`; the baseline file is generated in that same test). It
  passed standalone on rerun (exit 0; manual save + compare with identical
  args also exit 0). Every other target passed, including `kern-layout`
  full suite (`wrap_equivalence` golden digest passed) and doc-tests.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo check --workspace --target x86_64-pc-windows-gnu`: clean (only the
  environment `windres` warning).
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --
  -D warnings`: clean (only `windres` warning).
- `cargo fmt --all -- --check`: clean.

## Review disposition
- Orchestrator review (subagent reviews unavailable): audited `shift_and_merge`
  sorted fast path and unsorted fallback (coalescing/adjacent merge, single
  range, empty input), confirmed `spans_from_frames` 0/1-child fast paths
  reproduce `own_regions_into`, verified escape scanning matches the previous
  `escape_ranges` merge/scan behavior, checked the ordered `build_parse` path
  preserves parent/child links and document order, and verified scratch
  clearing before/after every fold while cache code-block skips leave it
  empty. Reference callback change was checked against all reference-link
  tests (full/collapsed/shortcut/image, epochs, normalization). Clippy caught
  a `needless_borrow` in `escape_is_text(&frames, ...)`; removed and re-ran
  host/GNU clippy and GNU check clean.
