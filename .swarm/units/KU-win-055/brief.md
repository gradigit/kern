# KU-win-055 brief

## Objective
Cut the Windows editor's cold open/build fixed costs at 37.9 MB: remove
per-block rope slicing and line-string allocations from the block scanner,
stop the definition-map prefilter from firing a whole-document pulldown parse
for `]:` bytes inside code/headings/tables, and reduce per-block heap traffic
in inline parsing, decoration, display-map construction and the layout engine
while keeping output byte-identical.

## Why
After KU-win-053/054 the open path is dominated by `BlockIndex::new` +
`LayoutEngine::new` on the 37.9 MB fixture (270,960 blocks):
`BlockIndex::new` allocated 1,393,350 times / 255.9 MB; `DefinitionMap::new`
took 1,653.9 ms / 3,542 allocs / 983.3 MB because a Python type annotation
`]:` in a fenced code block triggered the whole-document parse;
`LayoutEngine::new` allocated 14,521,263 times / 8,221.4 MB (mostly pulldown
inline-parser fixed buffers plus per-block decoration/display/slot vectors).

## File scope
- OWN: `windows/crates/kern-core/src/{block_index,buffer,cache,decoration,definitions,display,inline}.rs`, `windows/crates/kern-layout/src/engine.rs`, `.swarm/units/KU-win-055/**`
- DENY: everything else

## Acceptance criteria
- AC-1: The scanner reuses one line buffer per pass and hashes/scans each
  block directly from rope chunks (no block slice allocation); content
  hashes, `]:` marker detection and bracket-depth relevance are identical,
  including across a rope chunk boundary.
- AC-2: `DefinitionMap::from_index` skips the whole-document parse when the
  only `]:` markers live in non-paragraph leaves (fence, heading, table,
  HTML, code); every real definition location (paragraph, container,
  multi-line, setext/table boundaries) still matches `from_text` exactly.
- AC-3: Inline tree storage uses allocation-free single-slot children/ranges
  for the common leaf case; decoration segments stream without a per-node
  segment vector and block claims avoid the line table for paragraph-like
  leaves; display lines are pre-sized; the inline cache materializes shared
  span slices lazily; slots pre-size lines.
- AC-4: Regression tests cover prefilter edge cases and chunk-straddling
  scanner input; full workspace tests, host + `x86_64-pc-windows-gnu` clippy
  `-D warnings`, GNU check and fmt are clean.
- AC-5: Paired before/after benchmark on the 37.9 MB fixture shows material
  reduction in time and allocations with identical layout checksum and
  height; golden wrap digest unchanged.
