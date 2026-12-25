# KU-win-056 brief

## Objective
Cut the remaining per-block inline-parser allocation traffic on the cold
layout path at 37.9 MB without changing any span, node, link, layout or
golden output: make the single-slot children/content storage public and
in-place, remove transient frame/escape/span/tree allocations, reuse one
frame fold buffer per `InlineCache`, and stop cloning reference-link strings
twice.

## Why
After KU-win-055 the inline parser is the dominant remaining source of heap
traffic in `LayoutEngine::new` on the 37.9 MB fixture (270,960 blocks):
`InlineCache::parse_tree_with_source` allocated 17.41 times per block
(4,934.4 MB) and the full engine allocated 27.59 times per block (6,998.7 MB).
Every block allocated a growing `Vec<Frame>` (cap 4 = 800 B), temporary escape
and span scratch vectors, and `build_parse` cloned node content through a
fresh `Vec` even when event ranges were already in document order; reference
links additionally cloned destination/title strings into the parser event
and again into the cached tree.

## File scope
- OWN: `windows/crates/kern-core/src/inline.rs`, `windows/crates/kern-core/src/cache.rs`, `.swarm/units/KU-win-056/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `InlineChildren`/`InlineRanges` are public single-slot wrappers with
  `iter`/`IntoIterator`/`contains`/`len`/`is_empty` and equality with the
  legacy `Vec` test views; `shift_and_merge` merges in place for
  document-ordered ranges with a correct sorting fallback for unsorted input.
- AC-2: Inline folding, escape scanning, span derivation, tree construction
  and link subtree-text flattening avoid per-block temporary allocations on
  the common path (inline index stacks, in-place raw merge, 0/1-child span
  fast path, permutation-free ordered tree build, stack range buffer).
- AC-3: `InlineCache` reuses one `Vec<Frame>` fold buffer across blocks; the
  37.9 MB fixture's `parse_tree_with_source` phase drops from 17.41 to under
  10 allocs/block and `LayoutEngine::new` from 27.59 to under 20 allocs/block.
- AC-4: Reference-link resolution uses the definition map authoritatively
  (no duplicate callback title/destination clone, `CowStr::into_string` on
  the owned path), with all reference-link tests unchanged.
- AC-5: Regression tests cover wrapper iteration/membership, sorted/unsorted
  merging, and scratch-buffer reuse equivalence; `kern-core`/`kern-layout`
  suites (including the wrap golden digest), host and
  `x86_64-pc-windows-gnu` clippy `-D warnings`, GNU check and fmt are clean.
- AC-6: Paired before/after probe on the 37.9 MB fixture shows material
  allocation and byte reduction with identical block/line/height output and
  checksum `053c2612e7444c7b`.
