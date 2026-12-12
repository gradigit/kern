# KU-win-040 (reparse-bounded layout audit) - technical review

Reviewer: technical subagent. Scope: `windows/crates/kern-core/src/block_index.rs`,
`windows/crates/kern-core/tests/incremental_blocks.rs`,
`windows/crates/kern-layout/src/engine.rs`,
`windows/crates/kern-layout/tests/incremental.rs`, the unit brief/plan/build
report and the KU-win-039 reviews.

Method: read the diff against `08a524e` hunk by hunk, then the touched files in
full (`bounded_sync`, `sync_inner`, `reconcile_definitions`, the splice in
`apply_edit`); ran the full workspace suite, host and GNU-target clippy and fmt;
ran `layout-bench` on the 37.9 MB fixture; and built two out-of-tree probes under
`.swarm/scratch/KU-win-040/technical/` - one against this tree, one against the
KU-win-039 final snapshot - to measure the view path (`sync_with_definitions`
with a caller-rebased map) on a 3.8 MB document that contains definitions.

Severity scale: **High** = correctness bug or an interactive-path regression of
the same order as the one this unit fixes; **Medium** = wrong contract,
materially misleading evidence or a real unmeasured gap; **Low** = evidence,
structure or micro-perf. Confidence is confidence that the described behaviour
is real.

## Verdict

**Changes requested.** The core design is sound and well tested: the reparse
range is conservative, the window applies the full reuse key, and the 039
repairs (whole-document re-key on a definitions stamp change, post-reconcile
bail-out removed) survive. One High item: for the app's actual path
(`sync_with_definitions` with a rebased map), a block-count-changing edit is
not reparse-bounded - the differing external map widens the window to the whole
document and the untouched suffix is rebuilt instead of shifted, measured at
**167 ms vs 17 ms on KU-win-039 final** on the 3.8 MB fixture (F-TR-001). The
report also claims such maps stay on the general path, which is not what the
code does. One Medium contract-doc bug (F-TR-002) and several Low evidence
items follow.

## Verification performed

| Command | Result |
|---|---|
| `cargo test --workspace --no-fail-fast` (Linux host) | **PASS**, exit 0, every suite green |
| `cargo test -p kern-core -p kern-layout` | PASS (kern-core 167 unit + 12 incremental_blocks, kern-layout 85 unit + 28 incremental, ...) |
| `cargo clippy -p kern-core -p kern-layout --all-targets -- -D warnings` | **PASS**, exit 0 |
| `... --target x86_64-pc-windows-gnu` | **PASS**, exit 0 |
| `cargo fmt --all -- --check` | clean |
| `layout-bench` on the 37.9 MB fixture | one-block plain **3.194 ms** (report 3.41), marker 3.145 ms, 16-block **386.7 ms** (report 397.8), layout-build 2911 ms |

The 3.8 MB A/B is also corroborated by the retained scratch logs
(`ab-layout-final.log`, `ab-command-final.log`): one-block 0.142-0.325 ms vs
4.7-6.6 ms baseline, mixed 2497-2701 cmd/s vs 126-137 (the report's 2670 is
exactly the logged round-1 value).

## Findings

### F-TR-001 - The view path is not reparse-bounded; a block-count-changing edit rebuilds the tail

- **Severity:** High (interactive regression, in the path the app uses)
- **Confidence:** High for the 3.8 MB measurement; Medium for the 37.9 MB
  extrapolation
- **Evidence:**
  - `windows/crates/kern-layout/src/engine.rs:1019-1030` -
    `external_differs` alone sets `window_start = 0; window_end = new_len`.
    `kern-view` rebases its map after every edit
    (`windows/crates/kern-view/src/state.rs:868-891`) and passes it in
    (`state.rs:900-905`), so after any length-changing edit the external map
    differs from the retained one and the window is the whole document.
  - `windows/crates/kern-layout/src/engine.rs:1142-1219` - with the whole
    document as window and `shift != 0`, phase A compares the old slot at
    position *p* with the new block at *p*; after the edit they are different
    blocks, so every tail block is rebuilt instead of shifted.
  - `windows/crates/kern-layout/src/engine.rs:1275-1295` - the suffix-shift
    loop that would have reused them only runs from `window_end`.
  - `.swarm/units/KU-win-040/build/report.md:93-95` claims "Still on the
    general path: ... external definition maps that differ from the retained
    one." They do not take the general path; they take `bounded_sync` with a
    whole-document window.
  - Measured (probe on a 3.8 MB document = the bench fixture plus one
    definition at each end, paragraph split in the middle):
    - KU-win-040: `sync_with_definitions`, rebased map: **167.6 ms**,
      `rebuilt 13561 reused 13537 inserted 1 moved 0`.
    - KU-win-039 final (same probe against the `ku39-final` checkout):
      **16.97 ms**, `rebuilt 0 reused 27067 inserted 32 removed 31 moved 13530`.
    - KU-win-040 plain `sync`, same edit: 29.8 ms, rebuilt 31, moved 13530.
    - Same-length edit through the external path: 5.6-6.1 ms (whole-document
      re-key, everything reused) - acceptable.
- **Expected:** a caller that hands in a correctly rebased map gets the same
  bounded treatment as `sync` (the map differs from the retained one only by
  the edit's span shift, which moves spans and blocks together), or at worst
  the KU-win-039 general-path behaviour (suffix reused by id).
- **Actual:** the window is the whole document, the suffix is rebuilt. The
  cost grows with the document: ~167 ms at 3.8 MB implies roughly 1.6 s for
  the same Enter key at 37.9 MB (135k rebuilds at the measured ~12 us/block),
  i.e. an order of magnitude above the ~94 ms regression this unit was meant
  to remove. `command-bench` does not catch it: its command stream never
  changes the block count.
- **Fix:** do not widen on `external_differs` alone. Either rebase the
  retained map by `last_edit`'s envelope before comparing (a correct caller
  rebase then compares equal), or rely on the per-block overlap audit - and
  run that audit over the window's same-content slots too, since that is the
  only case where a span can move relative to an unchanged block. Add a
  view-path bench with a document containing definitions and a newline edit.

### F-TR-002 - The `last_reparse_range` contract is wrong for the prefix and omits `id`

- **Severity:** Medium (public contract)
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/src/block_index.rs:298-314` says
  "every block outside the range is unchanged ... and its char range is the
  old range shifted by the edit's net char delta". The prefix blocks (before
  the reparse start) are *not* shifted - the edit is after them. The unit's own
  oracle asserts the opposite for the prefix
  (`windows/crates/kern-core/tests/incremental_blocks.rs:137-147`: prefix range
  equals the old range; suffix shifted, lines 158-172), and omits `id` from the
  documented list although the oracle checks it (`incremental_blocks.rs:131`)
  and the splice preserves it.
- **Expected:** a contract a consumer can implement against: prefix blocks are
  identical (id included, ranges unchanged); suffix blocks keep their identity
  with ranges shifted by the char delta.
- **Actual:** the doc says every outside block is shifted, which is false for
  half of them.
- **Fix:** split the sentence into prefix and suffix, and add `id` to the
  preserved properties.

### F-TR-003 - The remaining cost is still O(n), not O(window + log n)

- **Severity:** Low (honest in the report, but the brief's "removes the O(n) cost" is only partially met)
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:1275-1295` iterates
  every suffix block on every bounded sync (char range write, reveal-key
  check); `engine.rs:1363-1374` rebuilds the height Fenwick and
  `engine.rs:1339-1361` re-derives the prefix arrays over the tail whenever the
  block count changed. Measured: 3.19 ms one-block sync at 37.9 MB
  (270,960 blocks, ~12 ns/block), which is the suffix pass, matching the
  report's 3.41 ms. The report states this openly
  (`build/report.md:214-216`) and names the document-level-source-origin
  follow-up.
- **Expected/Actual:** the audit is bounded (good), the metadata shift is not;
  the latency target is met but the asymptotic objective is not.
- **Fix:** none required for this unit; the follow-up already listed is the
  right one.

### F-TR-004 - The two new tests do not observe the bounded path

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/tests/incremental.rs:331-359`
  and `:365-395`. Run against the general path (same block count,
  length-changing edit -> `no_shift` false -> full loop at `engine.rs:1531+`;
  block-count change -> general path), the assertions still hold:
  `blocks_rebuilt` is 1 for the first edit, `blocks_inserted/removed/moved` are
  the same, `summary_rebuilt` is true for the second (heights length changed),
  the view matches and the idle sync is empty. So `bounded_sync` could be
  disabled and the suite would stay green (the 20x bench gate also passes on
  the KU-win-039 identity path, ~75x at 3.8 MB in the retained baseline logs).
- **Expected:** a test that fails if the bounded path is bypassed.
- **Actual:** the names claim boundedness but no assertion depends on it.
- **Fix:** assert a bounded-only observable (e.g. for the shift case
  `blocks_moved == new_len - suffix_new` with `summary_updates == 0`, or expose
  a per-sync `bounded: bool` / window in `SyncStats`), or add an engine unit
  test with an instrumented counter.

### F-TR-005 - Reparse-contract oracle gaps and a muddled fuzz attribution

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-core/tests/incremental_blocks.rs:384-409`
  (`randomized_edits_from_empty_document`) does not snapshot and check the
  contract, unlike the two loops above it. The ~70-line
  `assert_reparse_contract` helper is duplicated verbatim in
  `block_index.rs:2570-2628` and `incremental_blocks.rs:113-173`. The report
  (`build/report.md:123`) says "Plain fuzz 0..3000, 50 steps (85,459 syncs)" but
  `fuzz-0-3000.log` shows 85,459 syncs over **1711** sequences - the run stops
  at the seed 1709 failure; 1710..3000 is a separate run (64,500 syncs,
  `fuzz-plain-1710-3000.log`).
- **Fix:** add the contract check to the empty-document loop, share the helper
  (or move it to a common module), and attribute the sync counts to the runs
  they came from.

### F-TR-006 - Part of the fuzz/bench evidence is referenced but not retained, and the verifier seeds are not committed

- **Severity:** Low
- **Confidence:** High
- **Evidence:** the view-path fuzz runs ("0..1000, 50,000 syncs", "final tree
  plain 0..1000 / view 0..500", `build/report.md:123-129`) and the 37.9 MB
  baseline (82.8 ms, `report.md:14, 161`) have no log under
  `.swarm/scratch/KU-win-040/`; only the 3.8 MB A/B and the plain fuzz logs are
  there. Seeds 616, 54 and 1709 exist only in the scratch verifier probe; only
  seed 2452 is an in-tree test (`incremental.rs:1168`). I reproduced the
  040-side 37.9 MB one-block sync independently (3.194 ms), but not the
  baseline.
- **Fix:** keep the logs, and commit the verifier seeds (or a minimised
  document per seed) as in-tree regression tests so the evidence survives
  scratch cleanup.

### F-TR-007 - `.swarm/program.md` is modified outside the declared file scope

- **Severity:** Low
- **Confidence:** High (the change is real); Low that the builder made it
- **Evidence:** `git status`/`git diff` show a two-line addition registering
  KU-win-040 "in progress"; the report says all work is inside
  `windows/crates/...` and `.swarm/units/KU-win-040/`
  (`build/report.md:16-17`). The brief's AC-7 forbids files outside OWN scope.
  This is probably the orchestrator's bookkeeping, not the builder's edit - in
  which case it just needs attributing, not reverting.

### F-TR-008 - `summary_updates` counts no-op height writes on the bounded path

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:1208-1211` and
  `:1323-1326` call `heights.update` and bump `summary_updates` for every
  rebuilt block, even when the new height equals the old one; the general path
  only counts actual changes (`engine.rs:2181-2186`). Two paths, two meanings
  for a public counter.
- **Fix:** compare `heights.value(position)` before updating, or document the
  counter as "update calls".

## Strengths

- **The reparse-range contract is conservative in the right places.** The
  start is the resumed checkpoint block (`block_index.rs:394-420`,
  `:559`), the end is the first block the scan proved identical
  (`block_index.rs:451-514`), and a scan to EOF reports to `blocks.len()`. The
  integration oracle checks the contract after every edit of the deterministic
  replays and of the two 600-edit randomized sequences, comparing id, kind,
  leaf, containers, content hash and shifted ranges against the pre-edit
  snapshot.
- **Reuse inside the window is keyed on everything.** `bounded_sync` checks id,
  content hash, reveal key, definitions stamp, overlap, leaf and containers
  (`engine.rs:1149-1169`) and does not trust position for identity; the
  debug-only post-condition asserts every slot's id and char range against its
  block (`engine.rs:1385-1400`). `one_block_edit_reuses_every_other_block`
  still pins generation-level reuse.
- **The 039 repairs survive.** A definitions stamp change widens to the whole
  document instead of returning to the general path (`engine.rs:1024-1030`),
  and nothing returns `None` after `reconcile_definitions` has mutated state, so
  the retained map cannot be rebased twice. `a_definition_stamp_change_rebuilds_every_slot`
  passes with an empty idle sync after it.
- **The suffix restructure is careful.** The suffix block count is asserted
  stable, the slot vector is moved once only when `shift != 0`, the plain
  keystroke case moves nothing (`engine.rs:1254-1268`), and the shifted suffix is
  re-keyed for reveal with a rebuild safety net (`engine.rs:1275-1333`).
- **Eligibility is guarded by lineage checks.** Prefix/suffix boundary ids
  against the retained slots (`engine.rs:955-968`) keep the path off an
  unrelated index; anything unprovable falls through.
- **The A/B numbers that are logged reproduce.** One-block 0.142-0.325 ms vs
  4.7-6.6 ms baseline, mixed 2670 cmd/s, and my own 37.9 MB run (3.194 ms
  one-block, 386.7 ms 16-block) match the report within load noise.
- **The report is honest about what remains** (multi-edit 398 ms, O(n) suffix,
  definitions re-key, seed 1709 pre-existing), which is exactly what lets the
  follow-ups be evaluated.

## Open questions / notes

- The 37.9 MB baseline (82.8 ms) is not reproducible from retained artifacts;
  the brief's ~55 ms pre-039 reference and the interleaved 82.8 ms differ by
  load. Either way 3.4 ms is far below both.
- Seed 1709's definition-stamp divergence is genuinely pre-existing (KU-win-039
  verification documents it on the HEAD baseline), but it is still an engine
  correctness bug waiting in the definition seam; a separate unit should own
  it.
- The view-path finding (F-TR-001) also explains why the "definition re-key"
  open question is worse than reported: with an external map, a stamp change
  and a block-count change both end in a whole-document rebuild.

Verdict: **changes requested** (F-TR-001; F-TR-002 recommended).
