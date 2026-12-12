# KU-win-039 refinement - advisory ideas

Context this builds on (from `build/report.md`): mixed throughput 102.3 -> 1137 cmd/s
(9.2x over KU-win-016's 124), one-block layout sync 6.80 -> 0.35 ms, engine memory
133.3 -> 89.7 MB. The interactive path is now ~1 ms per command on the 3.8 MB fixture.
Everything below is about what is left, what it is worth, and what should come next.

All derived byte counts are estimates from the report's capacity-based numbers plus
the struct sizes in the code; they are marked where that matters.

---

## Q1 - Remaining costs: what is worth the next cut

| Cost | Now | Hits when | Ceiling after a fix | Effort | Risk |
|---|---|---|---|---|---|
| Multi-edit batch sync | ~35 ms / 16 edits | replace-all, undo batches, programmatic multi-edit | ~2-4 ms | S-M | M |
| Definition-map rebuild | 26-31 ms | any edit touching `]:`/`[`/`]`/`:` on a doc that has definitions | < 1 ms if incremental | M | M-H |
| Initial layout | 380-450 ms | open / first editable frame | ~60-120 ms parallel | M | M |
| Retained memory | engine 89.7 MB (23.7x doc) | every large document | ~65 MB with the cheap cuts, ~45 MB structural | S-M | L |

Rank by expected value / effort:

1. **Multi-edit delta ring** - smallest change, removes the only tens-of-ms tail left
   in the engine's steady state, and it also lets `DefinitionMap` rebase across a
   batch instead of rebuilding. Details in Q2.
2. **Memory pass** - the line vectors are ~11 MB of pure capacity slack (see below)
   for a few lines of code, and `DisplayMap::source` duplicates block text. The
   entry vector is the structural owner and needs a design decision, not a tweak.
3. **Incremental definition map** - the biggest *interactive* spike on documents
   that contain link definitions, but the correctness surface (multi-line labels,
   first-definition-wins precedence) is the sharpest of any item here.
4. **Parallel initial layout** - the largest absolute number but startup-only; the
   product already opens to a window in 37-75 ms via staged open, so this is about
   time-to-editable, not time-to-window.

### 1.1 Multi-edit batch sync (~35 ms for 16 edits)

Root cause chain: with several edits, `char_delta`/`byte_delta` are net deltas and
`use_deltas` becomes ambiguous, so every block between edits falls back to
`index.block_byte_range(position)` - two rope lookups per block, ~54k of them for a
27k-block document - plus the general-path bookkeeping. The edits to the index are
outside the timed region of `layout-bench::sync_runs`, so this is sync cost, not
edit cost.

Fix: `BlockIndex` keeps a bounded ring of lightweight edit records (no removed or
inserted text - ranges, deltas and a `changes_line_structure` flag):

```rust
struct EditRecord {
    revision: u64,
    char_range: Range<usize>, // pre-edit coordinates of that edit
    byte_range: Range<usize>,
    char_delta: isize,
    byte_delta: isize,
    structural: bool,
}
```

`LayoutEngine::sync` consumes the records since `last_revision` with a two-pointer
sweep over blocks (blocks are in order, edits are in order):

```text
char_shift = 0; next = 0
for block in new_blocks (in order):
    mapped_start = block.old_start + char_shift
    while next < records.len() && mapped_start >= records[next].char_range.end:
        char_shift += records[next].char_delta
        byte_shift += records[next].byte_delta
        next += 1
    if next < records.len() && mapped_start >= records[next].char_range.start:
        // start lands inside an edit envelope: dirty, use the rope
    else:
        // source = old source + byte_shift, guarded by the existing
        // checked_add_signed alignment check against block.range
```

Why this is safe: blocks whose start lands inside an edit envelope are exactly the
dirty set, and they keep the rope path; every other block gets a shift that is
verified against `block.range` before use (the existing `aligned` check), so a
structural edit that invalidates the mapping falls back per block instead of
corrupting. Ring overflow (say > 128 edits since the last sync) falls back to the
current behavior. Memory is a few KB.

Acceptance evidence: `layout-bench` sync-16-block p50, plus a differential test that
applies N random edit batches and compares the engine to a fresh layout (the
existing 40x40 differential can be extended to multi-edit batches). Expected: the
window pass becomes ~O(n) cheap comparisons; 35 ms should collapse toward the
0.9 ms reveal-only sync, not to zero (the window is the whole document).

### 1.2 Definition-map rebuild on `]:` changes (26-31 ms)

Today any edit carrying `[`, `]`, `:` or `]:` marks the retained map invalid and the
next sync does a whole-document pulldown parse. The marker guard (O3) only helps
documents with no `]:` block at all.

Options, best to worst:

- **Incremental window parse + merge (recommended).** `Definition` already carries
  `block_index`/`block_id` and a span, so the map can be kept as a per-block
  attributed list. On an edit, take the dirty block window plus one block of context
  on each side, expand while any retained definition span crosses a window edge,
  parse only that window's text with pulldown, drop the retained definitions in the
  window, splice the new ones, shift later spans by the byte delta, and rebuild the
  label `BTreeMap` in document order (first definition wins - O(#definitions),
  usually tiny). If the window parse and the retained out-of-window map disagree on
  a label the window also defines, fall back to the full rebuild.
  Trap: a definition can start in a paragraph block and continue into the next one;
  the window must extend to a blank line / block boundary, and the differential
  oracle must include multi-line labels, definitions in containers, and duplicate
  labels.
- **Cheaper invalidation only.** Use the engine's `may_affect_definitions` test
  (contains `]:` or an unmatched `[`) instead of "contains any bracket or colon"
  before invalidating. Cheap, but typing `[` still triggers a rebuild, so it only
  removes noise, not the spike.
- **Defer the rebuild** to idle/debounce with a stale-but-rebased map. Moves the
  cost off the keystroke but risks a frame of wrong hiding/resolution; would need a
  "show rather than hide when stale" bias. Not recommended as the primary fix.

Oracle: `incremental_definitions == DefinitionMap::from_index` after every edit,
over the fixture plus a generator with definitions, containers, duplicates,
multi-line labels and CRLF.

### 1.3 Initial layout (~380-450 ms)

One full pass over 27k blocks: cold inline parses (the InlineCache starts empty),
decoration, display map, wrap. Two levers:

- **Parallel block build (recommended first).** Blocks are independent; slots are
  ordered by position, so shard `0..n` across threads with a per-shard
  `InlineCache`, collect into per-shard vectors, then concatenate and renumber
  generations in order. `TextBuffer` is `Send + Sync`; `DefinitionMap` is shared by
  reference. Determinism is preserved because nothing crosses blocks; the only
  design work is the per-thread cache (memory) and the generation numbering.
  On 8-16 cores, expect ~4-8x on the layout portion (estimate, needs measurement).
- **Viewport-first build (bigger, riskier).** Lay out only the blocks needed for
  the first paint, then fill the rest lazily. Total height/scrollbar needs all
  heights, so it needs an estimate or a background fill; only worth it if
  time-to-first-editable-frame is the metric.

Profile first: `index-build` vs per-block layout is already printed by
`layout-bench`; the split decides whether parallelism is the right lever.

### 1.4 Retained memory (engine 89.7 MB)

Owners after O4: entries 43.6, slot structs 12.5, slot lines 11.1, map lines 8.9,
text 4.0, map source 3.6, rest 1.7.

Math on the line vectors (estimates):

- `SlotLine` = 4 ranges (64) + 3 f32 (12) + f64 (8), padded to 88 B. 56,454 lines
  ~ 5.0 MB live, 11.1 MB retained -> ~6 MB is capacity slack.
- `DisplayLine` = 4 ranges (64) + break enum, padded to 72 B. ~4.1 MB live,
  8.9 MB retained -> ~4.8 MB slack.

So `shrink_to_fit()` (or exact-size boxed slices) after construction returns roughly
11 MB for a handful of lines - provided the profiler's capacity/len ratio is real,
which is the first thing to verify. Do the same for `Vec<DisplayEntry>` (capacity
ratio unknown; 43.6 / 56 B ~ 779k entries).

Structural entry ideas, in increasing cost:

- **Merge adjacent same-kind runs.** Consecutive `Hidden` entries with contiguous
  source (zero display) and consecutive `Text` entries with equal `StyleSet` can be
  one entry. Expected 10-25% fewer entries on marker-heavy blocks; also speeds up
  binary searches. Cheap, measure the ratio first.
- **u32 ranges.** Documents are far below 4 GB; `Range<u32>` halves the 32 B of
  range storage per entry (-16 B, ~-12 MB). Cost: public type churn across
  kern-core/kern-layout/kern-view and all tests.
- **Drop the redundant half of each range.** Entries tile, so `entry.source.start`
  is the previous entry's end and `entry.display.start` likewise. Storing only ends
  (u32) plus kind would be ~16-24 B/entry: 43.6 MB -> ~15-20 MB. This is the real
  structural fix, but it changes `entries() -> &[DisplayEntry]` into an iterator or
  accessor API across three crates. One dedicated unit if memory matters more than
  API churn.

Also: `InlineCache` memory is not in the accounting (count only, 2,520 entries after
a full build). It holds full `InlineParse` trees behind Arcs; at ~1-2 KB per entry
that could be several MB that no report currently attributes. Measure it before
declaring the next memory target.

---

## Q2 - State-shape questions

### 2.1 Checkpoints as Block-owned state vs a parallel vector

Keep the parallel vector. Reasons:

- `Block` derives `PartialEq` and is compared against `full_parse` in the oracles;
  `ResumeState` contains block ids and positions, so embedding it would either
  break those comparisons or require a hand-written `PartialEq` that silently
  ignores a field - exactly the kind of footgun the checkpoint work is trying to
  avoid.
- `Block` is `Clone`; `Option<Box<ResumeState>>` would deep-clone every checkpoint
  on any block clone (or need `Arc`, adding another semantic layer).
- Memory is identical either way (8 B per block plus the boxed states).
- The real risk is splice drift, not ownership: three parallel vectors maintained
  at three splice sites. Fix that by encapsulation, not by moving data - a private
  `BlockTable { blocks, convergeable, checkpoints }` with `truncate`/`drain_suffix`/
  `extend` helpers that maintain all three together, plus a length assertion in
  `apply_edit`. That is a cleanup-sized change, not a priority.

Checkpoint density is already tuned right: 0.34 ms per edit at interval 32. Dropping
to 16 would halve the bound for +0.4 MB; not worth it.

### 2.2 Per-edit delta ring

Recommended (design in 1.1). Two extra notes:

- It can also replace the single-edit assumption in `reconcile_definitions`
  (`revision == last_revision + 1`): a batch of non-structural edits can be
  rebased one record at a time, turning "refresh after undo of a 16-edit batch"
  into a rebase.
- Do not store removed/inserted text in the ring - that is the memory trap. The
  existing `last_edit: Option<Edit>` stays for the public API; the ring is a
  separate diagnostic-quality structure with ranges and deltas only.

### 2.3 `Arc<str>` sharing between `DisplayMap::source` and slot text

Recommended as part of the memory pass. Design:

```rust
// display.rs
pub struct DisplayMap { source: Arc<str>, ... }
pub fn from_pieces(...) -> Self { Self::from_pieces_shared(Arc::from(source), ...) }
pub fn from_pieces_shared(source: Arc<str>, ...) -> Self { ... }

// engine.rs
struct BlockSlot { text: Arc<str>, ... }
let text: Arc<str> = index.text_buffer().slice(block.range.clone()).into();
let map = block_map(cache, index, position, text.clone(), ...);
```

All existing `from_pieces` callers are unchanged; `DisplayMap`'s derived `PartialEq`
still compares content; clones get cheaper. Saves the measured 3.6 MB now and scales
linearly (~36 MB at a 38 MB document). `DisplayMapMemory::source` becomes
`source.len()` since `Arc<str>` has no capacity.

---

## Q9 - The bigger picture: what remains for a production-grade Windows editor

Current evidence: the app runs on real Windows, the GUI matrix passes, and performance
is headless-Linux-measured except for the ad-hoc stress numbers. With 9x throughput and
35% less memory, the remaining work is no longer "make the engine fast" - it is input
correctness, rendering quality, and distribution.

Ranked for a 1.0 (impact on "can people use this daily", rough effort, risk):

1. **Windows benchmark packet** (impact 5, effort 3, risk 1). The product's identity
   is speed and the claim rules forbid quoting Linux numbers for Windows. One
   claim-safe host packet converts this unit's work into a claim and catches any
   real-Windows regression. Cheapest high-value item on the list.
2. **IME polish** (4, 3, 3). The composition overlay and message machine exist but a
   real CJK IME was never driven on Windows. Until then a large share of users
   cannot type. Needs TSF/IMM32 message ordering, candidate-window placement,
   dead keys, surrogate pairs, composition font/underline, and clipboard interplay.
3. **Renderer R1/R2** (5, 5, 3). GDI monospace is the visible ceiling on "WYSIWYG".
   The shaped pure half (KU-win-035) and stops already exist; R1 is DirectWrite
   shaping in the host, R2 the D2D/D3D surface, glyph atlas and dirty rects
   (the architecture blueprint targets <= 8 ms P99 keystroke-to-present).
4. **Images / math / mermaid policy** (4, 4, 2). Images currently become widget
   placeholders. Decide: inline image rendering (decode, cache, layout height),
   math as rendered widget vs source, mermaid as source block vs external render.
   Policy first, implementation second - this is product surface, not engine.
5. **Accessibility** (3, 5, 2). UIA text pattern provider, screen-reader
   caret/selection, keyboard-only paths, high contrast (palette exists), focus
   indicators, reduced motion. Large but stageable; required for procurement.
6. **Installer / signing** (3, 3, 1 + cert cost). MSIX/MSI, Authenticode,
   SmartScreen reputation, file associations, auto-update, crash reporting. Low
   technical risk, external cost and process.
7. **Settings residual** (2, 2, 1). Config/theme/sheet landed; what remains is font
   family picker, keybinding customization, and per-file overrides - small.

Also worth naming even though they were not options: crash recovery/autosave and a
memory ceiling for very large documents (RSS at 38 MB was 575-654 MB before this
unit; it scales linearly and is still tens of times the document).

---

## Q3 - Next unit after this

Among the four options:

- **Windows benchmark packet - recommended.** This unit's value is currently
  unverified on Windows; the packet is small, de-risks every later perf claim, and
  follows directly from the bring-up evidence. It also produces the A/B protocol
  (Q4) once instead of re-deriving it per unit.
- **Perf Tier 2 (delta ring + memory)** - the right choice only if the orchestrator
  wants to close the last engine cost before moving on; it is a clean, bounded unit
  with a clear cost model (Q1).
- **Renderer R1** - the largest product gap, but a big unit; better started with a
  plan and a fresh budget than squeezed in after a perf unit.
- **Shell M1 (find-strip mouse editing)** - small UX polish; lowest impact of the
  four, fine as a rider.

Recommendation: benchmark packet now; keep the delta ring as a small rider in the
next engine unit rather than a unit of its own.

---

## Q4 - Repeating the Windows stress test after this optimization

The previous stress matrix (15/32/50-64 ms at 3.8/19/38 MB; 180/654/575 MB RSS) is
ad-hoc: single runs, no variance gate, no baseline on the same machine. Per
`windows/benchmarks/README.md` a Windows claim needs a host run, same machine and
session, AC power, N >= 50, and raw data attached. Protocol:

1. **Freeze both sides.** Baseline = the commit before KU-win-039 (built from a
   snapshot, like `.swarm/scratch/KU-win-039/baseline`), candidate = HEAD. Build both
   on the same Windows machine, MSVC release, same rustc/flags. Record SHA-256 of both
   exes. Never compare against a Linux baseline.
2. **Fixtures.** 3.8 / 19 / 38 MB from the same source file; verify SHA-256 of every
   fixture on Windows and record it. Warm file cache for the open rows; a separate
   cold-cache run if open time is claimed.
3. **Environment.** One machine, one session, AC power, high-performance plan, fixed
   DPI (run 100% and 150% separately), quiet machine. Record CPU, RAM, GPU, OS build,
   rustc, DPI.
4. **Harness rows natively on Windows.** `kern-bench`, `shell-bench`, `command-bench`,
   `layout-bench` (all in the packet), candidate and baseline interleaved A/B/A/B,
   N >= 50 for anything claimed, discard warmup, report p50/p95 and CV; a row with
   CV > 10% is diagnostic, not a claim (the bring-up already saw a rope_build CV
   failure - fix the environment or mark it).
5. **App-level latency.** Enable `KERN_LATENCY_LOG`; drive the real host with the
   same automation as bring-up (PostMessage text, `keybd_event` chords after
   foreground unlock) at fixed caret positions (start, middle, quarter, end) and
   fixed command mixes (insert, backspace, undo, move, scroll). Measure event ->
   paint complete (a paint counter, not just command time). Report the first edit
   after open separately - staged promotion can still take seconds.
6. **Memory.** Working set and private bytes after open, after 60 s idle, and after
   a fixed edit storm; peak working set. Attribute with `LayoutEngine::memory_stats`
   from a bench binary, not only RSS.
7. **Equivalence.** After the scripted sequence, save and diff the output against the
   expected text; assert no panic log. A faster run that corrupts a file is not a win.
8. **Record it** as claim rows in `windows/benchmarks/CLAIMS-TEMPLATE.md` with the raw
   report (or its SHA-256 and command) attached; reports stay local, never committed.
9. **Optional cross-editor** only if the same automation can drive the other editors;
   otherwise do not claim comparisons (the open-time comparison from bring-up is a
   different metric and should not be mixed in).

The success criterion for this unit's A/B: the 3.8 MB steady edit latency goes from
~15 ms toward ~1-2 ms, and 19/38 MB improve proportionally, with no row regressing
outside its variance.

---

## Q5 - Next units ranked

| Candidate | Impact | Effort | Risk | Note |
|---|---|---|---|---|
| Windows benchmark packet | 5 | 3 | 1 | Converts 9x/35% into verified Windows claims; defines the A/B protocol |
| Renderer R1 (DirectWrite/D2D) | 5 | 5 | 3 | Largest product gap; plan before starting |
| IME polish (real CJK IME) | 4 | 3 | 3 | Blocks CJK users entirely; needs a Windows + IME host |
| Images/math/mermaid policy | 4 | 4 | 2 | Product surface; policy first |
| Accessibility (UIA text provider) | 3 | 5 | 2 | Stageable; procurement requirement |
| Installer / signing | 3 | 3 | 1 | External cert process |
| Perf Tier 2: delta ring + memory | 3 | 3 | 2 | Clean rider on the next engine unit |
| Incremental definition map | 3 | 4 | 4 | Sharpest correctness surface |
| Parallel initial layout | 3 | 3 | 2 | Startup-only; profile the split first |
| Shell M1 find-strip mouse | 2 | 2 | 1 | Small UX rider |
| Settings residual | 2 | 2 | 1 | Font picker, keybindings |

Recommend the next two: **Windows benchmark packet** (highest impact per effort, and
it protects every future claim) and **Renderer R1** (the largest product gap once
performance is proven). IME should be the third and can overtake R1 if a Windows host
with a CJK IME is available, because it is smaller and blocks more users.
