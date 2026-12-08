# KU-win-015 (incremental layout M1) - technical review

Reviewer: technical subagent. Scope: `windows/crates/kern-layout/**` (engine, view,
metrics, tests, bench) plus the unit brief/plan/report and the KU-win-014 ideas
file. Read-only; every repro lives under `.swarm/scratch/KU-win-015/`.

Method: read every in-scope file, cross-checked the reuse key against
`kern_core`'s decoration/definition/block-index contracts, ran the gates, the
bench, and wrote independent repros for the suspicious paths (empty document,
moved block, unrelated index, retained definition spans, fractional heights,
memory, definition-build cost).

Severity scale used below: **High** = silent wrong layout in a reachable state,
**Medium** = wrong API contract / missing capability the next unit needs,
**Low** = evidence, structure or micro-perf.

## Verdict

**Changes requested.** The design is right and the differential evidence is
genuinely strong (all ACs as written pass: build, 67 kern-layout tests, clippy
`-D warnings`, fmt, bench gate 125.8x on this machine). But **F-TR-001 is a real
correctness bug** (silent wrong layout after an empty document gains
definitions), and **F-TR-002/F-TR-003** are API-contract holes that will bite
`kern-view` in the next unit. Fix F-TR-001, then either fix or explicitly
document F-TR-002/003 before wiring. The claimed-block seam (F-TR-005) is the
right next step, with the span-staleness caveat below.

## Findings

### F-TR-001 - Stale retained `DefinitionMap` when the previous sync had no slots

- **Severity:** High
- **Confidence:** High (reproduced)
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:552-557` (the
  `old_len > 0 &&` guard and the conditional refresh), `engine.rs:372` (map
  cloned at construction), repro
  `.swarm/scratch/KU-win-015/repro/src/main.rs` (`empty_then_definition`,
  `emptied_then_definition`).
- **Expected:** a sync whose definitions stamp changed refreshes the retained
  map, so claim-free blocks resolve reference links exactly like the M0 oracle.
- **Actual:** when the previous sync's slot list was empty, `definitions_changed`
  is forced to `false` even though the stamp changed. Starting an engine on an
  empty document and then typing `[foo]: /url\n\nuse [foo] here\n` keeps the
  empty map: the use block stays `use [foo] here` (display `0..10`, width 80)
  where `Layout::build` hides the brackets (display `0..8`, width 64). The same
  happens after a document is emptied and refilled. The differential test never
  catches it because it always starts from a non-empty document.
- **Fix:** drop the `old_len > 0` guard and seed `definitions_stamp` in `new`
  from the index (or track an explicit `definitions_valid` flag), so the first
  sync does not refresh redundantly but any later stamp change always does. Add
  a regression test that starts from an empty engine.

### F-TR-002 - `LayoutView::block_display_map` exposes a stale map after reuse at a moved position

- **Severity:** Medium
- **Confidence:** High (reproduced)
- **Evidence:** `engine.rs:591-603` (reuse keeps `old_slot.map`),
  `engine.rs:662-665` (only `source`/`char_range`/`reveal_key`/`definitions_stamp`
  are refreshed), `engine.rs:1001-1006` (`block_display_map`), repro
  `.swarm/scratch/KU-win-015/repro/src/main.rs` (`stale_display_map`).
- **Expected:** the map returned for block `b` describes the current block:
  `map.block() == block_source_range(b)` and its source offsets are valid in the
  current document.
- **Actual:** after inserting a block above, block 1's source range is `6..16`
  while `block_display_map(1).block()` is still `0..10` and its first entry is
  `0..9`. Display offsets are position-independent (base 0) and remain valid;
  **source** offsets do not. The doc comment only warns about display, so a
  consumer that follows it (e.g. `source_to_display` for caret mapping in the
  next unit) gets wrong answers.
- **Fix:** make the retained map block-relative like the lines (decorate at
  absolute ranges, shift the pieces by `-block_start`, then
  `from_pieces(&text, 0..text.len(), &pieces, 0)`); or store a `source_base` on
  the slot and expose a wrapper that translates. At minimum document the
  staleness and add a test asserting `map.block() == block_source_range(b)`
  after a move.

### F-TR-003 - No same-document contract: syncing an unrelated index can panic

- **Severity:** Medium
- **Confidence:** High (reproduced)
- **Evidence:** `engine.rs:457` (`sync` signature has no document identity),
  `engine.rs:569-587` (byte-range delta heuristic), `kern-core` ids restart at 0
  per document (`block_index.rs:136-149`), `display.rs:259-263` (from_pieces
  asserts), repro `.swarm/scratch/KU-win-015/repro/src/main.rs`
  (`unrelated_document`).
- **Expected:** `sync` documents that `index` must be the same evolving document
  as previous calls, or detects a different document and rebuilds.
- **Actual:** an engine over `"aaaa\n\nbbbb\n"` synced with `"éééé\n\nbb\n"`
  (char delta +2, first block char range coincidentally `0..5`) takes the
  "unchanged char range" branch for block 0 and rebuilds from the old byte range:
  `assertion left == right failed: source must be the block slice for 0..5,
  left: 9 right: 5` at `display.rs:259`. With equal char/byte counts it can
  silently reuse a wrong source range instead.
- **Fix:** state the precondition in `sync`/`new` docs and debug-assert it, or
  track document identity (a `BlockIndex` revision, or the initial text hash)
  and rebuild all slots when it changes.

### F-TR-004 - No revision/early-out input; idle sync pays the full O(n) remainder

- **Severity:** Medium
- **Confidence:** Medium
- **Evidence:** `engine.rs:457-713`; bench `sync-idle` (1.122 ms in my run,
  1.754 ms in the report); `report.md:249-252` (O(n) remainder acknowledged);
  `.swarm/units/KU-win-014/refinement/ideas.md:108-111` (`BlockIndex::revision`
  recommended).
- **Expected:** an unchanged `(index, width, reveal)` costs O(1); a caret move
  re-keys only the blocks containing the old/new caret (the reveal key is
  `None` for every other block).
- **Actual:** every sync does ~6 O(n) passes (slot-vector rebuild, stamp fold,
  candidate/key loop, line/display prefix arrays, heights comparison, line
  count). A one-block sync is 2.016 ms, an idle sync 1.122 ms: most of the
  "173x" is this baseline, not reuse. This is the gap between the measured
  numbers and the ideas file's ~1-3 ms target being comfortable.
- **Fix:** add a revision counter to `BlockIndex` (bumped by `apply_edit`) or
  accept an explicit dirty token, and remember the last reveal caret so a
  caret-only move re-keys just the two affected blocks. That turns typing into
  `O(log n + dirty block)`.

### F-TR-005 - The claimed-block seam is the right fix, but the exact API must not consume stale retained spans

- **Severity:** Medium
- **Confidence:** Medium (staleness proven; exact API is a proposal)
- **Evidence:** `engine.rs:70-96` (stamp folds id+hash, not position),
  `engine.rs:232-246` + `report.md:232-246` (limitation 1),
  `.swarm/units/KU-win-015/repro/src/bin/claims.rs` (retained spans `[8..19]`
  vs fresh `[11..22]` after inserting `x\n\n` above a definition, stamp
  unchanged), `defcost` repro: `index.definitions()` costs **29.6 ms on the
  fixture even though it has 0 definitions**.
- **Expected:** decorating one claimed block after an edit does not rebuild the
  document-wide `DefinitionMap`.
- **Actual:** today only claim-free blocks avoid it (`DisplayMap::build_cached`
  -> `InlineCache::parse_tree` -> `index.definitions()` for the cache key, and
  `block_claims` -> `index.definitions().spans()`). A naive
  `decorate_block_with_definitions(index, block, reveal, &map)` would either
  still call `index.definitions().spans()` (no win) or hide definitions at stale
  ranges after an edit above a definition, because the stamp deliberately ignores
  position.
- **Fix (exact API):**
  ```rust
  // kern-core::decoration
  pub fn decorate_block_with_definitions(
      index: &BlockIndex, block_index: usize, reveal: Reveal, definitions: &DefinitionMap,
  ) -> Vec<DecorationPiece>;
  pub fn decorate_block_cached_with_definitions(
      cache: &mut InlineCache, index: &BlockIndex, block_index: usize,
      reveal: Reveal, definitions: &DefinitionMap,
  ) -> Vec<DecorationPiece>;
  // kern-core::cache
  impl InlineCache {
      pub fn parse_tree_with(
          &mut self, index: &BlockIndex, block_index: usize, definitions: &DefinitionMap,
      ) -> Arc<InlineParse>;
  }
  // kern-core::decoration (private)
  fn block_claims(
      index: &BlockIndex, block_index: usize, block_range: &Range<usize>, spans: &[Range<usize>],
  ) -> Vec<Claim>;
  // and, to delete the engine's policy mirror (F-TR-010):
  pub fn has_block_claims(index: &BlockIndex, block_index: usize) -> bool;
  ```
  Pass `&[]` as spans for blocks whose text has no `]:` marker (no definition
  span can intersect them; verified on the fixture and crafted cases in
  `.swarm/scratch/KU-win-015/repro/src/bin/spans.rs` - worth a debug assertion
  in kern-core), and fall back to `index.definitions().spans()` only for `]:`
  blocks. Those 70 blocks already pay the map build when edited (their hash
  feeds the stamp), while the other ~20k claim blocks stop paying it.

### F-TR-006 - `LayoutView` is not yet sufficient to wire into `kern-view`

- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `engine.rs:866-1012` (LayoutView surface) vs `kern-view`
  usages `state.rs:505, 528-542, 559-577, 812-814, 894-940, 1258-1261`;
  `report.md:254-255` (limitation 5).
- **Expected:** the next unit can swap `Layout<M>` for `LayoutEngine<M>` with a
  mechanical change.
- **Actual:** the view uses `blocks()` (slice), `display_map(block)` (absolute
  display base), `line_at_source`, `line_at_display_with`, `caret_rect_with`,
  `offset_at_point_with` and `summary()`; `LayoutView` has none of them
  (`block_display_map` is base-0 and source-stale, F-TR-002). Hit testing stays
  on the M0 `Layout`, so the engine replaces only part of the view's layout use.
- **Fix:** port the mapping/hit-testing surface onto `LayoutView` by
  parameterizing `walk_line_stops`/`caret_line` over line accessors shared with
  `Layout`, or plan a dual-structure view for one more unit and say so. The
  viewport anchor is not missing from `sync`: the view can capture
  `anchor(line, offset)` before and `resolve_anchor` after, which is arguably the
  right split.

### F-TR-007 - `LayoutAnchor` is not content-stable inside the anchored block

- **Severity:** Medium
- **Confidence:** Medium
- **Evidence:** `engine.rs:201-223` (anchor is block id + local line + offset),
  `engine.rs:422-448`, test `incremental.rs:394-432` (only edits above).
- **Expected:** the anchored line keeps its content across a sync.
- **Actual:** an edit or a reveal change inside the block that adds/removes
  wrapped lines before the anchored line re-points the anchor at different
  content, and `resolve_anchor` still returns `Some`. For caret/scroll
  anchoring while typing this is the common case. `anchor()` also cannot
  anchor the document-end line (`locate` rejects `line == line_count`) or a
  caret in a block gap.
- **Fix:** pin a source offset (or per-line content hash) and resolve by
  containment/search inside the block; or document the positional semantics and
  restrict the API to edits outside the block. The brief's AC as written is met
  by the current test.

### F-TR-008 - Reuse key omits context-derived block metadata (`leaf`, `container_path`)

- **Severity:** Low
- **Confidence:** Medium (argument, no repro)
- **Evidence:** `engine.rs:591-596` (key = id, hash, reveal, stamp),
  `kern-core/src/decoration.rs:424, 476-480, 487-520` (decoration consumes
  containers and leaf), `block_index.rs:336-346` (ids are preserved when the
  reparse has the same count and public `kind` sequence, which says nothing
  about `leaf`/`containers`).
- **Expected:** the key determines the decoration.
- **Actual:** a block can keep its id and content hash while `leaf` or the
  container fields change, and the slot is reused. I searched 200 seeds x 25
  random edits for such a reuse and found 7 metadata changes under matching
  `(id, hash)` but 0 decoration changes
  (`.swarm/scratch/KU-win-015/repro/src/bin/context_search.rs`), so this is an
  incomplete proof, not a demonstrated bug.
- **Fix:** fold `(leaf, container_path())` into the slot key hash (cheap), or add
  a randomized test that asserts decoration equality whenever the key matches.

### F-TR-009 - The per-sync `InlineCache` never hits

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `engine.rs:560` (a fresh `InlineCache::default()` per sync),
  `engine.rs:810-819` (each block is built at most once per sync).
- **Expected:** a cache retained across syncs, or none.
- **Actual:** every lookup misses; the only effect is that the miss path pays
  `index.definitions()` for its key. It is dead weight as written.
- **Fix:** drop it (call the uncached decoration), or retain it across syncs once
  F-TR-005 gives it a key that does not force the index map.

### F-TR-010 - `has_no_block_claims` mirrors `kern-core`'s claim policy by hand

- **Severity:** Low
- **Confidence:** Medium
- **Evidence:** `engine.rs:770-790` vs `kern-core/src/decoration.rs:420-523`.
- **Expected:** one owner of "does this block have claims".
- **Actual:** the mirror is sound for today's claim sources (containers, ATX/
  setext/fence/table/thematic/definition markers), but a new claim role in
  `kern-core` would silently send the block down the fast path and drop the
  claim. Only the randomized differential would notice, and only if it builds
  that shape.
- **Fix:** expose `has_block_claims` from `kern-core` (natural alongside
  F-TR-005) or add a targeted test asserting `has_no_block_claims =>
  decorate(parse) == decorate_block(...)` over a corpus.

### F-TR-011 - Report claims fractional-height differential proof the cited test does not give

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `report.md:135` ("proven by the differential test ... including
  fractional and zero heights"); `incremental.rs:157-205` uses the default
  20.0 line height; `incremental.rs:263-291` covers fractional heights only
  against the view's own round-trip, not the M0 oracle.
- **Expected:** the report cites the evidence it actually has.
- **Actual:** I independently ran a randomized differential at line heights
  18.4, 13.7, 0.5, 0.0 (12 seeds x 30 edits, random widths/reveals, comparing
  every line, `y_for_line`, `line_at_y` and `viewport` against
  `Layout::build_with_metrics_and_reveal`) - it passes
  (`.swarm/scratch/KU-win-015/fractional/src/main.rs`), so the claim is true but
  not proven in-repo.
- **Fix:** use a random line height in the in-repo differential (or add a second
  loop) rather than rewording, since it is cheap and would make the claim true.

### F-TR-012 - Claim-block breakdown does not add up

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `report.md:235-237`: 13479 containers + 6545 leaf markers + 70
  `]:` = 20094, while the union is 20023.
- **Expected:** the parenthetical explains the 74% number.
- **Actual:** the categories overlap by 71 blocks (a block can be both a
  container and carry a leaf marker); my count reproduced the individual
  numbers and the 20023 union
  (`.swarm/scratch/KU-win-015/repro/src/bin/claims.rs`).
- **Fix:** say the categories overlap, or report the union only.

### F-TR-013 - No memory number for the retained engine

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `report.md` (no memory figure); ideas file
  `.swarm/units/KU-win-014/refinement/ideas.md` section 1.9 item 2 asked for a
  counting-allocator measurement because memory is the hidden constraint of map
  reuse.
- **Expected:** a retained-size or RSS number next to the timing numbers.
- **Actual:** I measured a ~119 MB RSS delta for `LayoutEngine::new` on the
  3.8 MB fixture, essentially the same as the M0 `Layout` (~118 MB)
  (`.swarm/scratch/KU-win-015/repro/src/bin/memory.rs`; RSS deltas are an upper
  bound, not retained size). For view wiring this matters: the engine must
  replace the `Layout`, not coexist with it.
- **Fix:** add the number to the report before the view keeps both structures.

### F-TR-014 - `BlockHeights` duplicates `HeightSummary`'s Fenwick implementation

- **Severity:** Low
- **Confidence:** Medium
- **Evidence:** `engine.rs:225-311` vs `summary.rs:21-177` (rebuild, update,
  prefix, descent are line-for-line the same algorithm over `f64` instead of
  `f32`).
- **Expected:** one prefix-sum implementation with an `f32`-viewing adapter.
- **Actual:** two descents to keep in sync; the doc even says "same shape".
- **Fix:** generalize the private tree (e.g. `PrefixSum` over `f64` with
  `prefix_f32`/comparison helpers) and have `HeightSummary` wrap it.

### F-TR-015 - Minor view complexity: `LayoutView::block` recomputes the block prefix per line; `resolve_anchor` is a linear id scan

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `engine.rs:919-932` (loop calls `line_end`/`line_top`),
  `engine.rs:1031-1039` (`heights.prefix(block)` per call), `engine.rs:439-448`
  (`slots.iter().position`).
- **Expected:** O(lines) for `block`, O(log n) or O(1) for an anchor resolve.
- **Actual:** O(lines x log n) and O(blocks).
- **Fix:** hoist the block prefix out of the loop; keep an id -> position map if
  anchoring becomes a per-frame call.

### F-TR-016 - `LayoutEngine::new` builds the `DefinitionMap` unconditionally

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `engine.rs:372`; `defcost` repro measures 29.6 ms for
  `index.definitions()` on the fixture (which has zero definitions).
- **Expected:** a document with no `]:` anywhere needs no definition parse.
- **Actual:** opening any document pays a full-document pulldown parse for the
  map, even when `definitions_stamp == FNV_OFFSET` proves it is empty.
- **Fix:** if the stamp is `FNV_OFFSET`, start with `DefinitionMap::new()` and
  skip the parse (composes with F-TR-001's fix). On the fixture the 70 marker
  blocks make the stamp non-zero, so this only helps marker-free documents -
  still worth it, and the seam (F-TR-005) is what removes the fixture's 30 ms.

## Strengths

- **The differential test is the real thing.** After every edit of a seeded
  sequence (40 seeds x 40 edits, monospace + proportional, widths 8-400,
  random `NONE`/caret reveal) it compares every `BlockLayout` and every
  `LineBox` (source/display/content ranges, width, y, height, baseline), the
  display range, total height, `y_for_line` at every line, `line_at_y` /
  `block_at_y` at random y (negative, 0, total, NaN, random) and random
  viewports against the M0 `Layout`, and cross-checks the incremental
  definitions stamp against the from-scratch function every step. Keeping the
  M0 `Layout` as the oracle is exactly right.
- **The height model is carefully equivalent to M0's.** Exact `f64` block
  prefixes, one `f32` rounding on read, prefix comparisons that round the running
  sum before testing, and exposed line heights as `f32` differences of
  consecutive tops. I verified the equivalence at fractional heights
  independently (F-TR-011) - it holds because the f64 sum of f32 height
  differences telescopes exactly for one line height per document.
- **Block-relative storage is the right architecture.** Source/display/y are
  local to the slot, absolutes are materialized by `LayoutView`, and the
  display map is built at base 0 - the non-negotiable precondition for map
  reuse that the ideas file called out (1.2.1).
- **The reuse-key reasoning is explicit and conservative in the right
  direction.** The closed reveal interval is correct (caret at a shared boundary
  rebuilds both neighbours), and the `]:`-marker definitions stamp is a sound
  over-approximation: it over-invalidates, never under-invalidates (modulo
  64-bit collisions, documented), and never forces the definition map by
  itself.
- **The byte-range delta derivation is a genuinely nice optimization** (avoid
  per-block rope lookups), with a correct and documented fallback for the
  zero-char-delta multibyte case.
- **Deterministic, duration-independent evidence.** `SyncStats`, rebuild
  generations and `CountingMetrics` (calls, not time) make reuse observable; the
  work-proof test shows one edited block measures ≤ 2x its chars, ≥ 10x less
  than a full build, and an idle sync measures nothing.
- **Honest limitations.** The report names the claimed-block cost, the O(n)
  remainder, the single-line-height numeric model, and the stale-span hazard of
  the retained map. That last one is exactly why F-TR-005 must be designed
  carefully, and the report already flags it.
- **Scope discipline.** No `kern-core` change, no view integration, no
  dependency change; the M0 `Layout` API is untouched and the wrapping core was
  extracted rather than forked.

## Gate evidence reproduced

- `cargo test -p kern-layout`: 67 tests pass (11 unit, 14 hit, 7 incremental,
  26 layout, 1 randomized, 8 viewport).
- `cargo clippy --workspace --all-targets -- -D warnings`: clean;
  `cargo fmt --all --check`: clean.
- `layout-bench` on this machine (3.8 MB fixture): 27096 blocks, 56454 lines,
  height 1129080 px, stamp `0x58b7cdd47fadf424`, 7073 fast-path blocks -
  identical structural numbers to the report. Timings vary: layout-build
  253.6 ms, sync-1-block-plain 2.016 ms, sync-1-block-marker 66.2 ms, sync-16
  7.1 ms, sync-idle 1.1 ms, speedup 125.8x (gate 20x passes). The report's
  1.320/35.087 ms are optimistic relative to this run but the same order; the
  variance is worth quoting as a range.
