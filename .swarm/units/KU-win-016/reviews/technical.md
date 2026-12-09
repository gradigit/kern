# KU-win-016 (definition seam + view integration) - technical review

Reviewer: technical subagent. Scope: `windows/crates/kern-core` (definitions,
cache, decoration, block_index, lib), `windows/crates/kern-layout` (engine),
`windows/crates/kern-view` (state, command, lib, command-bench and the touched
tests), plus the unit brief/plan/build report and the KU-win-015 review.
Read-only; every repro lives under
`.swarm/scratch/KU-win-016/tech-review/` (a sibling probe directory in the same
scratch tree is used by another agent and was left untouched).

Method: read every in-scope file and the diff against `ef0a47e`; cross-checked
the retained-map lifecycle against `BlockIndex`, `DefinitionMap` and
`InlineCache`; ran the gates; re-ran `command-bench` and `layout-bench`; and
wrote independent probes for the keystroke cost breakdown, the
definition-rebuild counter and the definition-edit rebuild cost.

Severity scale: **High** = silent wrong layout in a reachable state,
**Medium** = wrong API contract / missing capability the next unit needs,
**Low** = evidence, structure or micro-perf.

## Verdict

**Approved with minor findings.** All five ACs hold and I found no correctness
bug: the seam is threaded cleanly, `rebase` is conservative in the right
direction, the view retains the map with a sound invalidation protocol, and the
differential oracle in `kern-view` now runs after every command. The
thirteen findings below are all Low: one evidence flaw in the benchmark's
definition-rebuild counter, one redundant/hazardous API parameter, three
documentation inaccuracies, and several test-strength or measurement gaps.

## Findings

### F-TR-001 - The command-bench definition-rebuild probe goes blind after the first rebuild

- **Severity:** Low
- **Confidence:** High (demonstrated)
- **Evidence:** `windows/crates/kern-view/src/bin/command-bench.rs:47-55`;
  `.swarm/units/KU-win-016/build/report.md:184-185`; every class in
  `.swarm/scratch/KU-win-016/command-bench-final-run*.txt` prints
  `definition-rebuilds 0`.
- **Expected:** the probe reports a `DefinitionMap` rebuild whenever an edit
  forces `DefinitionMap::from_index`.
- **Actual:** it only counts the transition empty -> full
  (`!definitions_before && definitions_after`). After any command that
  rebuilt, the `OnceLock` is full; the next edit empties it and a rebuild
  refills it, so the transition is `true -> true` and counted as 0. Probe: an
  insert inside a definition span leaves `cached_definitions()` `Some`, and the
  following insert elsewhere is also counted 0. In the insert/backspace/undo
  classes every run after the first starts warm, so a systematic rebuild would
  still print 0.
- **Fix:** for runs where `index.revision()` changed, count
  `definitions_after` alone (an edit always clears the cache, so `Some` after
  an edit means a rebuild happened in that run); or add a rebuild counter to
  `BlockIndex` and report it. The throughput numbers themselves are unaffected.

### F-TR-002 - The span parameter duplicates `DefinitionMap::spans()` with nothing tying them together

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/src/decoration.rs:357-380` and
  `:493-509` (`block_claims` binary-searches `definition_spans` assuming sorted
  spans in the map's coordinates); callers
  `windows/crates/kern-layout/src/engine.rs:1156-1163`,
  `windows/crates/kern-view/src/state.rs:693-700`, and the test at
  `windows/crates/kern-core/src/decoration.rs:1831-1838`.
- **Expected:** the map and its span list cannot disagree. (AC-2 explicitly
  asks for "a caller-supplied definition map and span list", so the parameter
  itself is legitimate.)
- **Actual:** every caller passes exactly `definitions.spans()`. A caller that
  rebases the map but forgets the list (or keeps a stale `Vec`) silently hides
  the wrong ranges - `block_claims` trusts the list, and there is no assert on
  sortedness, bounds, or agreement with the map.
- **Fix:** add `debug_assert_eq!(definition_spans, definitions.spans())` where
  the caller intends the map's list, or always assert sorted/in-bounds spans.
  If the intent was to pass `&[]` for blocks without a `]:` marker (the
  KU-win-015 proposal), do that inside `LayoutEngine::block_map` and document
  the soundness assumption. A small `Definitions<'_>` wrapper holding both
  would make the pairing impossible to get wrong.

### F-TR-003 - `rebase` docs overstate identity exactness; the test helper's epoch guard is weaker than its comment

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/src/definitions.rs:300-314` (claims
  "fingerprint, identity and the shifted spans are exact"; the exception list
  names only `block_index`/`block_id`), `:370-394` (epoch hashes the owning
  block's id **and content hash**), `:593-628` (`assert_matches_fresh` asserts
  epoch equality whenever `block_id` matches, and identity whenever block ids
  are stable).
- **Expected:** the doc lists every field that can differ from a fresh build
  after a rebase, and the helper only asserts epochs when they provably match.
- **Actual:** an accepted edit inside the owning block but outside the span
  keeps `block_id` and the old epoch/identity, while a fresh build derives a
  new epoch from the new block hash. `identity` is preserved as-is, not
  recomputed - "exact" reads as "equals a fresh build". The helper's guard is
  `block_id` only, so such a case would fail its epoch assertion even though
  the comment says epochs match "when the owning block is unchanged".
- **Fix:** document that epochs and `identity` keep their build-time values
  (they are safe as cache keys only because resolution is unchanged and the
  engine's stamp rebuilds whenever the owning block changes), and make the
  helper skip the epoch assertion when the owning block's content changed (or
  drop it).

### F-TR-004 - The multi-edit fallback (`revision` gap > 1) has no test

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:797-812` (rebase only
  when `revision == last_revision + 1`, otherwise a full map rebuild);
  `windows/crates/kern-layout/tests/incremental.rs:212-261` applies exactly
  one `random_edit` per sync; `report.md:230-236` (limitation 1);
  `layout-bench` `sync-16-block` (35.1 ms in my run) is the only thing that
  exercises it.
- **Expected:** the conservative fallback is covered by the differential.
- **Actual:** only a benchmark runs it; a regression there would surface as a
  timing change, not a failure.
- **Fix:** in the differential, sometimes apply 2-3 edits between syncs, and
  add one branch that calls `sync_with_definitions` after a multi-edit with a
  rebased map.

### F-TR-005 - The O(1) early-out is weaker than its comment about unrelated documents

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:626-646` (comment at
  `:628-629`: "Text sizes keep a swapped-in unrelated document on the
  best-effort full path"), `:43-47` (lineage contract).
- **Expected:** a swapped-in unrelated document never silently reuses slots.
- **Actual:** the early-out returns when width, reveal, `index.revision()` (0
  for any fresh index), text char/byte sizes and block count match. Two
  different documents of equal size and block count at revision 0 silently
  return the old layout. The comment's claim is false exactly when sizes
  coincide.
- **Fix:** correct the comment (the precondition is documented and the view
  owns its index, so this is a doc fix), or add a document lineage token
  (initial text hash) to the early-out.

### F-TR-006 - `EditorState::new` forces the definition parse the engine just learned to skip

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-view/src/state.rs:128`
  (`index.definitions().clone()` unconditionally) vs
  `windows/crates/kern-layout/src/engine.rs:464-470` (the stamp==FNV_OFFSET
  fast path added in this unit).
- **Expected:** opening a document with no `]:` marker costs no definition
  parse.
- **Actual:** the view fills the `OnceLock` before the engine is built, so the
  engine's fast path can never trigger for the view and a marker-free 3.8 MB
  document still pays the full-document pulldown parse at open.
- **Fix:** build the engine first, then
  `let definitions = index.cached_definitions().cloned().unwrap_or_default();`
  - an empty map is provably correct when no block holds `]:`.

### F-TR-007 - `command-bench` module doc still says there is no incremental layout

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-view/src/bin/command-bench.rs:7-11`
  ("the whole document is laid out again in M0 - there is no incremental
  layout yet").
- **Expected:** the doc describes the `LayoutEngine`-based view it measures.
- **Actual:** stale M0 text in a file this unit modified.
- **Fix:** update the paragraph.

### F-TR-008 - `kern-view` lib docs: the "no layout work" claim misses `SetWidth`

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-view/src/lib.rs:21-25` vs
  `windows/crates/kern-view/src/state.rs:441-444` (`SetWidth` sets
  `layout_dirty` and rewraps every block).
- **Expected:** the reveal section mentions width changes as layout work.
- **Actual:** "A command that does not change the caret offset or the document
  does no layout work" - `SetWidth` changes neither and does the most layout
  work of any command.
- **Fix:** add the width to the sentence (the `state.rs` module doc has the
  same omission in its parenthetical).

### F-TR-009 - The claimed-block work proof only asserts "at least one block rebuilt"

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/tests/incremental.rs:484`
  (`assert!(stats.blocks_rebuilt >= 1)`) and `:489`
  (`assert!(measured.chars > 0)`).
- **Expected:** a counter that proves only the edited block was measured - the
  KU-win-015 work-proof pattern (bounded by the block's chars, far below a
  full build).
- **Actual:** both assertions pass even if every block were rebuilt.
- **Fix:** `assert_eq!(stats.blocks_rebuilt, 1)`,
  `assert_eq!(stats.blocks_reused, count - 1)`, and bound `measured.chars` by
  the edited block's byte length.

### F-TR-010 - New intra-doc links warn under `cargo doc`

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/src/decoration.rs:353`
  (``[`DefinitionMap`]`` not in scope), `windows/crates/kern-layout/src/engine.rs:1281-1282`
  (``[`HeightSummary::line_at_y`]``), `windows/crates/kern-view/src/lib.rs:3-5`
  (redundant explicit link targets). `cargo doc --no-deps` warns for all three;
  clippy/fmt do not check them.
- **Expected:** new public docs add no rustdoc warnings.
- **Actual:** three new warnings (plus pre-existing ones elsewhere).
- **Fix:** qualify or import the links and drop the redundant explicit
  targets.

### F-TR-011 - A definition-touching edit still rebuilds the complete layout, and the report never quantifies it

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:876`
  (`definitions_stamp` is part of every slot's reuse key);
  `windows/crates/kern-layout/tests/incremental.rs:431-434` (a definition edit
  rebuilds all slots); `report.md:184-185` (definition-rebuilds 0 in the
  benchmark); `report.md:228-252` (limitations do not quantify it). Probe: one
  insert inside a definition span measured 305 ms under load, against a 237 ms
  full layout build alone.
- **Expected:** the report states the cost of the case the benchmark excludes.
- **Actual:** editing a definition invalidates every slot and the map
  (hundreds of milliseconds). This is by design, not a regression, but the
  111 cmd/s headline never exercises it and a reader could think all edits are
  ~22 ms.
- **Fix:** quote the number in the report, or scope the stamp to blocks that
  can depend on definitions (those holding a reference use or a definition
  marker) so one definition edit does not re-measure 27k unrelated blocks.

### F-TR-012 - The 22 ms keystroke split is not in the report; `apply_edit`, not the engine remainder, is the next cut

- **Severity:** Low
- **Confidence:** High
- **Evidence:** my probe
  (`.swarm/scratch/KU-win-016/tech-review/probe/src/main.rs`): at the bench
  caret, `apply_edit` 16.5 ms (sweep over 18 positions: min 0.018 ms, max
  15.0 ms, mean 5.7 ms), engine sync after that edit 7.4 ms, `Insert` command
  22.1 ms; `report.md:245-249`.
- **Expected:** the report attributes the remaining 22 ms with the measured
  split.
- **Actual:** "dominated by `apply_edit` plus the engine's O(n) remainder" is
  correct in spirit, but the split is ~75% `apply_edit` / ~25% engine, and
  `apply_edit`'s cost is the incremental reparse region (near zero at the
  document start/end, 15 ms mid-document), not a uniform suffix shift.
- **Fix:** quote the split in limitation 4 and target `BlockIndex::apply_edit`
  (region-limited reparse) next, not only the engine's O(n) passes.

### F-TR-013 - `DefinitionMap` is cloned into the view and mirrored into the engine on every sync

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:793-797`
  (`self.definitions = external.clone()` whenever an external map is supplied
  and the stamp is unchanged - i.e. on every caret move), and
  `windows/crates/kern-view/src/state.rs:493-502` (the view keeps its own copy
  and clones again when the engine reports a change).
- **Expected:** no per-command copying of the definition table.
- **Actual:** a BTreeMap of label strings and definitions is cloned on every
  motion/edit sync, and twice when a definition changes. Cheap for the
  fixture's handful of definitions, but it scales with definition count and is
  pure waste when the caller's map already equals the engine's.
- **Fix:** compare identities first and clone only when they differ, or let
  `sync_with_definitions` borrow the caller's map for the sync instead of
  mirroring it into the engine.

## Strengths

- **The seam is threaded all the way down, with no hidden index call.** The
  definitions map is passed through `decorate_block_with_definitions`,
  `block_claims`, `InlineCache::parse_tree_with` and
  `parse_inline_tree_with`; I verified the parse path never touches
  `BlockIndex::definitions`. The `cached_definitions()` probe is a genuinely
  good idea: a test can prove the absence of a full parse instead of inferring
  it from timing.
- **`rebase(range, delta)` is the right shape and is conservatively correct.**
  The report's argument that `rebase(at, delta)` is unsound is correct (a
  replacement whose removed region reaches into a span, or a span starting
  inside the removed region, cannot be detected from the start offset alone).
  The closed-both-ends interval is the right conservative test for definition
  boundaries; the arithmetic validates before mutating, keeps `spans` sorted
  and disjoint, and is documented with its exceptions. The randomized test
  (20 seeds x 30 edits) checks ordered/in-bounds/disjoint spans and
  label/destination/title/span equality with a fresh build for every accepted
  rebase.
- **The view's invalidation protocol is layered correctly.** `note_edit`
  rebases after every primitive edit (undo/redo records included), the `]:`
  check covers marker-bearing edits, a refused rebase marks the map invalid,
  and the engine's definitions stamp is the final whole-document guard. The
  pre-sync helpers (`normalize_caret_fresh`, `unit_before`, `unit_after`) no
  longer force `BlockIndex::definitions`, which was the real keystroke cost.
- **The engine's retained-map reconciliation is sound and honest.** External
  map accepted only when the stamp is unchanged; the one rebuild case is
  documented; the plain-sync path rebases exactly one edit and falls back
  otherwise; and the differential test asserts the cached stamp equals the
  from-scratch fold after every sync.
- **The differential oracle got stronger, not weaker.** `kern-view`'s
  `assert_layout_is_fresh` now runs after **every** command (was every 10th)
  and compares block count, per-block layout and source, per-line boxes,
  display range and total height against a fresh `BlockIndex` + `Layout`.
  `kern-layout`'s 40-seed differential keeps the M0 `Layout` as oracle and now
  also exercises the retained-map rebase through the plain `sync` path.
- **The claimed-block gap is actually closed.** The engine decorates claimed
  blocks with the retained map and the `]:` span list, and both the
  `kern-layout` and `kern-view` work-counter tests observe the index's
  definition cache staying empty. `layout-bench` confirms the marker-block
  sync fell from ~31-66 ms to 6.8 ms (1.3 ms above a plain block) in my run.
- **Honest limitations.** The report names the multi-edit batch refresh, the
  build-time attribution, the stamp-not-rebase guard, the remaining ~22 ms
  edit cost and the breaking `LayoutView` return. That is the right list, and
  limitation 3's one-command stale window is real but bounded by the stamp.
- **Scope discipline.** Only OWN files changed (plus the orchestrator's
  pre-existing `.swarm/program.md`). No dependency change.

## Gate evidence reproduced

- `cargo test -p kern-core -p kern-layout -p kern-view`: 161 kern-core unit +
  69 integration, 76 kern-layout, 70 kern-view - all pass, same counts as the
  report.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
  `cargo fmt --all --check`: clean. (`cargo doc --no-deps` warns - F-TR-010.)
- `command-bench` (my run, 3.8 MB fixture, width 960):
  `move-right 2.789`, `move-down 2.520`, `insert 23.418`, `backspace 22.441`,
  `undo 22.744` ms p50; `mixed 30 commands in 0.291 s -> 103.209 commands/s`
  (~26x over the 3.923 baseline; the report's p50 was 111.090, ~28x). The
  command mix is byte-for-byte identical to KU-win-014 - the diff only adds
  the definition-rebuild instrumentation.
- `layout-bench` (my run): 27096 blocks, 56454 lines, height 1129080,
  stamp `0x58b7cdd47fadf424`, `sync-1-block-plain 5.450`,
  `sync-1-block-marker 6.752`, `sync-16-block 35.149`, `sync-idle 0.000` ms,
  speedup 43.5x (gate 20x). The marker-block premium is ~1.3 ms.
- Keystroke probe (quiet run): `apply_edit` 16.5 ms + engine sync 7.4 ms =
  `Insert` 22.1 ms; `Move(Right)` 2.5 ms (see F-TR-012).
