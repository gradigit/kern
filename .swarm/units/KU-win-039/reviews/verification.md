# KU-win-039 repair verification (final round)

Role: independent adversarial verifier (subagent).

Tree: `~/Projects/kern` at `7e6f56c` plus the uncommitted KU-win-039
changes (seven modified files, now including the final repair for F-VF-001).
Read-only on the repository; every artifact lives under
`.swarm/scratch/KU-win-039/verify/`.

Method: re-read the repaired fast path and the final audit
(`windows/crates/kern-layout/src/engine.rs`), then re-ran my independent
probes, rebuilt against this exact tree:

- `verify/probe` - path dependency on the real crates: the original minimal
  repros, the F-VF-001 repro, a seeded differential fuzzer (engine view vs a
  fresh `Layout` after every sync, on every observable), a view-path fuzz
  (`sync_with_definitions` with a caller-rebased map following `kern-view`'s
  `note_edit`/`rebuild_layout` policy), edge cases and a minimizer.
- `verify/baseline-probe` - the same probe built against a `HEAD` snapshot, so
  every failure is classified pre-existing or introduced.
- `verify/benches`, `verify/profiler` - fresh `layout-bench`, `command-bench`
  and counting-allocator profiler runs on the 3.8 MB fixture, interleaved with
  the `HEAD` snapshot binaries.

Severity legend: S1 blocker/data loss · S2 major · S3 moderate · S4 minor/nit.
Confidence is confidence that the described behavior is real, not its urgency.

## 1. Status of the previous findings

| Finding | Status | Evidence |
|---|---|---|
| F-VF-001 (S2) window missed remotely reparsed blocks | **Resolved** | The audit at `engine.rs:1147-1177` pulls every outside-window slot whose `(id, content hash, definitions stamp, reveal key)` does not match its block into the window, and the overlap audit at `engine.rs:1208-1225` does the same for definition spans. The 20-byte repro now rebuilds all 3 blocks (`blocks_reused = 0`), matches a fresh layout and the idle sync is clean; seeds 616 (plain) and 54 (view) pass; 1,000 view-path sequences pass; a 3,000,000-iteration minimizer finds no failing case. |
| F-VF-002 (S4) EditorState memory figure | **Resolved (report)** | The report now quotes the profiler's figures (EditorState 107.6 MB, RSS 112.7-112.9 MB). My fresh profiler run gives 107.6 MB and 112.9 MB, matching. |
| F-VF-003 (S4) widget payload dropped from `EngineMemory` | **Resolved** | `EngineMemory::slot_map_widgets` exists (`engine.rs:385`) and is summed from `DisplayMapMemory::widget_payload` (`engine.rs:786`) and included in `total()` (`engine.rs:422`). My probe: a plain document reports 0 widget bytes, an image document reports > 0, and `total()` equals the explicit sum of every public field. |

## 2. Re-run of the F-VF-001 repro and the failing seeds

- **Minimal repro** `"``\n```\n```\n```\n"`, `apply_edit(1..1, "\n```\n")`,
  width 24: **PASS**. `blocks_reused 0, blocks_rebuilt 3, lines_before 4,
  lines_after 6`; the view equals the fresh layout and the idle re-sync leaves
  0 mismatches.
- **Seed 616 (plain)**: `VERIFY_START=616 ./ku39-verify fuzz 617 50` - **PASS**.
- **Seed 54 (view path)**: `VERIFY_START=54 ./ku39-verify fuzz-view 55 50` -
  **PASS**.
- The HEAD baseline still passes both, and the current tree now does too.

## 3. Repo test suite

`cargo test -p kern-core -p kern-layout -p kern-view` on the final tree
(target dir under `verify/repo-target`): **602 passed, 0 failed, 2 ignored**.
This includes the new `a_distant_block_reparsed_by_one_edit_is_rebuilt`, the
earlier regression tests and the updated memory-accounting test.

## 4. Broad sweeps

| Sweep | Range | Result |
|---|---|---|
| Plain `sync` | seeds 0-1999, 50 steps | 85,459 syncs; only **seed 1709 step 7** fails - and it fails identically on the HEAD baseline (definition-map divergence), so it is **pre-existing, excluded** |
| Plain `sync` | seeds 1710-3999 | **PANIC at seed 2452 step 23** (F-VF-004) |
| Plain `sync` | seeds 2453-5999 | a further panic with the same assertion (`final-fuzz-2453-6000.log`; seed not isolated) |
| View path (`sync_with_definitions`) | seeds 0-999, 50 steps | **PASS**, 49,956 syncs |
| Minimizer (short documents, fence-heavy edits) | 3,000,000 iterations | no failing case |

## 5. Re-run of the three earlier S2 repros

Still **PASS** on the final tree (`verify/final-repros.log`):

- **F-AR-001**: engine block 0 source `3..11` == fresh layout (review reported `2..10`).
- **F-AR-002 / F-TR-001**: `definitions_changed = true`, 4/4 rebuilt, block 2
  display `11..26` == fresh layout (review reported `11..24`), idle sync empty.
- **F-AR-003**: 4,000-block document, start insert 0.054 ms vs 6.43 ms full
  re-wrap; the window is envelope-bounded.

## 6. Error cases

`verify/probe`, mode `errors` - all **PASS**: empty-document lifecycle; edits at
document start/end; external definition maps (valid rebased, shifted-span,
replaced-identity, with recovery); idle re-sync after every repaired state;
staged inset/width/metrics/reveal on an idle index; definition rename + width +
reveal; NaN width; caret past the end / `usize::MAX`; no-op edit; widget-payload
accounting.

## 7. A/B claims and memory

Interleaved runs on this host; **load average 6.7-7.6 on 16 cores** during the
runs (heavier than the previous round's 4.4-5.7), so absolute after-values are
noisy and only medians and directions are meaningful.

| Metric | HEAD baseline | final tree | final report | Verdict |
|---|---|---|---|---|
| `layout-bench` one-block plain | 4.453 ms (4.453/6.346/4.029) | **0.272 ms** (0.229/0.272/0.272) = 16.4x | 3.58 -> 0.238 (15x) | reproduces within load noise; <= 2 ms target holds 7x |
| `layout-bench` one-block marker | 5.679 ms | **0.307 ms** | 4.47 -> 0.261 | reproduces |
| `layout-bench` 16-block | 33.9 / 46.0 / 30.5 ms | 34.2 / 31.7 / 30.2 ms | 27.8 (unchanged) | unchanged |
| `command-bench` mixed | 142.2 cmd/s (134.6/143.3/142.2) | **2350.7 cmd/s** (2455.0/2350.7/2322.3) = 16.5x | 146.8 -> 2722 (18.5x) | reproduces in direction/magnitude; after-value is load-dependent |
| `command-bench` insert | 17.34 ms | **0.720 ms** | 16.8 -> 0.64 | reproduces |
| `command-bench` backspace | 18.62 ms | **0.695 ms** | 16.7 -> 0.64 | reproduces |
| `command-bench` move-down | 2.438 ms | **0.370 ms** | 2.25 -> 0.31 | reproduces |
| Engine memory | 133.3 MB (HEAD profiler) | **89.7 MB** | 89.7 MB | reproduces exactly |
| EditorState live heap | 160.7 MB | **107.6 MB** | 107.6 MB | reproduces |
| RSS at EditorState | 167.3 MB | **112.9 MB** | 112.7-112.9 MB | reproduces |
| `memory_stats().total()` | - | 85.9 MB | 85.9 MB | reproduces |
| View insert in a definition block | - | **315 ms** | 288 ms | same magnitude (load-dependent) |

The O(n) audit costs a visible slice of the one-block win (0.163 -> 0.272 ms
median here, against a much noisier baseline), but the 20x gate passes by three
orders of magnitude and the <= 2 ms target by ~7x.

## 8. Findings

### F-VF-004 - The general path's byte-delta shortcut can derive a wrong source range after the `after_start` rewrite

- **Severity**: S2 (silent wrong block source in a release build; debug
  assertion panic in debug/test builds)
- **Confidence**: High (deterministic seeded repro; HEAD baseline passes it;
  the guard change is in this unit's diff)
- **Evidence**:
  - Repro: `VERIFY_START=2452 ./ku39-verify fuzz 2453 50` panics at
    `engine.rs:1560` in the general path:
    `derived byte range must equal the rope's: left 76..112, right 77..113`
    (position 4, whose rope range is `77..113`). The same command on the HEAD
    baseline probe passes all 50 syncs.
  - The unit replaced HEAD's suffix-bounded `after_start`
    (`HEAD engine.rs:942-954`, `after_start = new_len - suffix` adjusted inside
    the id-matched suffix, so `after_start >= new_len - suffix`) with a
    whole-document content-hash scan (`engine.rs:1476-1481`,
    `after_start = new_len.min(old_len)` then scan back). The byte-delta arm
    (`engine.rs:1534-1553`) only guards on content-hash equality,
    `position >= after_start`, `use_deltas` and char-range alignment; the new
    scan can push `after_start` below `new_len - suffix`, so a middle-map
    candidate is shifted by the net byte delta even though it did not move by
    it.
  - At seed 2452 step 23 the index goes 4 -> 6 blocks (general path), a middle
    candidate from the hash-equal region has an aligned char range but a byte
    range one byte off, and HEAD's tighter guard sent it to the rope fallback.
    Since HEAD passes, its suffix bound must have excluded that position
    (`suffix = 1`, so `after_start >= 5 > 4`).
  - A second panic of the same assertion occurs later in the 2453-5999 range.
- **Repro**: `VERIFY_START=2452 ./ku39-verify fuzz 2453 50` (probe under
  `verify/probe`; panics at step 23). Baseline:
  `VERIFY_START=2452 ./ku39-verify-baseline fuzz 2453 50` passes.
- **Expected**: after every sync every slot's source range equals
  `index.block_byte_range(position)` (the engine's own invariant).
- **Actual**: the delta shortcut assigns `slot.source + byte_delta`, one byte
  off the rope; with `debug-assertions` the engine panics, without them the
  block renders with the wrong source range.

### Pre-existing, excluded

- Seed 1709 step 7 (definitions stamp and block 0 display differ from a fresh
  layout) fails identically on the HEAD baseline probe, so it is not counted
  against this unit.
- Residual risk, UNVERIFIED: the fast path's definition-context fold is still
  gated on a definition-relevant block being inside the window
  (`engine.rs:1097-1131`), so a distant reparse that changes definition context
  could in principle leave the retained map stale; the audit does not re-run
  the fold. I did not reproduce this on the final tree (the only definitions
  failure found is the pre-existing seed 1709 above).

## 9. Verdict

**fail** - F-VF-001, F-VF-002 and F-VF-003 are genuinely fixed and the audit
holds under the broad sweeps, but the unit also rewrote `after_start` in the
general path and that rewrite lets the byte-delta shortcut fire where HEAD fell
back to the rope: seed 2452 panics on the engine's own invariant and HEAD
passes. That is a new S2 (F-VF-004) with a deterministic repro, so the unit
cannot pass until it is fixed (or the guard is restored to the suffix-bounded
form).
