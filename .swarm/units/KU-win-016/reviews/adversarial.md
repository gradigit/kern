# KU-win-016 - adversarial review

- **Unit**: KU-win-016 - definition seam + view integration (`DefinitionMap::rebase`, `BlockIndex::last_edit`, `LayoutEngine` in `kern-view`)
- **Reviewer**: adversarial subagent (SubQ Savant 1.4 Free)
- **Date**: 2026-12-09
- **Scope**: `windows/crates/kern-core/src/{definitions,cache,decoration,block_index}.rs`, `windows/crates/kern-layout/src/engine.rs`, `windows/crates/kern-layout/tests/incremental.rs`, `windows/crates/kern-view/src/{state,command}.rs`, `windows/crates/kern-view/tests/`, unit brief/plan/build report. Read-only on repo sources; every experiment lives in `.swarm/scratch/KU-win-016/` (a standalone cargo project `defs-fuzz` path-depending on the three crates).
- **Method**: differential fuzzing of `DefinitionMap::rebase` against a fresh build (300 docs x 50 edits, comparing spans/labels/destinations/titles and flagging mismatches the definitions stamp does not catch); command replay through `EditorState` (150 seeds x 400 commands, mixed motions/edits/undo/redo/width, alphabet including `[`, `]`, `:` and newlines, asserting `invariant_violations()`, caret legality and LayoutView-vs-fresh-`Layout` equality after every command); `LayoutEngine::sync_with_definitions` driven by a view-style retained map; targeted probes of the edit envelope, the work counters and the public `LayoutView`/`BlockMap` surface. I also re-ran the claimed gates (`cargo test -p kern-layout -p kern-view`, `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`).
- **Severity scale** (same as the KU-win-015 adversarial review): S1 = crash/wrong layout during ordinary editing; S2 = crash or wrong layout under a legal but narrower sequence; S3 = wrong metadata or latent API contract violation without current layout corruption; S4 = degenerate input only.

**Verdict at the end: fail.**

Harness repros (all deterministic, public APIs only):

```
cd .swarm/scratch/KU-win-016/defs-fuzz
cargo run --offline -q -- repro     # F-AR-001 / F-AR-002
cargo run --offline -q -- mapcase   # F-AR-001, map-level stale span with an unchanged stamp
cargo run --offline -q -- ctor      # F-AR-005, constructor double-rebase
cargo run --offline -q -- counter   # F-AR-003
cargo run --offline -q -- view      # method: 60,000-command differential (passes except the crossing-label class)
cargo run --offline -q -- rebase    # method: 14,271 accepted rebases vs fresh (passes)
```

---

## F-AR-001 - `definitions_stamp` is not a complete guard: a retained definition map can go stale with an unchanged stamp and the engine reuses slots built from the old map

- **Severity**: S2 (wrong layout after a keystroke; requires a multi-line label, then a specific but legal edit)
- **Confidence**: high (reproduced end-to-end through `EditorState`)

**Evidence**

`LayoutEngine` reuses a `BlockSlot` when `(id, content_hash, reveal_key, definitions_stamp)` is unchanged (`engine.rs`, `key_matches`). `definitions_stamp` folds `(block id, content hash)` only over blocks whose own text contains `]:`:

```rust
fn may_contain_definition(text: &str) -> bool { text.contains("]:") }
```

That assumes every block intersecting a definition span contains `]:`. It is false: a link label may span lines (`[a\nup\n]: /two` is a valid definition per `pulldown-cmark`), so the span can start in one block and have its `]:` in another. An edit in the span-start block changes the definition (e.g. removes it) without changing any `]:`-bearing block, so the stamp is unchanged, all slots are reused, and the engine keeps hiding the old range. `LayoutEngine::sync`'s rebase either refuses (and refreshes the map) or is bypassed - the stale slots survive either way because the reuse key only sees the stamp.

**Repro (engine)**

```rust
let mut index = BlockIndex::new("[a\nup\n]: /two\n\nrest text here\n");
let mut engine = LayoutEngine::new(&index, 80.0, MockMetrics::monospace());
index.apply_edit(0..0, "x");            // "[a" no longer starts a definition
let stats = engine.sync(&index, 80.0, Reveal::NONE);
// stats.definitions_changed == false; definitions_stamp is identical before/after
// index.definitions().spans() == []
// engine block 1 ("up\n]: /two\n", 4..15): display_len 0
// fresh Layout block 1:                  display_len 11
```

**Repro (view)**

```rust
let mut state = EditorState::from_text("[a\nup\n]: /two\n\nrest text here\n", 80.0, 200.0);
state.set_caret(Caret::before(0));
state.apply(Command::Insert("x".to_string()));
// state.layout().display() == 0..19, fresh Layout == 0..30
// state.invariant_violations() == []   (the invariant check does not see display text)
```

The view's `note_edit` did refresh its map here (the edit touches the span start), yet the layout is still wrong: the engine's reuse key, not the map, is the stale part. The map-level variant (seed 11 step 4; `cargo run -- mapcase`) shows the other layer: after a one-byte `Enter` edit at offset 8, `rebase` returns true and the retained map is `[49..62, 65..77]` against a fresh `[65..77]`, with the definitions stamp unchanged - the extra stale span hides the block.

**Expected vs actual**

- Expected: after any command, `EditorState::layout()` equals a fresh `Layout` (the unit's own differential contract), and `LayoutEngine`'s docs/report ("the stamp is the complete-map guard") hold.
- Actual: an unchanged stamp with a changed definition set leaves slots and maps stale; the display silently drops a whole block until a stamp-changing edit or a caret move into that block forces a rebuild.

**Fix**

- Make the stamp cover definition *context*, not just `]:`-bearing blocks: fold every block containing `[` as well (a label opener), or fold the first block of every retained span, or key slot reuse on the retained map's per-block span-overlap hash instead of the stamp alone.
- In `note_edit`, invalidate when the edit is in a block that may open a label (`[`) as well as on `]:`.
- Add the repro to `kern-layout/tests/incremental.rs` and to the kern-view randomized corpus (a multi-line label fragment plus the `up` line would have caught it).

---

## F-AR-002 - `has_no_block_claims` misses definition spans that cross into a block without `]:`, so the block is decorated as plain text even when the map is correct

- **Severity**: S2 (wrong layout on opening a legal document; no edit or sequence needed)
- **Confidence**: high (reproduced)

**Evidence**

`block_map` takes the fast path when `has_no_block_claims` is true, which tests `!may_contain_definition(text)` on the block's own text. A definition span that starts in the block but ends (with its `]:`) in a later block is invisible to that test, so the block gets plain `decorate` instead of `decorate_block`, and `block_claims` never hides the intersecting span. This is the same root assumption as F-AR-001, on the decoration side.

**Repro**

```rust
let state = EditorState::from_text("[a\nup\n]: /two\n\nrest text here\n", 80.0, 200.0);
// state.layout().display() == 0..18
// fresh Layout::build == 0..15
// block 0 "[a\n": engine display 3, fresh display 0 (the definition's first line stays visible)
```

`[d#\nup\n]: /two\n` alone reproduces it too (`display 0..4 != 0..0`): block 0 shows `[d#` while a fresh build hides it. The trigger needs a multi-line label whose continuation line starts a block in the block scanner but not in `pulldown-cmark`; here the pre-existing `html_start` quirk that reads a line like `up` as an HTML `<p` open tag provides the split.

**Expected vs actual**

- Expected: the fast path is only taken when `decorate_block` would equal `decorate` - i.e. no definition span intersects the block.
- Actual: it is taken whenever the block lacks `]:`, so definition text is shown as prose.

**Fix**

- Test `has_no_block_claims` against the span list, not the block text: `definitions.spans()` can be searched (they are position-sorted) for any span intersecting the block, exactly as `block_claims` does; the function already has the map available at the call site.
- Or drop the fast path (it only saves the block-claim walk, not the parse) - correctness first.

---

## F-AR-003 - the `definition-rebuilds` work counter cannot prove that no `DefinitionMap` rebuild happened

- **Severity**: S3 (unsupported performance claim; no layout corruption)
- **Confidence**: high (logic reproduced)

**Evidence**

`command-bench.rs` counts a rebuild only when the index cache goes from empty to filled:

```rust
let definitions_before = state.index().cached_definitions().is_some();
... state.apply(...) ...
let definitions_after = state.index().cached_definitions().is_some();
definition_rebuilds += usize::from(!definitions_before && definitions_after);
```

After any command that rebuilt, the cache is filled again, so the *next* rebuild starts from `before == true` and is not counted. In a repeated edit stream where every run rebuilds, the counter is always 0. The report's "Every class reported definition-rebuilds 0: no edit in the measured stream forced a DefinitionMap rebuild" is therefore not established by this counter.

**Repro** (`cargo run -- counter`)

```
cached before true, after true -> counter counts 0
destination before Some("/url"), after None (changed => the map was rebuilt)
doc "x[a]: /url\n\nuse [a]\n"
```

**Expected vs actual**

- Expected: 0 counts no rebuild.
- Actual: a rebuild is counted 0 whenever the cache was already warm - which is the normal state between benchmark runs.

**Fix**

- Count rebuilds from the index's revision/last-edit state instead: e.g. wrap `BlockIndex` (or expose a `definition_builds` counter on it) and increment whenever `definitions()` actually runs `from_index`; compare that counter before/after.
- Or assert the stronger property directly in a test, as `claimed_block_edit_does_not_rebuild_the_definition_map` does (`cached_definitions().is_none()` after the sync), and drop the "0 proves no rebuild" claim from the report.

---

## F-AR-004 - `sync_with_definitions` silently ignores the caller's map when the idle early-out fires, contradicting its documented contract

- **Severity**: S4 (latent API contract gap; no in-repo caller reaches it today)
- **Confidence**: high (code path is unconditional)

**Evidence**

`sync_inner` returns from the O(1) idle early-out before the `external_definitions` branch:

```rust
if width == self.width && reveal == self.last_reveal && index.revision() == self.last_revision
    && text_chars == self.text_chars && text_bytes == self.text_bytes && new_len == self.slots.len()
{ return SyncStats { blocks_reused: new_len, .. }; }
...
} else if let Some(external) = external_definitions {
    self.definitions = external.clone();
}
```

`sync_with_definitions` documents: "When the stamp is unchanged, `definitions` is used as-is and becomes the engine's retained map." A caller that hands in a corrected map without an intervening index edit (the natural way to recover from F-AR-001-style staleness) gets it silently dropped, and later plain syncs start from the old map.

**Expected vs actual**

- Expected: the external map is mirrored (or the early-out is skipped when it differs).
- Actual: the early-out wins; the map is ignored.

**Fix**

Move the external-map mirroring before the early-outs (or include the external map's identity in the early-out condition when it is supplied).

---

## F-AR-005 - `LayoutEngine::new` double-applies `last_edit` when constructed from an index that already has an edit

- **Severity**: S3 (wrong layout at construction for a legal but unusual lifecycle; one-line fix)
- **Confidence**: high (reproduced)

**Evidence**

This unit added `last_revision` and initializes it to `0` in `LayoutEngine::new`, then calls `sync`. The constructor's `definitions` were built from the *current* (post-edit) text, but the first sync sees `index.revision() == last_revision + 1` and takes the plain-sync rebase branch, shifting the already-current spans by the prior edit's delta a second time. The stamp does not change, so nothing rebuilds them afterwards.

**Repro** (`cargo run -- ctor`)

```rust
let mut index = BlockIndex::new("intro\n\n[a]: /url\n\nuse [a]\n");
index.apply_edit(0..0, "X\n\n");
let engine = LayoutEngine::new(&index, 100.0, MockMetrics::monospace());
// index definitions span [10..19]
// block 2 ("[a]: /url"): engine display 8..11, fresh Layout 8..8
// block 3:               engine display 11..17, fresh 8..14
// engine display 0..17 != fresh 0..14
```

`EditorState::new(index, ...)` on the same index shows the same mismatch, since it constructs the engine the same way.

**Expected vs actual**

- Expected: an engine constructed from an index matches a fresh `Layout` for that index.
- Actual: retained definition spans are shifted twice; wrong display ranges and heights from the first command.

**Fix**

Initialize `last_revision: index.revision()` in `LayoutEngine::new` (the retained map is already current), and add a regression test constructing an engine and an `EditorState` from an index with one prior edit.

---

## Notes (not blocking)

- The kern-core randomized rebase test `rebase_keeps_resolution_valid_under_random_edits` only compares labels present in *both* maps (`for (label, kept) in map.iter() { if let Some(expected) = fresh.get(label) ... }`): it never checks `map.len() == fresh.len()`, extra retained labels, or labels missing from the map. That is why the crossing-label staleness was not caught at the seam; the report's "keep label, destination, title and span equal to a fresh build" overstates it.
- `windows/crates/kern-view/tests/common/mod.rs::assert_caret_legal` now reads entries from `block_display_map` (block-relative source offsets) but still compares them against the absolute `caret.offset` without adding `map.block().start`; for blocks after the first the "caret inside widget" assertion is almost always false. `motion_matrix.rs` and `state.rs` fixed this pattern, the helper was missed (test-coverage weakening, not a product bug).
- `decorate_block`/`decorate_block_cached` now call `index.definitions()` before the `block_byte_range`/empty check, so decorating an absent or empty block forces a full definition parse where it previously did no work (output is unchanged).
- `EditorState::block_map` allocates `InlineCache::with_capacity(1)` per call, so `normalize_caret_fresh`, `unit_before` and `unit_after` re-parse their block every time; a retained cache field would be cheaper (no correctness impact).
- `cargo test -p kern-bench` had one load-dependent failure (`json_combines_with_save_and_compare_baseline` in `cli_contract`) while my fuzzers were running; it passes standalone. Pre-existing flake under load, unrelated to this unit's diff.

---

## What held up

- **`DefinitionMap::rebase` arithmetic**: 14,271 accepted rebases over 300 random documents (multi-line definitions, titles, containers, fences, HTML, duplicates) - spans stayed ordered, disjoint and in bounds, and no accepted rebase left the map different from a fresh build while the definitions stamp stayed unchanged (0 holes; the 191 mismatches all came with a stamp change, which the engine rebuilds on). Boundary edits were conservatively refused, and there was no panic or overflow at offset 0, at the document end, or with extreme deltas.
- **View integration on the non-crossing path**: 60,000 commands (150 seeds x 400, including undo/redo, width changes, Enter/Join/Indent/Outdent and multi-byte inserts) with `invariant_violations()` empty and every caret/anchor/head a legal caret after every command; every layout mismatch found (576) was in a document with a multi-line label, and no other divergence class appeared.
- **Undo/redo rebasing**: multi-record undo/redo steps rebase per primitive edit and stayed in fresh-layout agreement in the replay.
- **Public `LayoutView`/`BlockMap` surface**: `block`, `line`, `block_display_map`, `source_range_to_display`, `entry_at_source`, `line_of_source`, `display_text` agreed with the `Layout` oracle in the differential (the coordinate rebasing of block-relative entries is consistent).
- **Gates re-run here**: `cargo test -p kern-layout -p kern-view` green (exit 0), `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets -- -D warnings` clean; the raw `command-bench-final-run*.txt` outputs match the report's table (mixed 111.090 / 112.986 / 96.954 commands/s).

---

## Verdict

**fail**

Rationale: the unit's core contract is that the incremental view is indistinguishable from a full rebuild and that the definitions stamp is the complete guard. F-AR-001 shows that guard is incomplete for multi-line labels: an ordinary keystroke can leave the view hiding a whole block of visible text (reproduced through `EditorState`, with the stamp unchanged and invariants silent). F-AR-002 shows the same assumption makes the decoration fast path wrong statically, F-AR-003 means the benchmark's work proof cannot support the report's "no rebuild" claim, and F-AR-005 gives a wrong layout from the constructor on an edited index (a bug in this unit's new `last_revision` state). The performance objective itself is met and the retained-map/undo machinery held up under 60k differential commands; the failures are in the invalidation guard around the retained map, all inside this unit's file scope (`kern-layout`, `kern-view`, `kern-core`).
