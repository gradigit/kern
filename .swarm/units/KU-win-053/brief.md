# KU-win-053 brief

## Objective
Cut the document-open path of the Windows editor at 37.9 MB (270,960 blocks) by eliminating redundant per-block work in layout: keep each block's source once, thread the already-sliced block text through parse/decoration, avoid repeated rope slices and `char_to_byte` lookups, reuse wrap buffers across lines/blocks, and skip pulldown parsing for block kinds with no inline Markdown.

## Why
Profiling `App::open` on the 37.9 MB fixture showed `LayoutEngine::new` at ~3.1-3.9 s, dominated by `block_map` (~2.0-3.1 s: inline parse + decoration ~1.9-2.7 s, `from_pieces` ~0.2-0.3 s) and `slot_lines` (~0.6-0.8 s). Every block was sliced from the rope multiple times (display map, decoration, Mermaid check, definition scan, wrap), every block stored its source twice (`BlockSlot.text` + `DisplayMap.source`), and every wrapped line allocated fresh cluster/break/atom/range/wrapped vectors.

Also fixes a latent Mermaid bug exposed by the refactor: `mermaid_block_widget` sliced the char-indexed rope with the block's byte range, so blocks after non-ASCII text never rendered as diagrams.

## File scope
- OWN: `windows/crates/kern-core/src/{block_index,cache,decoration,display,lib}.rs`, `windows/crates/kern-core/tests/{block_decoration,decoration}.rs`, `windows/crates/kern-layout/src/{engine,hit,layout,metrics}.rs`, `windows/crates/kern-layout/tests/{incremental,wrap_equivalence}.rs`, `windows/crates/kern-layout/tests/golden/wrap_defaults.txt`, `.swarm/units/KU-win-053/**`
- DENY: everything else

## Acceptance criteria
- AC-1: Cached and uncached decoration remain byte-identical on the benchmark fixture and seeded generated documents; source-slice entry points equal index entry points (Mermaid widget, code/HTML/rule fast paths included).
- AC-2: Layout semantics are unchanged except the deliberate Mermaid source-slice fix: `wrap_equivalence` golden passes (re-blessed only for the Mermaid change), incremental/randomized/undo-redo suites pass.
- AC-3: Each block's source is retained once in `LayoutEngine` (`slot_map_source` accounts for it; no separate slot text copy).
- AC-4: A Mermaid fence after non-ASCII text decorates to one atomic diagram widget (regression test).
- AC-5: Open time at 37.9 MB improves versus the KU-win-052 binary under the same load, with no edit-path regression.
- AC-6: Full workspace tests, clippy host + `x86_64-pc-windows-gnu` `-D warnings`, GNU check and fmt are clean.
