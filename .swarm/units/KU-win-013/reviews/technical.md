# KU-win-013 technical review

- **Unit:** KU-win-013 - `kern-layout` M0: line layout over `DisplayMap`, height summary, viewport, hit testing
- **Reviewer:** technical reviewer subagent (SubQ Savant), read-only on the repo
- **Date:** 2026-12-08
- **Verdict:** **pass-with-findings** - the M0 acceptance criteria hold, but one S2 hit-test bug should be fixed before the view consumes `offset_at_point`, and three S3 API gaps shape the next unit.

Severity legend: **S1** blocks the unit, **S2** real correctness bug on plausible input, **S3** edge-case bug / contract or readiness gap, **S4** robustness, documentation or test-quality nit.

## Scope and method

Read: `windows/crates/kern-layout/src/{lib,metrics,summary,layout,hit,geometry}.rs`,
`src/bin/layout-bench.rs`, `tests/*`, `windows/Cargo.toml`, `.swarm/units/KU-win-013/{brief.md,plan.md,build/report.md}`,
`.swarm/units/KU-win-012/{reconciliation.md,refinement/ideas.md}` and the relevant `kern-core` APIs
(`DisplayMap`, `InlineCache`, `BlockIndex`).

Ran: `cargo test -p kern-layout` (all targets green), `cargo clippy -p kern-layout --all-targets -- -D warnings`
(clean), `cargo fmt --check` (clean), `cargo run --release -p kern-layout --bin layout-bench`
(reproduced: layout-build p50 **219.3 ms** vs the report's 221.8 ms; caret-rect 1947 ns/op; point-offset 1484 ns/op).
A scratch profiling/probe crate under `.swarm/scratch/KU-win-013/profile/` attributed the build time and
reproduced the hit-test cases below; no repo file was touched.

## Findings

### F-TR-001 - `offset_at_point` does not clamp x to the visual line

- **Severity:** S2
- **Confidence:** high (demonstrated through the public API)
- **Evidence:** `hit.rs:84-120` (`walk_line_stops` never stops at `line.display.end` and keeps accumulating x through the rest of the display line), `hit.rs:123-145` (`nearest_display` scans every stop). Docs at `hit.rs:42-47` promise "x is clamped to the line".
- **Expected vs actual:** on `"abcdef"` at width 20 (visual lines `ab`, `cd`, `ef`), `offset_at_point((21, 5))` returns 3 - a caret on line 1 at x=8 - and `(32, 5)` returns 4 (start of line 2). On 30x`"a"` at width 40 (6 lines), `(48, 5)` returns 6, the second atom of line 1. Expected: the nearest caret of line 0, i.e. its end (source 2 / 5). Any click past a wrapped line's end can land on a later visual line.
- **Fix:** bound the stop walk at `line.display.end` (and skip atoms starting at/after it), and clamp x to `[0, line.width]` before choosing the nearest stop. Add tests for points past the line end on a wrapped line, not just points outside the document.

### F-TR-002 - Affinity cannot select the end-of-previous-line caret at a soft-wrap boundary

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `hit.rs:36` (`line_at_display(display)` is affinity-blind), `layout.rs:288-298` (ropey rule: an offset at a line start belongs to the later line), `tests/hit_testing.rs:149-156` pins it. Probe: on `"abcdef"`@20, both `caret_rect(2)` and `caret_rect_with(2, Affinity::After)` return `x=0, y=20`.
- **Expected vs actual:** `Affinity::After` is documented as "the largest preimage" (`hit.rs:20-25`) and a selection ending at a wrap boundary needs the geometry at the end of the previous visual line (`x=16, y=0`). Actual: there is no way to obtain it; selection ends and carets at wrap boundaries always paint at the start of the next line. The same applies to source offsets in blank-line gaps (F-TR-006).
- **Fix:** add `line_at_display_with(offset, affinity)` (the display map's `line_of_display_with` idea in KU-win-012 ideas 1.5) and use it in `caret_rect_with`; decide and test the wrap-boundary caret policy. Also consider returning `(source, affinity)` from `offset_at_point_with` so the caller keeps the chosen side.

### F-TR-003 - Incremental readiness: the DisplayMap build dominates, and no API lets the view reuse it

- **Severity:** S3 (readiness gap, not an M0 defect)
- **Confidence:** high for attribution, medium for the exact split (host variance is large)
- **Evidence:** `layout.rs:125-215` and `layout.rs:130` (fresh `InlineCache::default()` per build), `kern-core/src/cache.rs:97-101` (default capacity 4096) and `161-163` (cache clears when full), `layout.rs:125` (no block-range constructor).
- **Expected vs actual:** measured on the 3.8 MB fixture at width 960: display-map construction alone **181.7 ms p50**, atoms+wrap (including that map build) **207.6 ms**, `HeightSummary` rebuild plus all `y_for_line` **0.32 ms**, full layout 219-247 ms. So roughly **80% is DisplayMap/decoration**, ~12% wrapping, <1% summary. The report says "the display map and decoration caches are per-build", but there is no way to hand a cache (or prebuilt maps) into `Layout`, and the 4096-entry cache cannot survive a full 27,096-block pass anyway (my warm-cache pass measured no improvement). There is also no viewport-range constructor: every build lays out all blocks.
- **Fix:** the next unit should add a build variant over a block range that takes caller-owned caches (and optionally prebuilt `DisplayMap`s), keep the `InlineCache` alive across builds (4096 is ample for a viewport), and add reveal (F-TR-004) in the same options struct. Split the bench into display-map / wrap / summary numbers so this attribution stays visible, then measure incrementality.

### F-TR-004 - No reveal-aware build

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `layout.rs:141` hard-codes `Reveal::NONE`; `lib.rs:33-37` and the report's limitations acknowledge it.
- **Expected vs actual:** the view must reveal markers around the caret (`DisplayMap` supports it), but no constructor accepts a `Reveal` or caret offset, so the next unit cannot use this crate for the real editing view as-is.
- **Fix:** add a build options parameter (reveal, or a per-block reveal callback) and a test that a revealed block keeps tiling while hidden markers become text atoms with real widths.

### F-TR-005 - Structural edits have no splice operation; the "insertion/removal" evidence is a full rebuild

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `summary.rs:23-63` (only `rebuild` and `update`; `update` requires an existing index), `layout.rs:86-94` (flat `Vec<LineBox>` plus per-block line ranges), `tests/viewport_contract.rs:93-116` (the test rebuilds the whole `Layout` after `BlockIndex::apply_edit`), report AC-2 row.
- **Expected vs actual:** AC-2 asks for scroll mapping "exact and consistent under insertion/removal of blocks (O(log n) prefix structure)". The structure is O(log n) for queries and point updates, but there is no insertion/removal: an edit that changes the line count forces `HeightSummary::rebuild` (measured 0.32 ms - acceptable) and renumbering every later `BlockLayout.lines` entry (O(blocks)). The test proves "rebuild after edit is shifted correctly", not an incremental update.
- **Fix:** either add `HeightSummary::splice(range, heights)` (honestly O(n) with a flat Fenwick - document that rebuild is the intended path) or state explicitly that structural edits rebuild the summary. Rename the test to match what it proves. For the view, consider per-block line counts with lazily computed prefixes so renumbering is O(changed).

### F-TR-006 - Blank lines between blocks have no line box; gap carets collapse to the next block

- **Severity:** S3
- **Confidence:** high for the behavior, medium for product impact (whether blank lines are caret-addressable is a view decision)
- **Evidence:** `layout.rs:373-384` (`block_for_source` clamps into a block's source range), `tests/hit_testing.rs:37-47` pins the current behavior (`caret_rect(4)` on `"abc\n\ndef"` gives x=0, y=20 - the start of `def`), `BlockIndex` blocks exclude blank lines.
- **Expected vs actual:** blank-line bytes are editable source offsets but have no geometry; the caret can never render on them and vertical motion across them is undefined. For a Markdown editor where users click blank lines, this will be visible.
- **Fix:** decide the policy in the view unit: emit gap line boxes for inter-block blank lines (a source-based editor often gives them height), or document that carets clamp to the nearest block edge and pin it with arrow-key/click tests.

### F-TR-007 - Hit-test complexity is not exactly O(log n + line length)

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `kern-core/src/display.rs:525-533` (`normalize_caret_position` is a linear `entries.iter().find`), `hit.rs:66-76` (`x_at_display` keeps walking after the target was passed), `hit.rs:98-112` (the whole display line is walked for both directions). Measured 1.5-1.9 us/op.
- **Expected vs actual:** the brief targets O(log n + line length); actual is O(log blocks + block entries + whole display-line chars). The numbers are acceptable for mouse moves but the claim in the report should be precise.
- **Fix:** early-exit `x_at_display` once `display > target`; use a binary-search entry lookup in `normalize_caret_position` (kern-core) or add a per-line stop cache as the report already suggests.

### F-TR-008 - Numeric policy is undocumented and partly unvalidated

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `layout.rs:568` (strict `x + advance > width`), `layout.rs:580-588` (f32 accumulation and re-measure), all mock advances integral (`metrics.rs:122-162`), `metrics.rs:97-114` (`with_line_height` accepts negatives), `summary.rs:148-164` (Fenwick descent assumes non-negative prefixes), `plan.md` risks ("document epsilon policy") - the report has no such section.
- **Expected vs actual:** no rounding/epsilon policy is documented or tested with fractional advances, which real DirectWrite metrics produce. Negative line height is accepted and breaks the descent's monotonicity assumption.
- **Fix:** document the policy (recommend: accumulate in f64 inside the wrap decision and compare once, no epsilon beyond the existing strict `<`/`<=` tie rules), add a fractional-advance mock, and validate `line_height >= 0` / finite ascent (panic or clamp). Fixed-point is **not** warranted: DirectWrite works in f32 DIPs and the summary already accumulates in f64.

### F-TR-009 - NaN width contradicts the documented "non-finite width = no wrapping"

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `layout.rs:122-126`.
- **Expected:** "A non-finite width is treated as no wrapping" (doc). **Actual:** NaN becomes 0.0 (one atom per line), -inf behaves as `<= 0` (one atom per line); only +inf disables wrapping.
- **Fix:** normalize every non-finite width to no-wrap, or correct the doc to "NaN and non-positive widths force one atom per line". Add NaN/±inf tests.

### F-TR-010 - The randomized lane is deterministic but not independent, and misses several paths

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `tests/common/mod.rs:88-99` (`is_caret_position` is derived from the layout's own display map), `tests/randomized.rs:109-131`, `tests/hit_testing.rs:159-206` (both round-trip directions go through the same `walk_line_stops` - `hit.rs:66-76` and `123-145` - so a systematic x-table error cancels), `tests/randomized.rs:93-105` (viewport oracle uses the layout's own heights).
- **Expected vs actual:** reproducible seeds are good, but the round trip cannot catch a wrong stop table. Missing coverage: `Affinity::After` in the randomized round trip, the tab re-measure path in `wrap_atoms` (`layout.rs:580-586`), fractional advances, NaN width, points past a wrapped line's end (which would have caught F-TR-001), and multi-line widgets.
- **Fix:** add a directly computed stop oracle (MockMetrics advance per char + tab stops) for a few generated lines, a document with tabs that forces a break before a tab, After-affinity round trips, and the past-line-end points.

### F-TR-011 - Mock metrics realism and the trait doc

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `metrics.rs:45-53`, `122-162`; `metrics.rs:7-12` ("layout splits its advance so only the last unit carries it"); `metrics.rs:58-60` ("every display unit cost the same").
- **Expected vs actual:** all mock advances are integral multiples of 4, so no fractional/rounding path is ever exercised; monospace charges 8 px per char, so an astral char (two UTF-16 units) costs 8 px, not 16 - "every display unit costs the same" is false; layout never splits an advance per unit, it only places caret stops at atom boundaries, so the trait doc can mislead a backend implementer.
- **Fix:** add a fractional flavor (e.g. 7.3 px) and a UTF-16-width-aware flavor; test `ascent > line_height`; reword the trait doc to "a two-unit char is one atom: no caret stop exists inside it, and its whole advance is applied between its start and end".

### F-TR-012 - `is_whitespace` makes NBSP a break opportunity

- **Severity:** S4
- **Confidence:** medium (depends on product intent)
- **Evidence:** `layout.rs:521` (`break_after: ch.is_whitespace()`).
- **Expected vs actual:** Unicode line breaking forbids a break after NBSP (U+00A0), NNBSP (U+202F) and the word joiner; Rust's `char::is_whitespace` is true for the first two, so greedy wrap may break after them and let them hang. **Actual:** possible break after a no-break space.
- **Fix:** break only after breakable whitespace (ASCII space/tab now, a Unicode line-break property later) and add an NBSP test.

### F-TR-013 - Bench methodology weakens the numbers

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `layout-bench.rs:34-37` (`p50` sorts the samples in place, and the caller then prints them as "runs"), `layout-bench.rs:99-105` (offsets `start_byte + (i*37) % len` can split a char and the timed loop includes `char_to_byte` + `slice`), report Timings.
- **Expected vs actual:** the "raw samples" are sorted, not chronological; the hit-test microbench measures index lookups plus non-caret inputs; p50 over 5 runs hides a ±12% spread (I measured 219.3 ms and 246.7 ms in two processes for the same build).
- **Fix:** sort a copy for p50 (print samples in run order), use char-boundary offsets, precompute the per-op offsets outside the timed loop, and report min/median/max over more runs.

### F-TR-014 - Each block's source is stored twice

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `layout.rs:144-146` and `layout.rs:196` (`BlockData { source, map }`), `kern-core/src/display.rs:157-158` (`DisplayMap` owns its own `source: String`).
- **Expected vs actual:** one copy per block; actual two, plus 27k string allocations on the fixture. (Hit testing is deliberately index-free, so keeping the source is right - duplicating it is not.)
- **Fix:** expose `DisplayMap::source()` (already recommended in KU-win-012 ideas 1.1) and drop `BlockData.source`.

## Strengths

- Clean layering: platform-independent, no unsafe (`#![forbid(unsafe_code)]`), deterministic mock metrics, and hit testing that needs no index because the layout owns its display maps.
- Invariants are stated in `lib.rs` and actually pinned: tiling in both coordinate systems over a Markdown corpus at six widths, display-line coverage, hanging-whitespace rule, widget atomicity, surrogate-pair boundaries.
- `HeightSummary` accumulating in f64 and rounding once is the right call; the Fenwick descent is O(log n), differential-tested against a naive oracle, and `update == rebuild` is checked.
- Viewport semantics (scroll clamping, zero-height lines at boundaries, zero-height viewport) are documented and differentially tested against a naive prefix scan, including the `BlockIndex` edit case.
- Hit testing handles the hard cases: affinity at hidden runs, widget interiors, CRLF normalization, astral pairs, and two round-trip sweeps.
- The report is honest: limitations (no incremental layout, re-walk per hit test, uniform line height, no indentation, no reveal, cluster snapping, widget width) match what the code does, and the benchmark numbers reproduce within host noise.

## Open questions for the next unit

- Should a caret at a soft-wrap boundary render at the end of the previous line or the start of the next? Today only the latter is representable (F-TR-002).
- Are blank lines between blocks caret-addressable? Today they have no geometry (F-TR-006).
- What is the reveal policy when the caret is inside a block - block-scoped `Reveal`, or node-scoped? The build options should take it explicitly (F-TR-004).
- For incremental layout, where does the persistent cache live - the view, the layout, or a new `LayoutCache` - and is it keyed per block (`Block::id`/`content_hash`) as the report suggests (F-TR-003)?

## Verdict

**PASS WITH FINDINGS.** All five acceptance criteria are met for M0: the crate builds, the 53 tests pass, clippy/fmt are clean, the benchmark is recorded with p50 over five runs, and no out-of-scope file was changed. The core layout invariants are well tested and the height summary is a sound O(log n) design.

F-TR-001 (S2) is a real hit-testing bug and should be fixed before the view unit consumes `offset_at_point`. F-TR-003/004/005 are the API work that incremental layout needs: without display-map/cache reuse, incremental wrapping alone would recover only ~12% of the build time.
