# KU-win-039 (interactive edit path + memory) - technical review

Reviewer: technical subagent. Scope: `windows/crates/kern-core`
(block_index, definitions, display), `windows/crates/kern-layout` (engine,
layout, stops, incremental tests), the unit brief/plan/build report and the
KU-win-015/016 reconciliations. Read-only; every repro lives under
`.swarm/scratch/KU-win-039/technical-review/`.

Method: read the diff against HEAD (`7e6f56c`) hunk by hunk, then every
in-scope file in full; audited `ResumeState` field by field against the
`Scanner` state; ran the gates (`cargo build --release`, `cargo test
--workspace --no-fail-fast`, `cargo clippy -D warnings`, `cargo fmt --check`);
re-ran `layout-bench` and `command-bench` against the HEAD snapshot binaries in
`.swarm/scratch/KU-win-039/baseline-target/release`; re-ran the left-in
counting-allocator profiler; and wrote independent probes: a 30x300-edit
checkpoint differential fuzz, a same-length layout differential fuzz, an
instrumented copy of the engine to observe the fast path's window, and a
view-style definition repro.

Severity scale: **High** = silent wrong layout in a reachable state,
**Medium** = wrong contract, missing capability or materially misleading
evidence, **Low** = evidence, structure or micro-perf.

## Verdict

**Changes requested.** One High correctness bug: the in-place sync fast path
does not invalidate every slot when the global definitions stamp changes, so a
same-length definition edit leaves blocks outside the changed window with
stale display maps - reachable through the view's own
`sync_with_definitions` path and persisting across idle syncs (F-TR-001). The
checkpoint design itself (F-TR-005 aside) held every oracle I could throw at
it, the memory numbers reproduce exactly, and the gates are clean. Two Medium
items (remaining-cost understatement, test gap) and five Low.

## Findings

### F-TR-001 - A same-length definition edit leaves slots outside the changed window stale

- **Severity:** High (silent wrong layout in a reachable state)
- **Confidence:** High (demonstrated through the view path)
- **Evidence:** `windows/crates/kern-layout/src/engine.rs:1083-1090` (window is
  `[first_changed, after_start)` unless width/inset/metrics changed),
  `engine.rs:1174-1176` (`definitions_changed` is recorded but never widens
  the window), `engine.rs:1229-1234` (the reuse key, which contains the
  global `definitions_stamp`, is only checked inside the window),
  `engine.rs:1177` + `engine.rs:903-927` (the idle early-out makes the stale
  state persist). Repro:
  `.swarm/scratch/KU-win-039/technical-review/view-style-repro.txt`.
- **Expected:** after any sync where `definitions_stamp` changed, every slot
  whose reuse key embeds the old stamp is rebuilt - the documented contract
  (`SyncStats::definitions_changed`: "every slot rebuilds",
  `engine.rs:308-309`) and what the general path does.
- **Actual:** with a same-length edit (char and byte deltas zero) the window
  stays narrow. Renaming a definition label `[a]: /url` -> `[b]: /url` leaves
  the `[a]` use block unmodified: the engine keeps a line of display width 80
  where a fresh layout gives 96, block display range `22..33` vs `22..35`, and
  every later display offset stays shifted. The same happens via
  `sync_with_definitions` (the view path) with the caret in the definition
  block - the map is rebuilt, `defs_changed=true`, `rebuilt=1 reused=3`. A
  second idle sync returns early and never repairs it.
- **Fix:** after `reconcile_definitions`, if `definitions_changed` set
  `window_start = 0; window_end = new_len` (or bail to the general path).
  Verified: with exactly that patch the repro reports 0 mismatches and the
  second sync is idle. Add the same-length repro as a regression test.

### F-TR-002 - A definition-block edit still costs a full engine rebuild (~285 ms), not the 26-31 ms the report quotes

- **Severity:** Medium (materially understated remaining cost)
- **Confidence:** High (measured, p50 of 15)
- **Evidence:** `.swarm/units/KU-win-039/build/report.md:214-215` ("Full
  definition-map rebuild (26-31 ms) still happens"); measured on the 3.8 MB
  fixture + one definition: a one-char insert into the definition block is
  **284.7 ms p50**, `definitions_changed=true`, `blocks_rebuilt=27096/27097`.
  The map rebuild is ~20 ms of that; the rest is every slot re-decorating
  because the global stamp is part of every reuse key
  (`engine.rs:1229-1234`, `engine.rs:1449-1457`).
- **Expected:** the remaining interactive cost of editing a definition is
  reported at its real magnitude (~1 full layout), as KU-win-016's
  reconciliation did.
- **Actual:** the report names only the map parse, ~10x below the measured
  keystroke cost.
- **Fix:** state the measured 285 ms (map + all slots) in "Remaining costs".
  The structural fix is a per-block definition dependency key (overlap plus
  the epochs of the labels the block references) so unrelated slots survive a
  definition change - a good follow-up unit.

### F-TR-003 - The suffix bisect runs after the shift pass, so it never bounds the shifted region

- **Severity:** Low (correct but defeats the stated optimization)
- **Confidence:** High (instrumented)
- **Evidence:** `engine.rs:1051-1075` rewrites `slot.char_range` (and
  `slot.source`) for every position `>= after_start`; `engine.rs:1110-1125`
  then bisects on `slot.char_range.start + char_delta == block.range.start`,
  which is false for exactly those rewritten slots. Instrumented run: at the
  bisect, `slot_start == new_start` for every probed `mid`, predicate false,
  `lo = new_len`, `expand(new_len - 1)` -> window `0..new_len`.
- **Expected (per the comment):** "the suffix is exactly the run whose char
  range is one delta ahead, so its first block bounds the shifted region".
- **Actual:** for any nonzero `char_delta` (every insertion/deletion) the
  window is the whole document. Measured impact is small (`insert 'x'`
  0.481 ms vs a same-length `replace` 0.504 ms vs `delete` 0.442 ms on the
  fixture), but it also masks F-TR-001 for length-changing edits - that is
  why `definition_changes_invalidate_every_slot` passes.
- **Fix:** compute `lo` before the shift pass, or bisect on the pre-shift
  ranges (keep a copy or a `shifted` flag). Do not fix it alone without
  F-TR-001: narrowing the window makes the definition staleness easier to
  hit.

### F-TR-004 - The random differential never performs a same-length replacement edit

- **Severity:** Medium (coverage gap that let F-TR-001 through)
- **Confidence:** High (test code)
- **Evidence:** `windows/crates/kern-layout/tests/incremental.rs:48-67`
  (`random_edit` only inserts or deletes; no replace-in-place), and
  `incremental.rs:416-447` edits the definition destination with a 4 -> 6 char
  replacement (char delta nonzero). The `definitions_stamp` assertion at
  `incremental.rs:241-245` compares the engine's global stamp, not any slot's,
  so it cannot see a stale slot either.
- **Expected:** the fast path's narrow-window case (`char_delta == 0`) is
  covered around definitions, since that is the only case where the window is
  actually narrow.
- **Actual:** no test ever combines a same-length edit with a definition-map
  change; a 40-seed same-length fuzz I wrote fails 20/40 seeds on this build
  (with definitions) and 0/40 without.
- **Fix:** add a same-length replacement arm to `random_edit`, or a targeted
  `definition_label_rename_rebuilds_dependent_blocks` test.

### F-TR-005 - Checkpoint completeness has no direct test

- **Severity:** Low
- **Confidence:** Medium
- **Evidence:** `windows/crates/kern-core/src/block_index.rs:598-618`
  (`ResumeState`), `block_index.rs:705-744` (`resume_at`),
  `block_index.rs:748-781` (`capture`), `block_index.rs:1308-1335`
  (`checkpoint_matches`). The oracle tests (`incremental_blocks.rs`) only reach
  checkpoint resumption once a random walk grows past 32 blocks, and a missing
  snapshot field would surface as a rare parse divergence, not a directed
  failure.
- **Expected:** a property test that, for every checkpoint captured in a scan,
  resumes at its line and asserts the rest of the parse equals a full parse -
  this validates `ResumeState` field-by-field.
- **Actual:** none. My own fuzz (3 document shapes x 10 seeds x 300 edits of
  arbitrary markdown-metacharacter edits, incremental blocks compared to a
  fresh parse after every edit) found no divergence, which is reassuring but
  probabilistic.
- **Fix:** add the capture/resume round-trip test as a unit test inside the
  module (the checkpoint types are private); it is cheap and directly validates
  `ResumeState`.

### F-TR-006 - The block_index module docs still describe the old resume algorithm

- **Severity:** Low
- **Confidence:** High
- **Evidence:** `block_index.rs:18-28` says `apply_edit` "rescans from the
  start of the block that contained the edit with that block's container stack
  as the initial state" and stops on "container-stack convergence". The code
  resumes from a full checkpoint (`block_index.rs:361-394`) and stops on a
  full-state match too (`block_index.rs:440-459`).
- **Fix:** update the module-level incremental-reparse section to match the
  `apply_edit` doc (which is current).

### F-TR-007 - Memory accounting surface has unit and sharing caveats

- **Severity:** Low
- **Confidence:** High (code inspection)
- **Evidence:** `engine.rs:371-419` (`EngineMemory`) and `engine.rs:762-788`:
  `definition_spans` is a span *count* while every other field is bytes, and
  `EngineMemory::total()` excludes it and the inline-cache bytes;
  `layout.rs:798-813` and `stops.rs:91-94` count `Rc` payload capacities per
  cache entry, so one `Rc<Vec<Atom>>` shared with a live parse is counted
  once per holder. The only test
  (`incremental.rs:969-995`) asserts coarse relations (`total() > 0`,
  `large > 4 * small`, prefix arrays at least 8 B/block).
- **Expected:** a diagnostic surface whose doc and units are unambiguous, and
  whose retained-vs-transient split is stated (`memory_stats` doc does state
  the inline cache is a count).
- **Actual:** `definition_spans` reads as bytes next to byte fields; `total()`
  silently omits two fields. On the fixture `memory_stats` totals 85.9 MB vs
  89.7 MB measured live, the difference being the inline cache - consistent,
  but only because the two numbers were cross-checked by hand.
- **Fix:** rename to `definition_span_count` (or return bytes), document what
  `total()` omits, and cross-check `memory_stats().total()` against the
  counting allocator in the scratch profiler (85.9 vs 89.7 MB today).

### F-TR-008 - The one-block speedup baseline is load-dependent; the "19x" is not reproducible

- **Severity:** Low
- **Confidence:** High (re-measured)
- **Evidence:** `build/report.md:9,103` and `report.md:202-204` quote a 6.80 ms
  baseline (runs 6.94/6.80/6.16). I re-ran the same HEAD snapshot binary on
  this machine: **3.60 ms** one-block sync, so the reproducible speedup is
  ~10.7x, not 19x. Similarly the report's baseline `insert 23.4 ms` /
  `mixed 102.3 cmd/s` re-measured as 17.1 ms / 135.8 cmd/s (and the after side
  0.80 ms / 1538 cmd/s, i.e. 11.3x mixed, matching the report's own 11.1x).
  The mixed number is one 30-command stream per process run, so its spread
  (962-1259 cmd/s in the report) is expected.
- **Expected:** the primary claim is the absolute target (<= 2 ms), which holds
  with 6x margin (0.336 ms); the speedup factor should be quoted with its
  variability.
- **Fix:** lead with the absolute number, or interleave baseline and after
  runs in one session; the 9.2x-over-KU-win-016 figure is the conservative one
  and the report already labels both, which is why this is Low.

## Strengths

- **Checkpoint state is complete as far as a field-by-field audit can tell.**
  Every parse-affecting `Scanner` field is in `ResumeState` (containers, leaf,
  open builder kind/leaf/containers/convergeability/extents, paragraph scratch,
  pending blank), all positions are stored as back-distances so checkpoints
  need no maintenance across edits, and the nested `Builder::resume` is
  re-captured at the resume line. My 30x300-edit differential fuzz across a
  tight 400-block list, a mixed document and a single long paragraph found no
  divergence.
- **Suffix checkpoint retention is sound.** Checkpoint lines always lie inside
  their block's range, so they are monotone in block order - which is exactly
  what makes it safe to keep prefix checkpoints and prove suffix ones by
  convergence.
- **The definition-marker guard is sound.** I checked pulldown-cmark 0.13.6's
  `parse_refdef_total` (`firstpass.rs:1777-1790`): the colon must immediately
  follow the label's closing `]`, so every definition source contains a
  literal `]:`, including multi-line labels (tested: `[foo\nbar]: /url` is
  found and the block carries the marker; `[foo]\n: /url` is not a definition
  for pulldown either).
- **Checkpoint memory is modest and scales predictably.** The parallel vector
  is 8 bytes per block (217 KB at 27,096 blocks) plus one boxed `ResumeState`
  per 32 blocks; the report's +0.4 MB BlockIndex delta is consistent with the
  profiler's 7.1 MB total. Even a 1M-block document would spend ~8 MB on the
  vector (a sparse map keyed by checkpoint block would scale better), which is
  small next to the layout slots.
- **Structural edits keep the old path.** The fast path is gated on an
  unchanged block count and an identity candidate mapping, so insert/remove
  edits still run the general path that the prior differential suites cover.
- **Widget boxing is the whole memory win and it reproduces exactly.**
  `DisplayEntry` is 56 bytes (`DisplayKind` 24); the retained profiler reports
  engine 89.7 MB, EditorState 107.6 MB, RSS 112.8 MB - matching the report's
  89.7/107.6/112.2 within run noise, and RSS tracks live heap + ~5 MB. The API
  change (`Box<WidgetKind>` in a public field) is absorbed by all in-repo
  consumers; the only cost is one allocation per (rare) widget.
- **No test was weakened.** Diffing the test trees against the HEAD snapshot
  shows the only change is one added test; the workspace suite passes (79
  test-result lines, 0 failures), clippy `-D warnings` and fmt are clean, and
  the release build is clean.
- **The measured wins are real and reproducible:** one-block sync 0.336 ms,
  `apply_edit` 0.29-0.30 ms at the middle block, command-bench 11.3x mixed on
  an independent baseline run, and the definitions-context fold is cheap on
  the edit path (only changed blocks are re-sliced: engine 0.9-1.0 ms with the
  fold recomputed vs 0.7-0.8 ms without).

Verdict: CHANGES REQUESTED (F-TR-001; F-TR-002/F-TR-004 recommended).
