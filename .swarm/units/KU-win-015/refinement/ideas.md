# KU-win-015 refinement ideas - incremental layout M1 and the next moves

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: `LayoutEngine` over `BlockIndex` - block-slot reuse keyed by
`(id, content_hash, reveal key, definitions stamp)`, block-relative
`SlotLine`s, an exact `f64` block Fenwick (`BlockHeights`), `LayoutView`,
`LayoutAnchor`/`AnchorPosition`, deterministic `SyncStats` and
`CountingMetrics` (7 differential/reuse/work-proof tests). Measured on the
3.8 MB fixture (27,096 blocks, 56,454 lines): full build 229 ms,
one-block sync 1.32 ms (173.8x), idle sync 1.75 ms, 16-block sync 7.3 ms - and
**35.1 ms for a block with block-level decoration claims**, the one measured
limitation. The engine is not wired into `kern-view` yet: every command still
rebuilds the whole document (~300 ms).

The five open threads, in order: the claimed-block gap (section 1), the O(n)
remainder of a sync (section 2), view integration (section 3), viewport-limited
layout (section 4), shell M0 (section 5), then the ranking (section 6).

## 0. What must not regress

1. **Differential equality with the M0 `Layout`** on every observable - keep
   `Layout::build_with_metrics_and_reveal` as the permanent oracle; never
   delete it.
2. **The exact numeric model**: `f64` local prefixes, `f64` block prefixes,
   one `f32` rounding on read, prefix comparisons that round the running sum
   to `f32` before testing (`summary.rs:148-176`, `engine.rs:284-310`).
3. **The reuse contract**: all four key components; reveal is the closed byte
   interval `start <= caret <= end`; the definitions stamp is conservative
   (over-invalidates, never under-invalidates).
4. **`SyncStats` meanings** are duration-independent counters - add fields,
   do not silently change what an existing one counts.
5. **The 20x bench gate** stays; raise it only with measured headroom.
6. **No kern-core rebuild on the reuse fast path** - and once the claimed-block
   seam lands, that must hold for every block, not 26% of them.

## 1. Closing the claimed-block gap

### 1.1 Where the 34 ms go, exactly

For a block with claims, `build_slot` takes the else branch
(`engine.rs:818`):

```
DisplayMap::build_cached(cache, index, block, reveal, 0)      display.rs:212
  -> decorate_block_cached(cache, index, block, reveal)        decoration.rs:317
       -> cache.parse_tree(index, block)                       cache.rs:131
            -> entry(): key includes index.definitions().identity()   cache.rs:148
            -> miss: parse_inline_tree_with(index, block, index.definitions())  cache.rs:155
       -> decorate_block_with_parse(index, block, parse, ..)   decoration.rs:335
            -> block_claims(...) -> index.definitions().spans()  decoration.rs:432
```

`BlockIndex::apply_edit` drops the `OnceLock` (`block_index.rs:357`), so the
first `index.definitions()` after an edit runs the full-document pulldown
parse (`DefinitionMap::from_index`) - measured at ~34 ms of the 35.1 ms. The
inline parse and the claims then both use that one map. Nothing else in the
marker path is slow: one block's parse + claims + wrap is tens of
microseconds.

### 1.2 The seam: `decorate_block_with_definitions`

The minimal seam is one public entry point plus the cache primitive it uses:

```rust
// kern-core/src/cache.rs
impl InlineCache {
    /// Full inline parse of `block_index`, resolving references against
    /// `definitions` instead of `index.definitions()`.
    /// `definitions` must describe the same document as `index`; the cache
    /// keys on `definitions.identity()`.
    pub fn parse_tree_with(
        &mut self,
        index: &BlockIndex,
        block_index: usize,
        definitions: &DefinitionMap,
    ) -> Arc<InlineParse>;
}

// kern-core/src/decoration.rs
/// `decorate_block_cached` with an explicit definitions map, used for both
/// the inline parse and the reference-definition claims. `definitions` must
/// be geometrically valid for `index`: every span in the index's current
/// byte coordinates.
pub fn decorate_block_with_definitions(
    cache: &mut InlineCache,
    index: &BlockIndex,
    block_index: usize,
    reveal: Reveal,
    definitions: &DefinitionMap,
) -> Vec<DecorationPiece>;
```

Implementation notes:

- Factor `entry()` into `entry_with(index, block, definitions)`; the
  `CacheKey.definitions` field becomes the passed map's `identity()`. Mixing
  `parse_tree` and `parse_tree_with` for one block can never false-hit
  because the keys differ whenever the maps differ (`identity` is
  attribution-aware, `definitions.rs:267-282`).
- Thread `spans: &[Range<usize>]` through `decorate_block_with_parse` and
  `block_claims`; the existing public functions pass
  `index.definitions().spans()`.
- No `display.rs` change: the engine already composes
  `DisplayMap::from_pieces` itself on the fast path (`engine.rs:810-816`), and
  `build_cached` is exactly `decorate_block_cached` + `from_pieces`
  (`display.rs:228-233`). The engine calls the new decorate, then
  `from_pieces(&text, source, &pieces, 0)`.
- After the seam, `has_no_block_claims` stops being a correctness fork: keep
  it only if it still saves measurable work (it skips the claims pass), or
  delete it for one code path.

### 1.3 The stale-span problem - the decision that shapes the design

`DefinitionMap::spans` and `Definition::span` are **absolute document bytes**
(`definitions.rs:77,114,247`). The engine retains its map across edits
(`engine.rs:332`) and refreshes it only when the definitions stamp changes
(`engine.rs:552-558`). But the stamp only folds blocks whose text contains
`]:` (`engine.rs:64-96`): an edit anywhere else shifts every later span while
leaving the stamp unchanged, so a naive seam would hide the wrong bytes - an
S1-class visual corruption, not a perf bug.

Options:

- **(a) Rebase the retained map on shift.** Add to `DefinitionMap`:
  `pub fn rebase(&mut self, at: usize, delta: isize)` (or a
  `rebase_after(&mut self, at: usize, delta: isize) -> bool` that refuses when
  a span straddles `at`). Shift every span with `start >= at` by `delta`
  (`spans` and `Definition::span`); labels, epochs, `fingerprint` and
  `identity` are position-free and stay valid. The engine already knows
  `byte_delta` (`engine.rs:519-529`) and can derive the edit envelope from
  the sync loop (first and last positions whose old `char_range` matches
  neither delta rule). Spans intersecting the envelope force a rebuild - and
  for definition-block edits the stamp already forces one, so this is only
  belt-and-suspenders. `Definition::block_index`/`block_id` become build-time
  attribution (the parser only uses `get(label)`, so this is a doc note, not
  a bug).
- **(b) Retain the map in `BlockIndex`.** `apply_edit` already knows the edit
  range, the byte delta and the old/new block split (`block_index.rs:246-358`);
  it could keep the `OnceLock` when the edit cannot affect definitions and
  rebase spans, dropping it otherwise. Every consumer wins (view, tests,
  engine), and the engine stops carrying a second map. Costs: `BlockIndex`
  semantics change ("definitions() is always fresh" must become "always equal
  to a fresh build"), and the attribution fields need remapping or a doc note.
- **(c) Rebuild the map on every length-changing edit** - defeats the purpose
  (typing always changes length). **Reject.**
- **(d) Fork block-claim decoration into kern-layout** - already rejected in
  the build report (~800 lines of policy). **Reject.**

**Recommend (a)** for now: smallest blast radius, no `BlockIndex` semantic
change, fully testable in kern-core + kern-layout. **Option (b)** if the
kern-core owner wants one map for everyone; it would also let `Layout` benefit
without engine involvement.

### 1.4 Exact edit envelope (also feeds section 2)

- **Recommend** deriving it in `sync` from data it already walks: the first
  and last block positions whose `slot.char_range != block.range` and that
  match neither the "before" nor the "after" delta rule; envelope =
  old `source.start` of the first .. old `source.end` of the last.
- **Option** `BlockIndex::last_edit() -> Option<EditInfo>` instead, recorded
  by `apply_edit` from `from_idx`, `suffix_start`, `delta` and the old byte
  range (`block_index.rs:260-358`). Exact, removes inference, and is the
  backbone of section 2.3. Recommend if kern-core scope is open.
- **Reject** shifting spans by the global byte delta without an envelope:
  a span before the edit would move too.

### 1.5 Tests

- **kern-core, rebase**: random documents with definitions and random edits
  above/below/inside them; after `rebase`, `spans()` equals a fresh
  `DefinitionMap::from_index(&index).spans()`, `get(label)` equals for every
  label, `identity`/`fingerprint` unchanged. Include edits that join/split
  lines and multibyte text.
- **kern-core, decoration equality**: every block of the fixture and of
  generated documents, every reveal (`NONE`, caret at block start/middle/end),
  `decorate_block_with_definitions(&mut cache, index, block, reveal,
  &index.definitions())` equals `decorate_block_cached(&mut fresh, index,
  block, reveal)`.
- **kern-core, staleness regression** (fails on a no-rebase seam): document
  with a paragraph, a definition, then a quote/list block; edit the paragraph
  above; rebase; decorate the definition block and the later claimed block;
  must equal the oracle.
- **kern-layout, engine**: extend the differential generator so claimed
  blocks and definitions are guaranteed present; keep 40 seeds x 40 edits.
  Assert `blocks_rebuilt == 1` and `summary_updates == 1` after editing a
  marker block. For a deterministic "the index map was not built" proof, add
  a small `BlockIndex::definitions_builds() -> u64` counter (or a test-only
  probe) and assert it does not move across a sync.
- **bench**: add a marker speedup line and gate `sync-1-block-marker` at,
  say, `< 2 ms` (or `< 2x plain`), not just the plain line.

### 1.6 Expected sync time for all blocks

| Case | Today | After seam | After seam + section 2 tiers 0-1 (estimate) |
|---|---:|---:|---:|
| 1-block plain | 1.32 ms | 1.32 ms | ~0.5-0.8 ms |
| 1-block marker | 35.09 ms | ~1.3-1.6 ms | ~0.6-0.9 ms |
| idle | 1.75 ms | 1.75 ms | ~0 ms |
| speedup vs 229 ms build | 174x / 6.5x | ~150-175x for **every** block | ~280-450x |

The seam turns the marker path from "map rebuild" into "one block parse" -
the brief's 1-3 ms target then holds for 100% of blocks instead of 26%.

## 2. The O(n) remainder

### 2.1 Where it goes today

Idle sync is 1.754 ms, one-block 1.32 ms over 27,096 blocks ~= 50-65 ns/block.
Per sync, even with nothing changed, the engine does:

- `std::mem::take(&mut self.slots)` into `Vec<Option<BlockSlot>>`, then a new
  `Vec<BlockSlot>` of capacity n (`engine.rs:471,561-562`), plus n-sized
  `heights`, `definition_flags` and `candidates` vectors
  (`engine.rs:535,503,562`) - five n-sized allocations and element moves.
- The prefix/suffix id scan (`engine.rs:478-490`) - O(n) comparisons for an
  edit far from either end.
- The definitions-stamp fold over every block (`engine.rs:534-551`).
- `line_starts`/`display_starts` cleared and re-pushed (`engine.rs:689-698`).
- `lines_after` recounted from scratch (`engine.rs:677`).
- The heights comparison loop over every block (`engine.rs:700-706`).

### 2.2 Tier 0 - cheap, no new structure

- **Recommend `BlockIndex::revision() -> u64`** bumped in `apply_edit`. The
  engine stores `(revision, width, reveal)`; when all three are unchanged it
  returns empty stats in O(1). Makes scroll and no-op commands free and
  `sync` idempotent by construction. Idle 1.75 ms -> ~0.
- **Recommend** collecting changed positions while building, and updating the
  Fenwick only for those - delete the n-wide compare loop. Unchanged slots
  have unchanged heights by definition.
- **Recommend** `lines_after = lines_before - lines_removed + lines_inserted`
  instead of the recount (the debug asserts already prove it).
- **Recommend** fusing `candidates` and `definition_flags` into the main loop:
  prefix positions are identity, suffix positions are offset identity, only
  the middle needs the `HashMap`. One less n-sized vector, and the middle map
  shrinks to the changed region.
- **Recommend** in-place reconciliation: `slots.splice(prefix..old_len -
  suffix, new_middle)` instead of a new Vec; patch `line_starts`/
  `display_starts` suffixes by constant deltas (skip entirely when the delta
  is 0 - the common typing case keeps line count stable); rebuild `heights`
  only when the block count changed.
- **Recommend** retaining the `InlineCache` on the engine instead of creating
  it per sync (`engine.rs:560`): undo restores identical keys, so it turns
  undo/redo rebuilds into hits. Bound it (default 4096 entries < 27k blocks;
  document that a full rebuild thrashes).

Expected after Tier 0: idle ~0, one-block ~0.6-0.9 ms (estimate, verify by
measurement before claiming).

### 2.2b Tier 1 - stop scanning what the index already knows

`apply_edit` computes `from_idx` (reparse start), `suffix_start` (converged
suffix in old coordinates) and `delta` (`block_index.rs:260-358`). Exposing
`BlockIndex::last_edit() -> Option<EditInfo { reparse: Range<usize>, block_delta:
isize, char_range: Range<usize>, byte_range: Range<usize> }>` (new-coordinate
`reparse`, old-coordinate byte range) removes the prefix/suffix scan, the id
middle map for the untouched tail, and the section 1.4 inference in one move.
With it, one edit touches O(changed blocks + reparse region) slots; the only
remaining O(n) writes are the two suffix patches and one splice memmove
(~0.1-0.2 ms at 27k blocks). **Recommend** if the kern-core scope is open; it
is the single biggest O(n) cut with no new data structure.

### 2.3 Tier 2 - order-statistic structure (only if still > 0.5 ms)

Two designs, both replacing the flat `Vec` + prefix arrays:

- **(a) Fenwick per array** (lines, display, height) with `Vec<BlockSlot>`:
  O(log n) queries and point updates, O(n) rebuild on block-count change
  (27k entries, ~0.1 ms). Simple, keeps random access, no new invariants.
- **(b) Implicit treap/AVL over `BlockSlot`** with subtree aggregates
  `(line_count, display_len, height: f64)`: O(log n) split/merge makes
  insert/remove/reorder allocation-free and removes `line_starts`,
  `display_starts` and `BlockHeights` entirely. `locate(line)` descends by
  line-count; `line_at_y` descends by height using the **same f32-rounded
  comparison** as `HeightSummary::descent` (`summary.rs:160-176`) so the
  numeric model survives. Effort ~400-600 lines including property tests;
  risk is the numeric model and iteration order, mitigated by keeping the
  current Vec engine as the oracle.

**Recommend** Tier 0 + Tier 1 first, measure, and only build (b) if p50 stays
above ~0.5 ms or viewport-limited layout needs O(log n) inserts anyway.
Convergence check: `BlockHeights` and `HeightSummary` are near-duplicates
(`engine.rs:230-311`, `summary.rs:22-177`) - extract one generic `f64`
prefix structure while doing this so two numeric implementations cannot
drift. **Reject** building the treap before a phase profile exists.

### 2.4 Multi-edit caveat

The 16-block sync (7.3 ms) is O(n) because scattered edits make prefix and
suffix tiny, so the middle `HashMap` holds nearly every block. The view syncs
per command, so this is an artificial batch case - do not optimize for it.
If batch syncs become real, `last_edit()` describes only the last edit; the
fix would be a small edit log or per-edit syncing.

### 2.5 Minor O(n) reads outside sync

- `resolve_anchor` linearly scans slots for the block id (`engine.rs:440`) -
  ~30 µs at 27k blocks, called per anchored command. **Option**: keep an
  id->position map only when anchoring is used, or accept it.
- `LayoutView::block()` sums per-line f32 differences for the height
  (`engine.rs:919-932`). The slot already has the exact `f64` height; cache
  the `f32` block height at sync (must match `Layout`'s sum-of-differences
  exactly - verify in the differential).

## 3. Wiring the engine into kern-view

### 3.1 What the view uses from `Layout`

From `windows/crates/kern-view/src/state.rs` (44 call sites):

| Used | On `LayoutView` today |
|---|---|
| `metrics()`, `line_count()`, `line(i)`, `total_height()`, `viewport()` | yes |
| `line_at_y` via `summary()` | yes as `line_at_y()` |
| `blocks()` slice, `display_map(block)` | partial (`block(i)`, `block_display_map` at base 0) |
| `caret_rect_with()`, `offset_at_point_with()` | **missing** (hit testing) |
| `line_at_source()`, `block_at_source()` | **missing** |

So the unit is mostly: move hit testing (`hit.rs`) and source lookup
(`layout.rs:337-382`) onto a shared abstraction, and add the missing
`LayoutView` accessors.

### 3.2 The missing piece: text for atoms

Hit testing needs the block's source text to build atoms
(`hit.rs:128-169`, `layout.rs:608-674`). `LayoutEngine` keeps slots but not the
text. Options:

- **Recommend** the engine holds a `TextBuffer` snapshot (`buffer.rs:27-52`:
  `TextBuffer` is `Clone`, ropey clones share chunks, O(1)). `sync` refreshes
  it from the index; `LayoutView` can then slice any block for atoms, and the
  same snapshot serves viewport-limited rewraps (section 4). Memory is a rope
  clone, not a copy.
- **Option** store `source: String` per slot: simpler, but duplicates the
  whole document (~3.8 MB + 27k `String` headers) and buys nothing else.
- **Option** pass `&BlockIndex` into every `LayoutView` call: ugly, and the
  view would need to thread it through every helper.

### 3.3 State changes

- `layout: Layout<M>` -> `engine: LayoutEngine<M>` (`state.rs:66`); keep
  `index` as the edit source of truth.
- Drop `revealed_caret` and `layout_dirty` (`state.rs:79-84`): the engine keys
  on them.
- `rebuild_layout`/`sync_layout` (`state.rs:443-467`) become one
  `self.engine.sync(&self.index, self.width, Reveal::caret(self.caret.offset))`;
  `outcome.layout_rebuilt = !stats.is_empty()` - keep the field name and
  document that it now means "layout work happened".
- `set_width` is a width change on the next sync; scroll-only commands do not
  sync at all (or rely on the revision early-out).
- `layout()` returns `LayoutView<'_>`; `metrics()` from `engine.metrics()`.

### 3.4 Anchoring on the caret

Before syncing, capture an anchor for the caret's line in the **old** layout:
`engine.anchor(old_line_of(caret.offset), caret_x)`. After syncing,
`resolve_anchor`; if it resolves, `scroll += new.y - old.y` (only when the
line is near the viewport), then the existing `follow_caret` + `clamp_scroll`.
Edits below the anchor produce zero adjustment; edits above shift by exactly
the height delta. `Anchor::None` (width change) clamps only. This is the
policy the engine's `LayoutAnchor` was built for; the view owns it.

### 3.5 Selection and copy

M0 has no selection painting yet, but `selected_display_text`
(`state.rs:222-244`) iterates `layout.blocks()` and `display_map(block)` - if
`block_display_map` returns base-0 maps, audit every display-offset use
(they look block-relative today, e.g. `state.rs:240` subtracts
`map.display().start`; `last_stop_before` at `state.rs:540-555` is relative
too). The differential must compare `copy_text(Plain/Markdown)` too, not just
geometry. When selection painting lands, `rects_of_source_range` belongs on
`LayoutView` with affinities, not in the view.

### 3.6 Tests and gate

- Differential per command: reuse the M0 randomized command trace and compare
  the view's `LayoutView` against a fresh `Layout` oracle after **every**
  command (geometry, hit tests at random points, caret rects, copy text).
- Work proof with `CountingMetrics`: a one-char insert measures at most ~2x
  the caret block's chars; a scroll measures nothing.
- Idempotence: repeating a command with no change gives `SyncStats::is_empty()`.
- Anchoring: edit above/below the caret and assert the anchored line's screen
  position is unchanged after the scroll adjustment; undo restores it.
- Bench: `command-bench` before/after - the headline is commands/s. Today 3.6
  mixed; expect ~1.3 ms plain and ~35 ms claimed until section 1 lands
  (~0.6-1 ms after 1+2). Record p50/p99.

### 3.7 API compatibility

`EditorState::layout() -> &Layout<M>` is public and used by tests and
`command-bench`; changing it to `LayoutView<'_>` is a breaking change for every
call site. **Recommend** doing it now (the only consumers are in-repo) rather
than keeping two layout fields. `Layout` stays as the oracle for tests.

## 4. Viewport-limited layout

Typing is fixed by reuse; viewport limiting is the cold-open/resize win. Full
build on open is 229 ms; index build is 69 ms; the wiki budget is first paint
<= 100 ms.

- **Recommend** an explicit request, not a mode:
  `LayoutRequest { reveal: Reveal, viewport: Option<(f32, f32)>, overscan: usize }`.
  `None` = today's whole-document behavior; the differential keeps testing it.
- **Exact set**: blocks of every viewport line + overscan + the caret block +
  selection ends + composition range + the neighbour `Join` would touch. All
  others are *estimated*.
- **Estimation**: keep a small height cache keyed by
  `(content_hash, width.to_bits())`; fall back to
  `ceil(display_len_estimate * avg_advance / width) * line_height` with
  `display_len_estimate = block byte len * avg UTF-16/byte ratio` and
  `avg_advance` from the last exact block. Estimates must be finite and
  non-negative; they only need to converge as blocks become exact.
- **Scrollbar wobble is the known cost**: `total_height` changes as estimates
  become exact. Pair with viewport-top anchoring (no visible jump); accept the
  thumb wobble in M1 or add a per-block height cache on disk later.
- **Resize**: maps are reused (keys unchanged), only exact blocks rewrap, the
  rest re-estimate - ~ms instead of 226 ms.
- **Cold open**: index 69 ms + one visible window of layout -> first paint well
  under 100 ms.
- **Tests**: every line intersecting the viewport equals the oracle; the caret
  block is always exact; `line_at_source` on an estimated block returns its
  single estimated line (audit: motions, `line_edge`, `join` only query the
  caret block - pin that invariant); `line_at_y` inside the viewport equals the
  oracle.
- **Risk**: it changes `total_height` semantics (drifting) and every consumer
  that assumes "layout == document". Keep it opt-in per request and land it
  after view integration. Effort 3, risk 3.

## 5. Shell M0

The smallest runnable Win32 app: a window over a file, GDI paint of line boxes,
`WM_CHAR`/`WM_KEYDOWN` translated to `Command`s, gated by a cross-target
**check** only (`x86_64-pc-windows-gnu` is installed; there is no MinGW linker
and no Wine on this host, so a cross-built exe could neither link nor run).

- **Shape** (from KU-win-014 section 3, still right):
  `windows/crates/kern-shell/{main.rs, app.rs, win32.rs, gdi_metrics.rs}` plus
  `kern-view/src/input.rs` (pure `Key`/`Modifiers`/`Event` ->
  `commands_for(event, &state)`, exhaustively tabled and tested on Linux).
  `unsafe` only in `win32.rs`/`gdi_metrics.rs`; `kern-view` stays
  `#![forbid(unsafe_code)]`.
- **Smallest honest subset**: open file, paint visible lines + caret, type,
  arrows/Home/End/Page, Backspace/Delete/Enter, wheel, resize. Ctrl+A/C/X/V/Z/Y/S
  if time - each is a few lines once the seams exist.
- **Message map**: `WM_CREATE` create font/back buffer; `WM_SIZE` width +
  viewport height; `WM_PAINT` memory DC + `BitBlt`; `WM_KEYDOWN` ->
  `input::Event::Key` (filter control chars so `WM_CHAR` does not double-apply);
  `WM_CHAR` -> `Event::Text`; `WM_MOUSEWHEEL` -> `Event::Wheel`;
  `WM_ERASEBKGND` return 1; `WM_CLOSE`/`WM_DESTROY`.
- **Paint**: GDI + Consolas for M0; `GdiMetrics` must measure with the *same*
  `HFONT` the painter uses (`GetTextExtentPoint32W` per char,
  `TEXTMETRICW.tmHeight/tmAscent`), because per-char metrics cannot express
  kerning while `ExtTextOutW` applies it to proportional fonts. Monospace is
  the M0 contract; DirectWrite removes it later.
- **Gate**: `cd windows && cargo check --workspace --all-targets --target
  x86_64-pc-windows-gnu` plus clippy for that target, plus the host suite for
  the trace runner. Do not add `cargo build --target` - it fails at link and
  buys nothing. Add `windows-sys` under `[target.'cfg(windows)'.dependencies]`
  in the workspace.
- **What it cannot validate on this host**: real message ordering, IME/TSF,
  DPI transitions, font fallback, latency. Say it in the report. Keep
  `win32.rs` so thin that the Linux-testable `app.rs` holds the logic.
- Effort 3, risk 2.

## 6. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **kern-view integration** - engine into `EditorState`, hit testing on `LayoutView`, anchoring | 5 | 3 | 2 | 1.0 | Makes the engine real; every command drops from ~300 ms to ~1.3 ms (plain) / ~35 ms (claimed) immediately |
| 2 | **Claimed-block seam** - `decorate_block_with_definitions` + `parse_tree_with` + span rebase | 4 | 2 | 2 | 1.0 | 74% of blocks: 35 ms -> ~1.5 ms; small and fully testable on Linux |
| 3 | **kern-shell M0** - Win32 window + GDI painter + input seam | 4 | 3 | 2 | 0.8 | First runnable app; check-only on this host; needs the view's input/paint seams |
| 4 | **kern-view M1 features** - clipboard, mouse selection, IME hooks, indent/list Enter | 3 | 2 | 1 | 1.0 | Cheap and pure, but most need the shell's event source to be exercised |
| 5 | **Viewport-limited layout M2** - exact window + estimates | 3 | 3 | 3 | 0.5 | Cold open/resize win; total_height drift risk; do after 1 |
| 6 | **DirectWrite adapter** - shaped runs, clusters, fallback, goldens | 3 | 4 | 3 | 0.43 | Needs a Windows host for goldens and a paint path first |

### Recommended next 2

1. **kern-view integration.** The engine exists but nothing uses it; every
   command still pays the full rebuild. This is the unit that turns the
   measured 173x into a user-visible one, and it forces the `LayoutView` API
   (hit testing, source lookup, display maps) the shell will paint against.
2. **Claimed-block seam.** The cheapest remaining latency cliff: two small
   kern-core functions, a rebase helper, and the bench line that proves it.
   It should be a small standalone unit (kern-core + kern-layout scope); if
   the integration unit is allowed kern-core too, fold it in and save a
   round-trip.

Runner-up: **kern-shell M0** if the goal is a runnable app rather than the last
typing cliff - it is the next product milestone and the first unit whose
output a person can open, even though on this host it can only be
type-checked. Viewport-limited layout and DirectWrite wait for the view and a
Windows host respectively.
