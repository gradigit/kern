# KU-win-015 - adversarial review

- **Unit**: KU-win-015 - incremental layout M1 (block-slot reuse, exact height summary, viewport anchoring)
- **Reviewer**: adversarial subagent (SubQ Savant 1.4 Free)
- **Date**: 2026-12-09
- **Scope**: `windows/crates/kern-layout/src/{engine,layout,summary,metrics,hit}.rs`, `tests/incremental.rs`, unit brief/plan/build report. Read-only on repo sources; every experiment lives in `.swarm/scratch/KU-win-015/harness` (a standalone cargo project path-depending on `kern-core`/`kern-layout`).
- **Method**: differential fuzzing against a fresh `Layout` (400 seeds x 25 steps, monospace/proportional, widths `0, NaN, +inf, -8 ... 1000`, line heights `20, 18.4, 13.7, 0, 1.5`, random in-range caret reveal), targeted searches for reuse-key holes, byte-range derivation, definition-span/block intersections, plus edge probes (empty document, width/metric extremes, anchors, out-of-range carets).
- **Severity scale** used here: S1 = crash/wrong layout during ordinary editing; S2 = crash or wrong layout under a legal but narrower sequence; S3 = wrong metadata or latent API contract violation without current layout corruption; S4 = degenerate input only.

**Verdict at the end: fail.**

Harness repro tests referenced below:

```
cd .swarm/scratch/KU-win-015/harness
cargo test --offline --test minimal minimal_panic -- --nocapture
cargo test --offline --test delta two_edits_second_changes_bytes_not_chars -- --nocapture
cargo test --offline --test stale_reuse wrong_derived_range_causes_stale_reuse -- --nocapture
cargo test --offline --test stale_map retained_display_map_after_move -- --nocapture
cargo test --offline --test defs_grow -- --nocapture
cargo test --offline --test shared_stale case_one -- --nocapture
cargo test --offline --test caret_past_end -- --nocapture
cargo test --offline --test edges nan_negative_and_infinite_line_heights -- --nocapture
cargo test --offline --test fuzz            # method: differential fuzz (passes on the default path)
```

---

## F-AR-001 - Byte-range delta derivation can produce an inverted/ wrong source range: panic in `sync` or stale reuse

- **Severity**: S2 (crash on a legal API sequence; silent stale layout in variants)
- **Confidence**: high (reproduced end-to-end)

**Evidence**

`LayoutEngine::sync` derives each block's byte range from the previous slot instead of the rope:

```rust
let use_deltas = char_delta != 0 || byte_delta == 0;
...
Some(slot) if use_deltas && slot.char_range == block.range => slot.source.clone(),
Some(slot) if use_deltas
    && slot.char_range.start as isize + char_delta == block.range.start as isize
    && slot.char_range.end as isize + char_delta == block.range.end as isize =>
{
    ((slot.source.start as isize + byte_delta) as usize)
        ..((slot.source.end as isize + byte_delta) as usize)
}
```

The rules assume a slot matched by id is either *before* the edit (char range unchanged) or *after* it (char range shifted by the whole document delta). Neither implication holds:

1. **Id matching is not survival.** `BlockIndex::apply_edit` recycles old ids for the reparsed region when the block count and public kinds line up, so a slot can be paired with a *different* block whose range coincidentally satisfies a rule.
2. **A straddling edit keeps the char range.** An edit that starts inside a block and ends past its end can leave the block's char range identical while its bytes changed.
3. **Multiple edits between syncs.** The guard only looks at the *net* deltas; with two edits, a block between them is shifted by the first edit only, but the second rule can match the net shift when the later edit has zero char delta (e.g. a multibyte replacement) and apply the wrong byte shift.
4. **Underflow.** `(slot.source.start as isize + byte_delta) as usize` wraps when the byte delta is negative and larger than the start, producing `usize::MAX..n`.

**Repro A - panic with a one-char document (minimal)**

```rust
let mut index = BlockIndex::new("🙂");
let mut engine = LayoutEngine::new(&index, 60.0, MockMetrics::monospace());
index.apply_edit(0..1, "\nΣ");
engine.sync(&index, 60.0, Reveal::NONE); // panics
```

Panic: `display.rs:259: source must be the block slice for 18446744073709551615..3: left 2 right 0` (the derived range wrapped to `usize::MAX..3`).

**Repro B - panic with two edits** (`tests/delta.rs::two_edits_second_changes_bytes_not_chars`): `"first\n\nmiddle\n\nlast\n"`, then `0..0 -> "Σ"` and one ASCII char in the last block `-> "Σ"`, then `sync` panics in `DisplayMap::from_pieces` because the last block's derived byte length is off by the masked byte delta.

**Repro C - silent stale reuse** (`tests/stale_reuse.rs`): `"aaa\n\n# one\n\n## two\n\n### three\n"`, edit `0..0 -> "Σ"`, replace one char of the last heading by `"Σ"`, caret at the second heading's true byte start, `sync`. Engine heading source is `8..14` while the index says `7..13`; the caret falls outside the derived range, the reveal key stays `None`, the slot is reused and the view's display is `0..19` against the oracle's `0..21` (the heading markers stay hidden).

**Expected vs actual**

- Expected: `LayoutView` always equals a fresh `Layout`; `sync` never panics on legal `apply_edit` sequences.
- Actual: `sync` panics (`from_pieces` assertion, including an inverted `usize::MAX..3` range), or silently keeps a wrong absolute source range that can flip the reveal key and serve a stale decoration.

**Fix**

- Only trust the delta rules for slots that provably survived: require `slot.content_hash == block.content_hash` (fixes A/B/C) and use checked arithmetic, falling back to the rope on underflow/overflow.
- For multiple edits, net deltas are not enough: track a revision/edit count on `BlockIndex` (or in the engine via an edit log) and use the rope unless exactly one edit happened since the last sync; a block between two edits is shifted by only one of them.
- Alternatively drop the optimization (always `index.block_byte_range(position)`), which the report's own numbers show is affordable relative to the 20x gate.
- A debug assert that the derived length equals `block_byte_range(position).len()` would have caught every case above in tests.

---

## F-AR-002 - Reveal key is the absolute caret, but decoration depends on the caret's position inside the block

- **Severity**: S2 (wrong layout after a block moves under a stationary caret; AC-2 "reveal changes" and "viewport anchoring" both touch this)
- **Confidence**: high (reproduced end-to-end)

**Evidence**

`reveal_key` stores the absolute caret when it lies in the block's closed byte range:

```rust
fn reveal_key(source: &Range<usize>, reveal: Reveal) -> Option<usize> {
    reveal.caret.filter(|&caret| source.start <= caret && caret <= source.end)
}
```

Decoration depends on the caret's *local* position inside the block (inline node ranges are block-local, and `decorate_block` compares the caret against them, plus the caret's document line for block markers). When a block moves (an edit above it) and the caret stays at the same absolute offset, the caret can remain inside the closed range while landing on a different local offset - the slot is reused with a map built for the old local reveal.

**Repro** (`tests/shared_stale.rs::case_one`)

```rust
let mut index = BlockIndex::new("| a |\na1. > 1. a\nb> | a |\n> \n");
let mut engine = LayoutEngine::new(&index, 30.0, MockMetrics::monospace());
engine.sync(&index, 30.0, Reveal::caret(27));
index.apply_edit(5..11, "1.  ");
engine.sync(&index, 30.0, Reveal::caret(27));
// engine block 1: display 24..27 (reused map), fresh Layout: 24..25
```

Block 1 moved `26..29 -> 24..27`; caret 27 is at local 1 before and local 3 (block end) after, so the fresh decoration differs, but the key is `Some(27)` in both syncs.

**Expected vs actual**

- Expected: a sync with a given caret yields the same decoration as `Layout::build_with_metrics_and_reveal` with that caret.
- Actual: `LayoutView::display()` is `0..27` against the oracle's `0..25`; the reused slot keeps a 3-unit line where the fresh layout has 1 unit.

**Fix**

Key on what decoration actually consumes: the block-relative caret (`caret - source.start`, e.g. `Option<usize>` local offset), not the absolute offset. Equivalently include `source.start` in the key so any move invalidates. A local key is strictly better: it keeps reuse across moves while staying sound.

---

## F-AR-003 - Public `block_display_map` serves a stale `DisplayMap` after a block moves

- **Severity**: S3 (public API contract violation / wrong metadata; the engine's own layout does not currently consume the stale absolute ranges)
- **Confidence**: high (reproduced)

**Evidence**

`BlockSlot.map` is built with absolute source ranges and is reused as-is when the block moves; `slot.source` is updated but the map's `block()` and entries are not:

```rust
// Keep the absolute ranges and reveal key current even when the
// slot was reused: they are cheap metadata, not layout.
slot.source = source;
...
pub fn block_display_map(&self, block: usize) -> Option<&DisplayMap> { ... }
```

`DisplayMap`'s contract is that source offsets are absolute document bytes, so a consumer of the accessor maps against a document that no longer exists. The engine module docs claim slots store "source offsets from the block start", which is not true of the retained map.

**Repro** (`tests/stale_map.rs::retained_display_map_after_move`)

```rust
let doc = "first paragraph\n\nsecond paragraph\n\nthird paragraph\n";
let mut index = BlockIndex::new(doc);
let mut engine = LayoutEngine::new(&index, 200.0, MockMetrics::monospace());
index.apply_edit(0..0, "inserted line\n\n");
engine.sync(&index, 200.0, Reveal::NONE);
// block 1: engine map.block() == 0..16, oracle display_map(1).block() == 15..31
```

`source_to_display` on that map returns block-0 answers for block-1 offsets.

**Expected vs actual**

- Expected: `block_display_map(block)` is the display map of the current block, at display base 0 (as documented).
- Actual: after any edit above a block, its map describes the old position.

**Fix**

Store maps position-independently: build `DisplayMap::from_pieces` with a block-relative source base (`0..block_len`, pieces shifted by `-block_start`) and have the accessor rebase to `slot.source.start`; or rebuild/rebase the map when `slot.source` changes on reuse. At minimum, do not expose a map whose coordinate system is stale - document the limitation if rebasing is deferred, but a view integration that uses this accessor for caret mapping would be silently wrong.

---

## F-AR-004 - Retained `DefinitionMap` stays stale when the document grows from zero blocks

- **Severity**: S2 (ordinary flow: a new empty document, type a definition, then a reference; wrong layout persists until a definition-bearing block changes)
- **Confidence**: high (reproduced)

**Evidence**

```rust
stats.definitions_changed = old_len > 0 && definitions_stamp != self.definitions_stamp;
if stats.definitions_changed {
    self.definitions = index.definitions().clone();
}
```

The `old_len > 0` guard is meant to skip the initial sync, but it also skips every sync where the previous document was empty. Blocks that take the fast path (`has_no_block_claims` -> `parse_inline_tree_with(index, position, &self.definitions)`) then resolve references against the stale (empty) map. The stamp changes on regrow, but the guard discards it.

**Repro** (`tests/defs_grow.rs`)

```rust
let mut index = BlockIndex::new("");
let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
index.apply_edit(0..0, "[a]: /url\n\nsee [a] here\n");
engine.sync(&index, 80.0, Reveal::NONE);
// engine: 3 lines, oracle Layout: 2 lines (the [a] link resolves and hides its brackets)
```

The intermediate `"aaaa bbbb\n" -> empty -> regrow` sequence in `tests/probe.rs` shows the same.

**Expected vs actual**

- Expected: after the sync the engine equals a fresh `Layout`.
- Actual: `[a]` is laid out as unresolved reference text; line count 3 vs 2.

**Fix**

Drop the `old_len > 0` guard (or seed `definitions_stamp` in `new()` and compare unconditionally). On the very first sync the map is already current, so the only cost is a redundant clone when the stamp differs.

---

## F-AR-005 - Out-of-range caret: `Layout` clamps it for block-marker reveal, the engine's key does not

- **Severity**: S3 (requires `Reveal::caret` past the document end, but the API accepts any `usize` and `Layout` handles it)
- **Confidence**: high (reproduced)

**Evidence**

`decorate_block` computes `caret_line` from the clamped caret (`byte_to_char` clamps to the document), so line-scoped block markers on the last line are revealed. `reveal_key` compares the raw caret with the block range, so no block is keyed and nothing is rebuilt.

**Repro** (`tests/caret_past_end.rs`)

```rust
let index = BlockIndex::new("# heading"); // no trailing newline
let mut engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
engine.sync(&index, 100.0, Reveal::caret(usize::MAX));
// engine display 0..8 (heading hashes hidden), Layout display 0..9 (revealed)
```

Found by the fuzzer at seed 12 step 22 (caret `usize::MAX`).

**Expected vs actual**

- Expected: the view equals `Layout` for any `Reveal` value.
- Actual: last-line block markers stay hidden.

**Fix**

Compute the reveal key against the clamped caret while still passing the raw caret to decoration:

```rust
let clamped = reveal.caret.map(|c| c.min(text_bytes));
let key = clamped.filter(|&c| source.start <= c && c <= source.end).map(|_| reveal.caret.unwrap());
```

so a block containing the clamp point is keyed by the raw caret (preserving the inline-node behavior, which uses the raw caret) and everything else stays `None`.

---

## F-AR-006 - Infinite line height: `total_height` is `inf` in the engine and `NaN` in `Layout`

- **Severity**: S4 (degenerate metrics only)
- **Confidence**: high (reproduced)

**Evidence**

`Layout` re-derives each line's height as the `f32` difference of consecutive tops; with `line_height = inf` every difference after the first is `inf - inf = NaN`, and its summary over those heights totals `NaN`. The engine keeps the original heights and sums exactly, giving `inf`.

**Repro** (`tests/edges.rs::nan_negative_and_infinite_line_heights`): `MockMetrics::monospace().with_line_height(f32::INFINITY)` on `"one\n\ntwo *em*\n\nthree\n"`: engine total `inf`, `Layout` total `NaN`. `-20.0` agrees; `NaN` line height makes equality itself meaningless.

**Expected vs actual**

- Expected: one numeric model, equal totals.
- Actual: the two implementations disagree for non-finite metrics.

**Fix**

Declare non-finite metrics out of contract (debug assert) or share the engine's numeric model in `Layout` (`line.height` from the original metric, tops from the exact prefix) instead of differencing tops.

---

## What held up

- **Differential equality on the default path**: 400 seeds x 25 steps with one edit per sync, random in-range caret or `Reveal::NONE`, widths from `{0, NaN, +inf, -8, 8, 13.5, 24, 40, 60, 97, 300, 1000}`, line heights from `{20, 18.4, 13.7, 0, 1.5}`, monospace and proportional metrics: after every sync the view matched a fresh `Layout` on block count, every `BlockLayout`, every `LineBox`, display range, total height, `y_for_line` for every line, `line_at_y`/`block_at_y` at every line top and at `-1, 0, total, NaN, +-inf`, and viewports at the top, middle and bottom for heights `{0, 1, 20, total/3, 1e9, NaN}`.
- **Height summary**: fractional and zero line heights round-trip (`total_height == y_for_line(count)`, y tiling, `line_at_y(y_for_line(k)) == k` for positive heights) and the block-level Fenwick against the document-wide sequential prefix stayed equal in 18 stress configurations (up to 2000 blocks, line heights `18.4, 13.7, 0.1, 0.3, 1.1, 7.9`). The claimed single-rounding numeric model held on everything tested; I could not construct an `f64` association divergence visible after `f32` rounding.
- **Extremes**: empty document (all view queries, `viewport`, anchors), widths `0`, `NaN`, `+-inf`, negative, negative line height, anchors at `usize::MAX`/past the end, anchor on a removed block, NaN anchor offset - no panics and agreement where comparable.
- **Reuse honesty**: a move-only sync reuses every slot, bumps no generation and records zero `CountingMetrics` calls - the claimed "reused slots are not measured" property holds.
- **Definitions stamp**: the incremental stamp equalled the from-scratch stamp after every one of 300 random edits.
- **`]:` marker heuristic**: over 20k random documents containing definitions (multi-line, titles, containers, indented continuations), no definition span intersected a block whose text lacks `]:` - the fast-path definition guard and the stamp's conservativeness held in that search.
- **Reveal at shared boundaries**: the closed-interval over-invalidation at shared block boundaries behaves as documented (both neighbours rebuild); no under-invalidation found for in-range carets.

---

## Verdict

**fail**

Rationale: the unit's core contract is that the incremental engine is indistinguishable from a full rebuild. I reproduced a panic in `sync` on a legal one-edit sequence (F-AR-001), silent stale reuse after a block move under a stationary caret (F-AR-002), and a stale retained definition map on the ordinary "new document, type a definition and a reference" flow (F-AR-004). F-AR-003 and F-AR-005 are additional contract violations, and F-AR-006 is degenerate-input only.

The mainline path - one edit per sync, in-range caret - is solid: 400 differential seeds, the exact height model with fractional/zero heights, extremes and anchor behavior all held up, and the reuse counters are honest. Each finding above has a concrete, small fix direction; none requires redesigning the block-slot approach.
