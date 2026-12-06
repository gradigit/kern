# KU-win-001 refinement ideas

Advisory brainstorm for the first Rust core unit of the Windows rewrite. Nothing here is a gate;
the build report's AC-1..AC-5 already pass. The goal is to pick the next 2-3 units with the best
impact/effort/risk and to make the big architecture choices measurement-driven instead of
argument-driven.

Baseline this builds on (from `build/report.md`, fixture `test-fixtures/native-editor-benchmark.md`):

| Metric | Value |
|---|---:|
| Fixture | 3,789,017 bytes / 3,781,193 chars / 64,263 lines |
| Rope build | 3.135 ms |
| Parse (pulldown-cmark, `Options::all()`, count events) | 31.433 ms |
| 2,000 scattered edits, rope | 0.624 ms |
| 2,000 scattered edits, flat `String` | 2,460.117 ms |

Wiki comparison numbers (different harness, see `wiki/windows-rewrite.md`): MD4C 10.5 ms,
pulldown-cmark 13.4 ms, comrak 33.8 ms, rope 2.4 ms, `Vec<char>` 310 ms, gap buffer 484 ms.

---

## 1. Buffer: keep ropey for now; make the switch criteria explicit

### Verdict

Keep `ropey::Rope` for the next unit. Do **not** write a Zed-style SumTree rope or switch to a
piece table yet. The evidence does not support either rewrite:

1. **ropey already has the SumTree features people usually switch for.** In ropey 1.6.1 the tree
   nodes carry char, byte, line and **UTF-16 surrogate** summaries, so `char_to_line`,
   `line_to_char`, `len_utf16_cu`, `char_to_utf16_cu` and `utf16_cu_to_char` are all O(log n)
   tree descents. `Rope` is `Arc<Node>`-backed; the crate documents clone as O(1), thread-safe
   and explicitly intended for sending snapshots to worker threads. A custom SumTree would
   mostly re-implement these.
2. **Open time is not buffer-bound.** 3.1 ms of rope build against a 100 ms first-paint budget
   for a 10 MB file (wiki blueprint). File read + UTF-8 validation + first-viewport parse
   dominate. A piece table's O(1) open would optimize ~3% of the open path while making
   scattered edits worse (the plan's local eval measured the piece table ~130x slower than a
   rope on random edits).
3. **Edit performance is already solved at this scale.** 0.624 ms for 2,000 scattered edits is
   three orders of magnitude better than the flat-string baseline. The remaining question is
   not "rope vs not-rope", it is "does ropey's constant factor hold at 10-100 MB and at
   interactive p99".

### Measurements that would actually decide ropey vs SumTree

Build one microbench matrix (in `kern-bench`) over document sizes **3.8 MB, 38 MB, 100 MB** and
fixture shapes: normal Markdown, one 10 MB single line, ASCII-only, CJK/emoji-heavy, CRLF, and a
long fenced code block. For each, measure p50/p95/p99 over >=100 iterations after warmup:

| Probe | Why it matters | Tentative switch trigger (calibrate) |
|---|---|---|
| `Rope::clone` time + allocation count | Snapshot per parse/layout request | > 1 us or any heap alloc at 100 MB -> SumTree |
| `char_to_line` / `line_to_char` | Caret, block lookup, scrolling | p99 > 1 us -> keep a materialized index |
| `char_to_utf16_cu` / `utf16_cu_to_char` | DirectWrite/IME hit testing | p99 > 5 us -> per-line UTF-16 map or SumTree |
| Random single-char edit p99 | Typing at scattered positions | > 100 us at 100 MB -> SumTree |
| Local typing at one caret (the real UX) | 99.9% of human edits | must be well under 100 us |
| Paste 1 MB / delete 1 MB | Big edits, undo | > 5 ms -> check chunk behavior |
| 4 KB block slice | Parser/layout handoff | > 10 us -> investigate |
| Resident bytes / file bytes | Memory budget | > 1.5x -> chunk tuning or piece table |

Use `dhat` or `stats_alloc` for allocation counts, and `divan`/custom loops for time. Record the
numbers in `wiki/benchmarks.md` when the harness can produce them. If no probe fails, the
SumTree is a solution looking for a problem; revisit only when a real operation misses budget.

### UTF-16 for DirectWrite

This is the highest-value buffer addition and it is cheap: expose ropey's native UTF-16 API on
`TextBuffer` (`len_utf16`, `char_to_utf16`, `utf16_to_char`) with property tests, and define the
mid-surrogate policy (round down to the char start, like ropey does). DirectWrite layout is
per block, so the block source map should carry **byte and UTF-16** offsets; hit testing maps a
UTF-16 offset inside a block back to a source range without a document-wide conversion.

### Other concrete buffer fixes (see quick wins for ranking)

- **Line index is redundant on the UI path.** ropey already answers `char_to_line` /
  `line_to_char` in O(log n). The materialized `LineIndex` is rebuilt from a full char scan on
  the first line query after every edit. That is fine for the AC-2 oracle test, but a UI that
  draws a caret after each keystroke pays it every time. Either delegate to ropey or splice the
  index incrementally from the edited range. Never do an O(n) rebuild in the interactive path.
- **CRLF is wrong on Windows today.** `LineIndex::line_range` strips only the trailing `\n`, so
  `buffer.line(i)` returns `"...\r"` for CRLF files. Decide a policy now: preserve source bytes
  for round-trip save, but make content accessors exclude `\r\n` and expose the line ending.
  Test CRLF, LF and mixed.
- **`Clone` is not a snapshot.** `#[derive(Clone)]` on `TextBuffer` deep-clones the line-index
  `Vec` (O(lines), ~512 KB at 64K lines) even though the rope clone is O(1). Add an explicit
  `Snapshot { rope: Rope, line_starts: Arc<[usize]>, version: u64 }` that is `Send + Sync` and
  cheap; keep `TextBuffer` single-threaded.
- **Allocations in the hot accessors.** `line()`, `slice()` and `remove()` always allocate
  `String`. Add `line_slice() -> Option<RopeSlice>`, `slice_cow()`, and `remove_into(&mut String)`;
  keep the owned convenience wrappers.
- **Coordinate-system discipline.** The buffer is char-addressed, Markdown wants bytes, and
  Win32/DirectWrite wants UTF-16. Three implicit units is a bug farm. Introduce newtypes
  (`CharPos`, `BytePos`, `Utf16Pos`) with checked conversions and one documented rule:
  edits are char-based, source/block spans are byte-based, UI boundaries are UTF-16.
- `from_str` builds the line index eagerly even if never queried; make it lazy.

---

## 2. Parser: incremental block parsing first, MD4C later (if ever on the hot path)

### Verdict

Keep `pulldown-cmark` as the reference/fallback and as the conformance oracle for the next units.
Do not migrate to MD4C yet, and do not treat the 10.5 vs 13.4 ms number as a reason to.

Why:

- The 27% difference is on a **full-document** parse. In a staged-open WYSIWYG editor the full
  parse happens at open/promotion in the background; the hot path is reparsing a dirty block and
  inlining visible blocks. MD4C is a one-shot SAX parser with no incremental API, so it does not
  address the hot path at all.
- The current harness already parses the 3.8 MB fixture in 31.4 ms with `Options::all()` - well
  inside a 100 ms first-paint budget. The wiki's 13.4 ms figure came from a different harness with
  different options, so the two are not comparable yet.
- FFI adds unsafe, MSVC build/vendoring work, and MD4C's callback API does not expose source
  offsets as cleanly as pulldown-cmark's `into_offset_iter()`, which the WYSIWYG source map needs.
- pulldown-cmark is pure Rust, already pinned, and matches the repo's conformance corpora closely
  enough to serve as the differential oracle.

If a later measurement shows full parse is >20% of full-fidelity time, add MD4C behind an
optional `md4c` cargo feature and use it as both a fast full-parse path and a differential oracle
against pulldown. The wiki decision already says "MD4C on the hot path; pulldown as fallback" -
this recommendation is to earn that switch with numbers after the incremental layer exists, not
to reverse it.

### Proposed incremental block-parser API

```rust
/// Byte offsets into the document. Char/UTF-16 conversion happens at the edges.
pub struct SourceRange { pub start: u32, pub end: u32 }

pub struct BlockId(u32);              // stable across edits: anchored to source, not index

pub enum BlockKind { Paragraph, Heading(u8), ListItem, CodeFence, Table, Html, Quote, Rule }

pub struct BlockRecord {
    pub id: BlockId,
    pub kind: BlockKind,
    pub range: SourceRange,          // whole block, including container prefixes
    pub content: SourceRange,        // after prefixes
    pub containers: ContainerPath,   // quote depth, list marker/indent stack
    pub content_hash: u64,           // layout cache key component
}

pub struct BlockIndex {
    blocks: Vec<BlockRecord>,        // document order
    starts: Vec<u32>,                // binary search: line/byte -> block
}

pub struct ParseRequest<'a> {
    pub snapshot: &'a Snapshot,       // O(1) rope clone + immutable line starts
    pub version: u64,
    pub dirty: Vec<SourceRange>,      // edits since the last applied result
    pub viewport: SourceRange,        // staged open: only this range is parsed now
    pub context_chars: usize,         // reparse margin before/after the viewport (wiki: 1000)
    pub previous: Option<&'a BlockIndex>,
    pub definitions: &'a LinkDefinitions,
}

pub struct ParseResult {
    pub version: u64,                // stale results are dropped by the consumer
    pub blocks: BlockIndex,
    pub changed: Vec<BlockId>,
    pub inline_requests: Vec<BlockId>, // visible blocks only
}

pub trait BlockParser {
    fn parse_blocks(&mut self, req: ParseRequest<'_>) -> ParseResult;
    fn parse_inline(&mut self, block: &BlockRecord, snapshot: &Snapshot) -> Vec<InlineSpan>;
}
```

Design points worth settling in the next unit:

- **Dirty-range expansion rule.** Markdown block structure is context-sensitive (open fences,
  list indentation, blockquotes, link reference definitions). Conservative and testable:
  expand a dirty range to the nearest "safe start" (previous blank line with container reset),
  and if any open fence/list contains it, extend to that container's end. Correctness first;
  narrow it later with measurements.
- **Source maps.** Every inline span carries `source: SourceRange` and `rendered: SourceRange`,
  so the WYSIWYG layer can hide markers, map selection both ways, and feed DirectWrite runs.
- **Version + hash.** `(version, content_hash)` on each block lets layout cache entries and
  parser results be discarded safely when stale.
- **Definitions.** Link reference definitions are document-global. Track them; when the set
  changes, invalidate blocks that referenced them (or conservatively all reference-link blocks).
- **Staged open.** `viewport` + `context_chars` is the API the wiki's staged promotion needs:
  parse the first viewport (the deterministic profile uses a 2,000,000-char micro step), then
  promote more slices when idle.

### Invariants to test from day one

- **I1 (the big one):** for any document and any edit sequence,
  `incremental_parse(doc) == full_parse(doc)` on block ranges/kinds/containers (IDs ignored).
- I2: block ranges partition the document (no gaps/overlaps outside container prefixes).
- I3: every inline span is inside its block's range.
- I4: a result with a stale version is never applied.
- I5: parsing a viewport never scans beyond viewport + context (except the definitions index).

---

## 3. Bench harness: what is missing to be Windows claim-safe

The current `kern-bench` is a good smoke benchmark, not a claim-safe harness. Mapping against
`BENCHMARKS.md` (v4 schema and claim-safety rules):

| Claim-safe requirement | Current state | Next step |
|---|---|---|
| Fixture SHA-256 recorded | missing | add `sha2`; hash before/after; refuse on mismatch |
| Environment record | missing | Windows build, CPU, RAM, GPU, power plan, rustc, git commit + dirty, binary hash |
| Cold vs warm recorded | missing | `--mode warm\|cold`; document the cold procedure (reboot / standby-list purge); never mix |
| Runs + warmup + cooldown | best-of-3 only | `--runs N --warmup K`, fresh process per open run, cooldown between editors |
| Percentiles + CI | min only | R-7 p25/p50/p75/p95/p99, mean/std/CV, seeded bootstrap CI (match the Swift harness) |
| No outlier removal | implicit | keep raw samples in JSON |
| JSON output | missing | versioned schema (v4-compatible subset + Windows environment) |
| Regression detection | missing | Mann-Whitney U + bootstrap CI + `p<0.05 and |Δmedian| > max(5%, 50ms)` for UX metrics |
| Cross-editor process management | absent (no app yet) | defer, but design the schema now |
| Metric completeness/failure tracking | missing | per-run `run_quality`, `partial_reasons` |

Proposed next `kern-bench` output (stdout stays greppable `key = value`; JSON alongside):

```json
{
  "version": 1,
  "tool": "kern-bench-win",
  "timestamp": "2026-12-07T12:00:00Z",
  "suite": "core_micro",
  "environment": {
    "os": "Windows 11 26100", "cpu": "...", "ram_gb": 32,
    "rustc": "1.94.0", "commit": "...", "dirty": false, "binary_sha256": "..."
  },
  "config": {
    "fixture": "test-fixtures/native-editor-benchmark.md",
    "file_bytes": 3789017, "file_sha256": "...",
    "mode": "warm", "runs": 30, "warmup_runs": 3
  },
  "results": [{
    "bench": "parse_full_gfm",
    "samples_ms": [31.2, 31.4],
    "stats": { "n": 30, "min": 31.0, "median": 31.4, "mean": 31.5, "std": 0.3,
               "cv_pct": 1.0, "p25": 31.2, "p75": 31.7, "p95": 32.1, "p99": 32.3,
               "ci_lower": 31.2, "ci_upper": 31.7 }
  }]
}
```

Also fix the benchmark's honesty gaps:

- The flat-`String` baseline includes a linear char->byte scan, so the 3943x headline is not a
  UX claim. Add a byte-addressed flat baseline (or maintain a char index) and report both.
- Add **local typing** edits (one caret) next to scattered edits - that is what users feel.
- Report median/p95, not best-of-3, once runs are cheap.
- Split parse variants: CommonMark-only, GFM-only, `Options::all()`; count-only vs materialized
  events. That is what makes the MD4C comparison meaningful later.

Build order: (1) stats + JSON + fixture hash + environment record in the existing binary;
(2) suite selection and local-vs-scattered edit benches; (3) baseline/candidate comparison
subcommand; (4) the process-level cross-editor harness once a Windows app exists.

---

## 4. Testing: add the layers that the oracle test cannot cover

Current tests are deterministic seeded loops - good, but they do not shrink failures and do not
explore beyond the hand-written generator.

1. **Property-based tests (`proptest`)** - highest value per hour. Strategies: arbitrary UTF-8
   text (including `\r\n`, `\r`, NUL, combining marks, emoji), and arbitrary edit scripts
   (insert/delete/splice at random char offsets). Properties: buffer == `String` oracle; line
   index == oracle; UTF-16 round-trip; incremental parse == full parse; block ranges partition.
   Commit `proptest-regressions/` so shrunk failures become permanent regressions. Keep the
   existing fixed-seed tests as fast smoke tests.
2. **Fuzzing (`cargo-fuzz`)** - targets: `buffer_ops` (never panic, oracle equality), `utf16`
   (round-trip and boundary policy), `parse_pulldown` (no panic, bounded time), later
   `md4c_differential` (same input, compare events/AST against pulldown). Run nightly in CI;
   the FFI path makes this mandatory before MD4C can be trusted.
3. **Mutation testing (`cargo-mutants`)** - run on `kern-core` nightly, not per-PR (slow).
   Focus on `buffer.rs` and `line_index.rs`; a surviving mutant in clamping or line-range math is
   a missing test. Set a caught-mutant floor rather than chasing 100%.
4. **Conformance** - port the spec harness over the pinned corpora already in the repo:
   `test-fixtures/spec/commonmark-0.31.2.json` and `test-fixtures/spec/gfm-0.29.0.gfm.13.json`.
   Run each example with the exact option set (CommonMark-only vs GFM), render HTML, and compare
   against the spec's expected output with the documented normalization. Record the pass counts
   per commit - this is the parser's regression gate.
5. **Differential oracle** - pulldown vs MD4C (when added) vs the golden corpus in
   `test-fixtures/native-editor-golden/` and the 3.8 MB fixture. Hash event/AST streams; any
   divergence goes into a triage list.
6. Later: **Miri** for any unsafe (FFI wrappers), **loom** for the parser-worker/version-tagging
   concurrency once the worker model exists.

---

## 5. Quick wins in the current code

| # | Change | Why | Effort | Risk |
|---|---|---|---|---|
| 1 | Stop the O(n) `LineIndex` rebuild after edits (delegate to ropey or splice incrementally) | Every keystroke + caret draw currently pays a full 3.8 MB scan; this is the one real interactive perf bug | S-M | Low |
| 2 | CRLF-correct line accessors + line-ending API | Windows files are usually CRLF; `line()` currently returns a trailing `\r` | S | Low |
| 3 | Expose UTF-16 conversions (ropey native) + tests | DirectWrite/IME interop; no custom index needed | S | Low |
| 4 | `Snapshot` type (`Rope` clone + `Arc<[usize]>` line starts, `Send + Sync`) | `TextBuffer::clone` currently deep-copies the line-index Vec; parser workers need O(1) snapshots | S-M | Low |
| 5 | Allocation-free accessors (`line_slice`, `slice_cow`, `remove_into`) | Per-frame/per-keystroke `String` allocations | S | Low |
| 6 | Bench: fixture hash + environment record + median/p95 | Makes every later number comparable and citable | M | Low |
| 7 | Bench: local-typing edit case + byte-addressed flat baseline | The current 3943x overstates the UX gain | S | Low |
| 8 | Coordinate newtypes (`CharPos`/`BytePos`/`Utf16Pos`) | Prevents unit-mix bugs before the UI/parser layers land | S-M | Low |
| 9 | Lazy line index in `from_str` | Avoids an eager full scan when the buffer is only parsed/sliced | XS | Low |
| 10 | Commit `Cargo.lock` | Reproducible builds for a binary workspace (report already flags it) | XS | Trivial |
| 11 | Remove `rng::below` modulo bias (multiply-shift) | Test/bench only; keeps statistical claims clean | XS | Trivial |

---

## Ranking and recommended next units

Impact / effort / risk (H/M/L), roughly ordered by value per unit of work:

| Rank | Idea | Impact | Effort | Risk | Verdict |
|---:|---|---|---|---|---|
| 1 | Buffer hardening: line index, CRLF, UTF-16, snapshot, alloc-free accessors | H | M | L | **Next unit** |
| 2 | Bench harness v1: stats, JSON, fixture hash, environment, warm/cold | H | M | L | **Next unit (parallel)** |
| 3 | Block index + incremental parse API + differential/conformance tests | H | H | H | **Next unit after 1-2** |
| 4 | proptest layer (can ship inside each of the above) | H | L | L | Fold into 1/3 |
| 5 | Rope-vs-SumTree measurement matrix | M | M | L | Fold into 1; only switches if triggered |
| 6 | MD4C FFI behind a feature flag | M | M | M | Defer until full parse is a measured bottleneck |
| 7 | cargo-fuzz targets | M | M | L | After parser API exists |
| 8 | Mutation testing | M | L | L | Nightly after 1 |
| 9 | Cross-editor process harness | H (later) | H | H | Defer until an app exists |
| 10 | Piece table / Zed SumTree implementation | L (now) | H | H | Do not do |

### Recommended next work units

**KU-win-002 - Buffer hardening (highest priority).**
Scope: incremental or ropey-native line conversion; CRLF policy; UTF-16 API + property tests;
`Snapshot` that is `Send + Sync`; `line_slice`/`slice_cow`/`remove_into`; lazy line index;
coordinate newtypes; extend `kern-bench` with UTF-16/line/local-typing probes and the
rope-vs-SumTree decision matrix at 3.8/38/100 MB.
Acceptance: no full line-index rebuild on the edit path; CRLF/LF/mixed tests; UTF-16 round-trip
property tests; the decision matrix is recorded - and the SumTree is only scheduled if a probe
actually misses its threshold.

**KU-win-003 - Claim-safe bench harness v1 (can run in parallel with 002).**
Scope: stats module (R-7 percentiles, bootstrap CI), JSON schema v1, fixture SHA-256,
environment record, `--runs/--warmup/--mode`, parse variants, local-vs-scattered edits,
byte-addressed flat baseline.
Acceptance: `kern-bench --json out.json` produces the schema above; repeated runs are stable;
the fixture hash matches; all numbers in `wiki/benchmarks.md` can cite a JSON file.

**KU-win-004 - Block index + incremental parse API (the big one).**
Scope: `BlockRecord`/`BlockIndex`, dirty-range expansion, version + content hash, source maps,
viewport/context staged parse, definitions table; pulldown-backed full parse and incremental
reparse; proptest `incremental == full`; conformance harness over the pinned spec JSON.
Acceptance: 3.8 MB fixture produces a partition-valid block index; I1 holds over >=2,000
random edits with shrinking; CommonMark/GFM pass counts recorded; viewport parse latency
measured for staged open.

Do 002 and 003 first (they are small and de-risk everything), then 004. Keep MD4C, SumTree and
the cross-editor harness explicitly out until their measurements say otherwise.
