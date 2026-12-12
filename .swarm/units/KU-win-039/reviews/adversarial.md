# KU-win-039 adversarial review

Role: adversarial reviewer (subagent).

Tree: working tree on top of `7e6f56c` (the KU-win-039 changes are uncommitted; `git status`
shows the seven modified files plus `.swarm/units/KU-win-039/`).

Scope reviewed: `windows/crates/kern-core/src/{block_index,definitions,display}.rs`,
`windows/crates/kern-layout/src/{engine,layout,stops}.rs`,
`windows/crates/kern-layout/tests/incremental.rs`,
`.swarm/units/KU-win-039/{brief,plan,build/report}.md`.

Method: read-only review of the diff against `HEAD`, plus out-of-tree probes under
`.swarm/scratch/KU-win-039/`:

- `probe/` - a path-dependency crate on `kern-core`/`kern-layout` with a differential fuzzer:
  after every edit it compares the incremental `BlockIndex` against a fresh parse (kinds,
  leaves, ranges, container stacks, content hashes, `full_parse`), the cached definition map
  against an unguarded `DefinitionMap::from_text`, and the incremental `LayoutEngine` against a
  fresh `Layout` (every block, every line, display length, total height).
- `baseline-mine/` + `baseline-probe/` - the same fuzzer on a `git archive HEAD` snapshot, so
  every failure is classified as pre-existing or introduced by this unit.
- `instrumented/` - a scratch copy of the two crates with `eprintln` probes (window bounds,
  checkpoint resume/stop), used only to confirm mechanisms.
- Re-runs of `layout-bench` and `command-bench` on both trees for the A/B claims.

Severity legend: S1 blocker/data loss · S2 major · S3 moderate · S4 minor/nit.
Confidence is confidence that the described behavior is real, not its urgency.

Fuzzer result summary (800 edits/seed, 40 seeds, identical edit streams on both binaries):
regressions on the unit tree only - seeds `0xa`, `0x19`, `0x21`, `0x28`; pre-existing failures
on the `HEAD` baseline too - seeds `0x7`, `0xb`, `0xd`, `0x11`, `0x25` (not counted against
this unit).

## Findings

### F-AR-001 - The fast path can leave a block's source/char range stale after an edit whose block kept its content hash
- **Severity**: S2
- **Confidence**: High (minimal repro, verified on both trees)
- **Evidence**:
  - `engine.rs` fast path: `window_start = first_changed`, where `first_changed` is the first
    position whose **content hash** changed; the shift pass only touches `position >=
    after_start`, and `after_start` is the first index of the hash-equal suffix (it is
    `new_len` when the last block changed). A block with an unchanged hash but a moved
    range falls in neither set and is never visited.
  - The `lo` binary search that is supposed to bound the shifted region runs **after** the
    shift pass has already rewritten `slot.char_range = block.range` for the suffix, so the
    predicate `slot.char_range.start + char_delta == block.range.start` is false for exactly
    the suffix it searches for; it also only expands `lo - 1`.
- **Repro** (public API, 20-char document, caret-free):
  ```rust
  let mut index = BlockIndex::new("\n\n```\n```\n```t\n```\ne");
  let mut engine = LayoutEngine::new(&index, 1000.0, MockMetrics::monospace());
  index.apply_edit(2..2, "\n```\n");
  engine.sync(&index, 1000.0, Reveal::NONE);
  let oracle = Layout::build(&index, 1000.0);
  // engine block 0 source: 2..10   oracle block 0 source: 3..11
  ```
  Saved as `.swarm/scratch/KU-win-039/repro-stale-range.txt`; `replay` diverges on the unit
  tree and reports "no divergence" on the `HEAD` baseline. The same mechanism fails fuzz seeds
  `0xa` (step 34), `0x19` (step 85) and `0x28` (step 126).
- **Expected**: after the sync, `LayoutView::block(0).source` (and every line's source range,
  `block_source_range`, `line_at_source`, `display_at_source`, hit testing) equals a fresh
  `Layout`'s.
- **Actual**: the slot keeps the pre-edit range; the block is reported one to two chars off
  (and a stale `reveal_key`, because the key is block-local to the stale range).
- **Fix**: the window must include every position whose `char_range` differs from the index's
  range (and always the block containing the edit), not just hash-changed blocks. Cheapest:
  compute the shifted suffix before mutating the slots, or derive `window_start` from the
  first `slot.char_range != block.range` mismatch rather than from hashes.

### F-AR-002 - A definitions-stamp change does not invalidate blocks outside the fast-path window
- **Severity**: S2
- **Confidence**: High (repro + fuzz seed)
- **Evidence**:
  - The fast path only evaluates `key_matches` for `position in window_start..window_end`;
    `definitions_stamp` is part of that key, but blocks outside the window keep their old
    stamp and their old display map. The module contract says a slot is reused only when the
    definitions stamp is unchanged.
  - The existing `definition_changes_invalidate_every_slot` test still passes only by
    accident: its `+2`-char edit makes the broken `lo` search expand the window to the whole
    document (F-AR-003), so every slot is rebuilt.
- **Repro** (same-length edit, `char_delta == byte_delta == 0`, so the window really is narrow):
  ```rust
  let mut index = BlockIndex::new("[foo]: /url\n\nplain text\n\nsee [foo] here\n\nmore\n");
  let mut engine = LayoutEngine::new(&index, 200.0, MockMetrics::monospace());
  index.apply_edit(0..6, "[boo]:");          // rename the label, same length
  let stats = engine.sync(&index, 200.0, Reveal::NONE);
  // stats: blocks_rebuilt 1, blocks_reused 3, definitions_changed true
  // engine block 2 display 11..24, fresh Layout block 2 display 11..26
  ```
  Fuzz seed `0x21` shows the same with a line-count divergence: after an edit that removes a
  definition, block 14 (text `> - text\n heading\n[a]: /u\n`) keeps the inline parse that
  resolved `[a]` as a link (5 lines) while a fresh layout renders it literally (6 lines,
  `display 0..2113 != 0..2111`). The engine's retained map is current, but the slot's map is
  not.
- **Expected**: after any sync, the engine's view equals a fresh layout; a slot whose
  decoration was built against a different definitions map must be rebuilt.
- **Actual**: only window blocks are rebuilt; reference uses elsewhere keep stale
  link/literal decoration until a later sync happens to touch them (the next sync does repair
  them, so it is a one-frame wrong render, not permanent corruption).
- **Fix**: when the reconciled `definitions_stamp` differs from the previous one, process
  every block (or skip the fast path entirely). Reusing blocks whose `definition_overlap` is
  the empty hash and which contain no `[` would be a sound refinement.

### F-AR-003 - The "changed-window restriction" does not actually bound the shifted suffix
- **Severity**: S3
- **Confidence**: High for the mechanism; measured in the definition scenario
- **Evidence**:
  - `engine.rs`: the shift pass (which sets `slot.char_range = block.range` for
    `position >= after_start`) runs before the `lo` binary search; the search predicate can
    then no longer recognize the shifted suffix. When no earlier block happens to satisfy it,
    `lo == new_len` and `expand(new_len - 1)` forces `window_end = new_len`.
  - Instrumented run on the definition edit of the existing test: `identity true`,
    `after_start 1`, and the sync rebuilt all 4 blocks - only possible with
    `window_end == 4`, i.e. the window covered the document.
  - The report's O2 text ("an identity fast path updates only the changed window") and the
    0.35 ms one-block A/B describe a restriction that, for the common single-keystroke edit,
    does not restrict the tail: the per-block scan is still O(n) (it is cheap, which is why
    the 19x win is real regardless).
- **Adjacent latent issue**: `self.last_reveal = reveal` is executed before the caret
  expansion reads `self.last_reveal.caret`, so the "blocks containing either caret" expansion
  is the new caret twice. `self.revealed` currently compensates for blocks that had a key at
  the previous sync, so I could not make it diverge - but the safety margin the comment
  describes is not there.
- **Fix**: compute the shifted-suffix bound from the pre-shift ranges (save `after_start`
  before the pass, or do the search first), and capture `old_reveal` before overwriting
  `self.last_reveal`.

### F-AR-004 - Memory accounting misses the boxed widget payload
- **Severity**: S4
- **Confidence**: High
- **Evidence**: `DisplayMap::memory_stats` counts
  `entries.capacity() * size_of::<DisplayEntry>()`, i.e. the `Box` pointer of
  `DisplayKind::Widget` but not the `WidgetKind` heap allocation behind it.
  `EngineMemory::total()` also omits `inline_cache_entries` and `definition_spans` (they are
  documented as counts, but the definition map's own storage is not accounted either).
- **Repro**: `memory_stats()` on a document with an image/HTML widget: the entry bytes are
  counted, the `WidgetKind` strings are not.
- **Expected**: the diagnostic reports what is retained.
- **Actual**: an undercount of roughly one `WidgetKind` per widget entry (rare on the
  fixture, so the headline 87.1 -> 43.6 MB delta is still directionally right).
- **Fix**: walk the entries and add `size_of::<WidgetKind>()` plus the three strings'
  capacities for widget entries (or document the omission).

## What held up

- **Checkpoint-resumed block reparse.** ~150,000 edits over 100 seeds on mixed structural
  documents (lists, quotes, fences, tables, HTML, setext, CRLF, tabs, multi-line reference
  definitions, unicode) and ~48,000 edits over 40 seeds on tight, blank-line-free documents
  (where a checkpoint stop is the only convergence rule; instrumentation confirmed both
  `resume from checkpoint` and `stopped at a checkpoint` fire). After every edit the index
  matched a fresh parse on kinds, leaves, ranges, container stacks, content hashes and
  `full_parse`; no panic on empty documents, edits at 0/end, or edits spanning blocks. I
  enumerated the scanner's parse-affecting fields against `ResumeState` (state, open builder
  kind/leaf/containers/convergeable/extents, paragraph scratch, pending blank) and found no
  missing field; `line_start_leaf`/`containers_changed`/`current_line_start` are reset at the
  top of `process`, and `line_back` is only ever used for a checkpoint that is about to be
  replaced when it could go stale.
- **Definition-marker guard.** Sound as far as I could attack it: `]:` must be contiguous on
  one line (pulldown rejects `[foo]\n: /url`, verified), every line belongs to a block, and
  the cached flag is rebuilt with the block (id reuse in the splice copies only ids). The
  fuzzer compared the guarded map against `DefinitionMap::from_text` after every edit - no
  mismatch.
- **Widget boxing.** Pure payload indirection: consumers either match `Widget { .. }` or
  receive `&Box<WidgetKind>` where deref coercion applies. `Box<T>` keeps the derived
  equality semantics. The only gap is the memory accounting (F-AR-004).
- **A/B honesty.** Re-measured on this machine: `layout-bench` one-block sync 3.6 ms
  (baseline) -> 0.32 ms, ~11x, matching the report's 6.8 -> 0.35 ms claim in direction and
  magnitude; `command-bench` mixed 146 cmd/s (baseline) -> 1586 cmd/s, 10.9x, against the
  report's 102.3 -> 1137 (11.1x). The 2x-over-124-cmd/s acceptance bar is met by a wide
  margin. `sync-16-block` is noise-level unchanged (median ~26 ms new vs ~28 ms baseline over
  3 runs), so the report's "unchanged" is fair. I did not independently re-measure RSS; the
  entry-size reduction is structurally sound but the 112.2 MB figure rests on the builder's
  counting allocator.
- **No weakened tests.** The 30 added lines in `incremental.rs` are a new memory-accounting
  test; existing assertions are untouched (the suite passes, including
  `definition_changes_invalidate_every_slot`, which passes for the accidental reason in
  F-AR-002).
- **Committed suites.** `cargo test -p kern-core -p kern-layout --no-fail-fast` on this host:
  every test binary green (0 failed, 2 pre-existing ignored), matching the report's gate
  claim.

## Verdict

**fail**

Two S2 correctness regressions in the new fast path (F-AR-001 stale block ranges, F-AR-002
stale definition-dependent decoration), both reproducible with the public API on a handful
of characters and both absent on the `HEAD` baseline. The checkpoint optimization itself
(F-AR-003's area aside) held up under heavy differential fuzzing, the A/B claims reproduce,
and no test was weakened - the fixes for both findings are local to the window computation
and the definitions-stamp handling, after which this should be a pass.
