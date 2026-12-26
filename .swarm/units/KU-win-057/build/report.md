# KU-win-057 build report - decoration/display allocation cut

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-core/src/decoration.rs`:
- `PieceKind::Widget` now holds `Box<WidgetKind>` so `DecorationPiece` stays
  compact when stored in hot piece vectors; widget creation and cloning box
  the payload.
- Added `DecorationScratch` holding reusable line/claim/inline buffers and
  new public `decorate_into` / `decorate_block_with_source_into` APIs that
  clear and fill a caller-owned output `Vec<DecorationPiece>`; the original
  returning APIs delegate and keep source compatibility.
- `BlockLine` is borrow-free over source ranges, avoiding per-line source
  borrows/copies; `make_disjoint_in_place` merges competing claims with an
  in-place active set, and `subtract_widgets_in_place` carves widgets out of
  claim lists without temporary output vectors.
- `visit_segments` uses stack arrays for the common child/union case with a
  heap fallback for wide nodes or large unions; the fallback sorts stably so
  equal-range children keep document order.
- Added regression tests for compact pieces/boxed widget clone, wide and
  equal-range segment visitation/clipping, randomized `make_disjoint_in_place`
  and `subtract_widgets_in_place` invariants, and `decorate_into` /
  `decorate_block_with_source_into` scratch-reuse equivalence on mixed
  blocks (including Mermaid, tables and definitions).

`windows/crates/kern-core/src/display.rs`:
- `DisplayMap::from_pieces_owned` pre-sizes entries for newline breaks and
  consumes the owned pieces vector; new tests cover multi-newline entries and
  line splits, CRLF splitting without carrying `\r`, and widget newline
  atomicity.

`windows/crates/kern-core/src/math.rs`:
- `collapse_whitespace` takes the owned rendered `String` and returns it
  without reallocating when `is_collapsed_whitespace` holds; the slow path
  collapses into one output string with no per-token temporary.
- Added fast/slow/unicode agreement, idempotence and allocation-pointer
  stability tests for the whitespace collapse and normalizer.

`windows/crates/kern-core/src/cache.rs`, `windows/crates/kern-layout/src/{layout,engine}.rs`:
- `InlineCache` owns one reusable `DecorationScratch`.
- `WrapScratch.pieces` is a reusable decoration output buffer threaded
  through `block_map` into `decorate_into` /
  `decorate_block_with_source_into` and then consumed by
  `DisplayMap::from_pieces_owned`, removing per-block piece-vector
  allocations across a build.

`windows/crates/kern-core/src/lib.rs`:
- Exports `decorate_into`, `decorate_block_with_source_into` and
  `DecorationPiece` for the layout layer.

## Evidence
### Deterministic allocation probes (37.9 MB fixture, 270,960 blocks)
`enginealloc` before (HEAD KU-win-056) vs after:

| Phase | Before | After | Delta |
|---|---|---|---|
| `cache.parse_tree_with_source` | 2,624,191 allocs / 4,410.3 MB | 2,624,191 / 4,410.3 MB | unchanged (9.68 allocs/blk) |
| `block_map` (parse+decorate) | 13.69 allocs/blk / 5,205.0 MB | 11.07 allocs/blk / 4,645.7 MB | -19.2% allocs / -10.7% bytes |
| `block_map + DisplayMap` | 18.06 allocs/blk / 5,963.9 MB | 13.99 allocs/blk / 5,037.7 MB | -22.5% allocs / -15.5% bytes |
| `LayoutEngine::new ALL` | 5,381,628 allocs / 6,474.6 MB (19.86/blk) | 3,963,772 / 5,316.7 MB (14.63/blk) | -26.35% allocs / -17.88% bytes |

Intermediate checkpoint after the decoration/map rewrite but before reusable
output-buffer threading: `LayoutEngine::new` 4,318,526 allocs / 5,550.6 MB
(15.94/blk); the reusable output buffer + entry pre-sizing brought it to
3,963,772 / 5,316.7 MB (another -354,754 allocs / -233.9 MB).

`allocbreak` per-block pipeline (allocs/block / bytes/block):
- decoration `ALL`: 4.63 / 3,778 B -> 1.67 / 1,213 B (-63.9% allocs / -67.9% bytes)
- display map `ALL`: 6.362 / 4,163 B -> 4.256 / 2,211 B (-33.1% allocs / -46.9% bytes)
- parsed/slice phases unchanged.

`abbench` after (same binary fixture):
- `BlockIndex::new` 557,594 allocs / 165.4 MB; `definitions` 0 allocs / 0.0 MB
- `LayoutEngine::new` 3,963,772 allocs / 5,316.7 MB
- invariant output: `blocks 270960 lines 547440 height 11095800.000 checksum
  053c2612e7444c7b` (identical to HEAD).
Wall-clock times vary with shared-host load; deterministic allocation counts
and the checksum are the primary evidence.

### Tests and gates
- `kern-core --lib`: 240 passed, 0 failed.
- Full workspace gate (`cargo test --workspace --no-fail-fast --
  --test-threads=4`): **1,404 passed, 0 failed, 4 ignored** across 82 suites
  (including `kern-layout` wrap goldens).
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --
  -D warnings`: clean (only environment `windres` warning).
- `cargo check --workspace --target x86_64-pc-windows-gnu`: clean.
- `cargo fmt --all -- --check`: clean.
- Windows MSVC release app rebuilt from synced `C:\kern-build-046`
  (`cargo build --release -p kern-shell --bin kern-shell`, exit 0) and
  reinstalled to `%LOCALAPPDATA%\Programs\Kern\Kern.exe`
  (SHA-256 `4fe8bb2f91a7ecd69ba8157aa97a6add67010b7e81767ec4d4e562f3134349c7`).

## Review disposition
- Orchestrator review (subagent reviews unavailable): accepted. Audited
  `decoration.rs` piece tiling/order (`push_text`/`push_hidden` merging only
  equal adjacent runs, stable fallback sort for equal-range children, in-place
  disjoint/subtraction invariants with randomized tests), verified
  `decorate_into`/`decorate_block_with_source_into` clear caller buffers and
  match returning APIs, checked math `collapse_whitespace` fast-path pointer
  retention and slow-path whitespace collapse, confirmed display entry
  pre-sizing preserves multi-newline/CRLF/widget behavior, and verified
  layout threading uses one `WrapScratch.pieces` buffer per build without
  double ownership. Fixed a randomized test assumption about overlapping
  original claims (now asserts per-byte carving/coverage), a clippy
  `needless_borrow` in `Decorator` push helpers, and hex literal grouping;
  re-ran host/GNU clippy, GNU check, fmt and full workspace tests clean.
