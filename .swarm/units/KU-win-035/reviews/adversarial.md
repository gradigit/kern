# Adversarial review - KU-win-035 (DirectWrite pure half)

- **Unit:** KU-win-035 - `shape_styled` seam, `clusters_from_utf16`, replay v2, fallback table
- **Reviewer:** adversarial subagent (read-only on repo sources)
- **Date:** 2026-12-12
- **Files reviewed:** `windows/crates/kern-layout/src/{metrics,utf16,fallback,replay,layout}.rs`,
  `windows/crates/kern-layout/tests/styled_seam.rs`, `.swarm/units/KU-win-035/{brief,plan}.md`,
  `.swarm/units/KU-win-035/build/report.md`
- **Method:** a scratch probe binary (`.swarm/scratch/KU-win-035/adversarial/`) links the real
  `kern-layout` crate (path dependency, `testkit` feature) and attacks the public API:
  a differential fuzz of `clusters_from_utf16` against an independently written reference
  (built on the real UTF-16 unit vector, not a copy of the crate's reference), an exhaustive
  `0..=0x10FFFF` comparison of `FamilyTable::default()` with `Family::for_char`, all 16
  `ShapeStyle` combinations, style-sensitive/caching/kerning test doubles, v1/v2 replay
  dispatch and validation probes, and panic probes (`u32::MAX`, `usize::MAX`, NaN, inf,
  empty). No repository source file was modified.
- **Severity scale:** S1 = blocker (wrong output or panic on ordinary input), S2 = major
  (wrong output/contract violation in a realistic path), S3 = minor (narrow or
  composition-level correctness), S4 = nit (doc, diagnostic, defensive edge).

## Findings

### F-AR-001 - `FallbackMetrics::shape_styled` moves a family's kerning residual onto another family's atom

- **Severity:** S3 (S2 once `FallbackMetrics` is wired into layout)
- **Confidence:** high (behavior deterministic; severity is judgment)
- **Evidence:** `windows/crates/kern-layout/src/fallback.rs:394-423`. The loop extends the
  composite with `run.clusters` unchanged and only does `advance += run.advance`. A piece
  whose shaped total differs from its cluster sum (cross-cluster kerning/ligature - exactly
  what `ShapedRun` allows, see `metrics.rs:187-207`) therefore keeps its clusters'
  prefix widths but its residual is folded into the *whole run's* total. `layout.rs:970-986`
  then puts the residual on the last atom of the entire run, not on the piece's last atom.
  Probe with a double whose `shape("AV")` is clusters `[6, 6]`, total `10`:
  `FallbackMetrics::shape("AV中")` returns clusters `[6, 6, 8]` with total `18`
  (sum `20`), so `caret_rect(2)` (after "AV") is `12.0` although the shaper's pen after
  "AV" is `10.0`, and the CJK atom receives `8 + (18 - 20) = 6` instead of `8`.
  This contradicts the module doc ("each piece is shaped by its own family's metrics,
  so a CJK face's clusters never leak into a Latin run"): the Latin kerning leaks into
  the CJK atom.
- **Repro:** `.swarm/scratch/KU-win-035/adversarial` -> `cargo run`, probes
  `fallback keeps a family's kerning on that family's last atom` and
  `fallback layout caret after a kernerning piece is the exact pen`.
- **Expected:** composite `[6, 4, 8]`, total `18`, caret after "AV" `10.0`, CJK atom `8`.
- **Actual:** composite `[6, 6, 8]`, total `18`, caret after "AV" `12.0`, CJK atom `6`.
- **Fix:** before offsetting a piece's ranges, localize its residual:
  `let sum = run.clusters.iter().fold(0.0, |x, c| x + c.advance);` then
  `if let Some(last) = run.clusters.last_mut() { last.advance += run.advance - sum; }`
  (and add the same `advance` as today). The composite total is unchanged, so layout sees
  `residual == 0` and every segment boundary is exact.

### F-AR-002 - v2 fixture validation skips the v1 tab-in-cluster rule

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/replay.rs:308-360` validates version,
  parallel lengths, the conversion, breaks and vertical metrics, but not the v1 rule at
  `replay.rs:234-241` ("a tab must be its own cluster, never inside a multi-char one").
  `to_metrics_fixture` (`replay.rs:364-384`) produces a v1 fixture without validating it, and
  `from_utf16_fixture` (`replay.rs:422-431`) replays it directly. Probe:
  `Utf16MetricsFixture { version: 2, text: "a\tb", clusters_utf16: [0, 2], advances: [10.0, 8.0], .. }`
  passes `validate()`, and layout replays it to a line width of `40.0` while the recorded
  cluster total is `18.0` - layout splits the `"a\t"` cluster and re-measures the tab at the
  pen position (`layout.rs:947-969`), discarding the recorded `10.0`. The same data converted
  to v1 is rejected with `"a tab must be its own cluster, never inside a multi-char one"`.
- **Repro:** probe `v2 validation rejects what its v1 conversion rejects`
  (`.swarm/scratch/KU-win-035/adversarial`).
- **Expected:** v2 `validate()` rejects the tab-in-cluster fixture (or the v1 validation is
  enforced on the converted fixture), so a replay can never silently disagree with its
  recording.
- **Actual:** v2 `validate()` is `Ok`, v1 `validate()` on the conversion is `Err`, replay
  width `40.0` vs recorded `18.0`.
- **Fix:** at the end of `Utf16MetricsFixture::validate`, run the v1 checks on the
  conversion: `self.to_metrics_fixture()?.validate()?;` (this also covers the tab rule and
  the cluster-sum overflow check). Alternatively move the tab rule into a shared helper
  called by both validators.

### F-AR-003 - `FamilyTable::family` contradicts its documented overlap rule

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/fallback.rs:178-192`. The doc says "With
  overlapping ranges (an unvalidated table) the range with the latest start that contains
  the char wins", but the code only inspects `ranges[position - 1]` (the latest range whose
  *start* is `<= code`) and returns `Latin` when that range does not contain the char - even
  when an earlier range does. Probe: ranges `0x100..=0x200 -> Cjk` and
  `0x180..=0x190 -> Emoji`; `family(0x1A0)` is `Latin`, the doc's rule gives `Cjk`.
- **Repro:** probe `overlap: latest containing range wins`.
- **Expected:** `Cjk` (the only containing range).
- **Actual:** `Latin`.
- **Fix:** walk back from `position - 1` while `ranges[i].0 <= code` and return the first
  range with `code <= end`, or narrow the doc to "the range with the latest start is
  consulted; if it does not contain the char the result is Latin". `validate()` makes this
  unreachable for checked tables, so the doc fix is acceptable.

### F-AR-004 - `FallbackMetrics` can return a `ShapedRun` that violates the shape contract

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/fallback.rs:394-423` sums `run.advance` in
  `f32` without checking the composite. Two family runs that are each valid can overflow:
  with a family double whose single-cluster run is `f32::MAX`, `shape("a中")` returns
  clusters `[MAX, MAX]` and `advance == inf`, so `is_valid_for("a中")` is `false`. Layout's
  `push_text_atoms` then hits its `debug_assert!(false, ...)`
  (`layout.rs:932-936`) - confirmed: `Layout::build_with_metrics` panics in a debug build.
  (Extreme magnitudes only; ordinary metrics cannot overflow.)
- **Repro:** probe `fallback shape always satisfies the shape contract` /
  `OBS fallback overflow layout: panicked = true`.
- **Expected:** `shape`/`shape_styled` always return a run satisfying
  `ShapedRun::is_valid_for(text)`.
- **Actual:** `advance = inf`, `is_valid_for = false`, debug-build panic one layer up.
- **Fix:** after the loop, if `!advance.is_finite()`, rebuild the run with the per-char
  fallback (same policy as the invalid-family branch), or check each
  `advance + run.advance` with the f64 comparison `is_valid_for` uses.

### F-AR-005 - The RTL heuristic misses bidi control characters

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/utf16.rs:380-396` lists RTL script ranges
  only. A decreasing map on `"a\u{202E}b"` (RIGHT-TO-LEFT OVERRIDE) returns
  `NotMonotonic { index: 1, previous: 1, offset: 0 }` instead of `RtlUnsupported`. The same
  happens for other bidi controls (`U+200F`, `U+202B`, `U+2067`) and RTL scripts outside the
  list (Adlam, Yezidi, Cypriot, ...). The heuristic nature is documented in the report, so
  this is a completeness nit, not a wrong-by-design claim.
- **Repro:** probe `a bidi override char is recognized as RTL`.
- **Expected:** `RtlUnsupported` for a visual-order map on text carrying an explicit RTL
  override.
- **Actual:** `NotMonotonic`.
- **Fix:** add the bidi controls (`0x200E..=0x200F`, `0x202A..=0x202E`, `0x2066..=0x2069`)
  to `is_right_to_left`, or take the run's bidi level as the report's open question 2
  suggests.

### F-AR-006 - An integral float `version` is reported as "no version"

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/replay.rs:434-444` dispatches on
  `Value::as_u64()`. JSON `{"version": 2.0, ...}` (a legal number) yields `None` and the error
  `"fixture has no version"`; `{"version": -1, ...}` and `"version": null` give the same
  misleading message instead of "unsupported version".
- **Repro:** probe `integral float version dispatches like an integer`
  (`OBS dispatch: 2.0 -> Some("fixture has no version"), ...`).
- **Expected:** `2.0` dispatches to the v2 schema (or at least an error naming the version
  value and its type).
- **Actual:** `"fixture has no version"`.
- **Fix:** match on `value.get("version")`: `Some(Value::Number(n))` -> use
  `n.as_u64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0).map(|f| f as u64))`;
  `Some(other)` -> "version must be an integer, got {other}"; `None` -> "fixture has no
  version".

### F-AR-007 - `Utf16MetricsFixture::shaped`/`to_metrics_fixture` silently truncate mismatched arrays

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/replay.rs:277-294` zips `clusters_utf16`
  with `advances`, so unequal lengths are silently truncated; `to_metrics_fixture`
  (`replay.rs:364-384`) inherits it. Probe: `v2("ab", vec![0, 1], vec![8.0])` ->
  `validate()` errors (`"2 cluster offsets but 1 advances"`) but `shaped()` returns
  `Ok(advance 8.0)` and `to_metrics_fixture()` returns `Ok` with one cluster. The
  `ReplayMetrics` entry points validate first, so replay itself is safe; only the public
  helpers are.
- **Repro:** probe `a mismatched v2 fixture never silently truncates`.
- **Expected:** both helpers return `Err` for unequal parallel arrays.
- **Actual:** both return `Ok`, dropping the extra offset.
- **Fix:** in `shaped()`, check the lengths first and return a `ReplayError` (mirror of
  `validate`'s message); `to_metrics_fixture` then inherits the error.

### F-AR-008 - Pre-existing: `is_valid_for` (f64) accepts a run whose f32 cluster sum overflows, and layout produces `-inf`

- **Severity:** S4 (pre-existing in `metrics.rs`/`layout.rs`, not introduced by this unit)
- **Confidence:** high
- **Evidence:** `metrics.rs:312-342` deliberately checks the residual with `f64` ("the
  cluster sum may overflow f32 while the difference that matters is still exact"), but
  `layout.rs:970-986` sums the clusters in `f32` and computes `residual = total - sum`.
  Probe: `ShapedRun::from_clusters([(0..1, f32::MAX), (1..2, f32::MAX)]).with_advance(f32::MAX)`
  is accepted by `is_valid_for("ab")`, and a layout built on it has
  `lines()[0].width == -inf` and `caret_rect(2).x == -inf`. Only reachable at absurd
  magnitudes, but it shows the f32/f64 mismatch between the guard and the consumer.
- **Repro:** probe `OBS overflow run layout: width = -inf, caret at end = Some(-inf)`.
- **Expected:** a run accepted by `is_valid_for` never yields a negative or non-finite atom/line width.
- **Actual:** `-inf` line width and caret x.
- **Fix:** in `push_text_atoms`, compute the cluster sum in `f64` (as `is_valid_for` does)
  and clamp the residual so the last atom cannot go below zero, or reject such runs in
  `is_valid_for` by also requiring the f32 cluster sum to be finite.

## What held up

- **Converter (`clusters_from_utf16`) - no breaks found.** 7200 randomized cases
  (12 seeds x 600, alphabet mixing ASCII, combining marks, CJK, astral emoji, Hebrew,
  Arabic, CRLF, tabs, U+3000, flags, plane-16 text, with maps including duplicates at
  0/end, surrogate interiors, past-end offsets, decreases, reversals, missing leading
  zero and NaN/inf/negative/MAX advances) plus 26 targeted edge cases matched an
  independently written reference exactly - variant and payload (`index`, `offset`,
  `previous`, `utf16_len`, advance bits). The reference was built on `encode_utf16()`'s real
  unit vector (a surrogate interior is a high surrogate followed by a low one), not on the
  crate's own logic.
- **No panics:** `u32::MAX` offsets, empty text with a non-empty map, NaN/inf advances,
  `prefix_advance(usize::MAX)`, `tab_advance(NaN)`, `FamilyTable` with `0..=u32::MAX`,
  cache capacity 0, malformed JSON (`\u` escapes cutting a multibyte char, lone surrogate,
  raw newline, `+-`, truncated).
- **A/B seam:** `shape_styled`/`advance_styled` are bit-identical to `shape`/`advance` for
  **all 16** `ShapeStyle` combinations on both mocks (the crate tests 6), and the
  `styled_seam.rs` layout A/B (1008 pairs) is structurally sound: it compares raw bits for
  every line field, and every caret stop, so a sign-flipped zero or a one-ulp change would
  fail.
- **`CachingMetrics`:** the style is part of both keys - a style-sensitive double proves
  `shape_styled(BOLD)` and `shape` never share an entry, and `advance_styled(BOLD)` and
  `advance` never share one either; one entry per `(style, text)`; FIFO eviction across
  styles; capacity 0; clones share the cache and counters.
- **`CountingMetrics`:** counts one char per measured char through the styled hooks (no
  double count when `shape` -> `shape_styled` -> inner `shape`).
- **Fallback table:** `FamilyTable::default().family(ch) == Family::for_char(ch)` for every
  scalar value (exhaustive 0..=0x10FFFF); `validate` catches empty ranges, overlaps and
  `PastCharMax`; the fingerprint is insertion-order independent and changes with a table or
  a family metrics; segments are maximal; vertical metrics and tab stops stay the primary's
  as documented.
- **Replay:** v1/v2 dispatch including unknown, missing, string and negative versions;
  `deny_unknown_fields` both ways (a v2 doc with v1 fields and vice versa fail); families
  are validated per char (astral text counts chars, not units) and unknown names fail;
  empty fixture valid; trailing zero-width cluster folds and the run total is preserved;
  the end-of-run caret stays exact.
- **Scope:** `git status` agrees with the report - only `windows/crates/kern-layout/**` files
  (plus the unit's own `.swarm/units/KU-win-035/`) changed; `windows/Cargo.toml`,
  `Cargo.lock` and `kern-shell` are untouched.

## Verdict

**pass-with-findings**

No S1/S2 and no break of the converter's documented contract; every acceptance criterion is
met. The two S3 findings (F-AR-001 fallback kerning attribution, F-AR-002 v2 tab validation)
are worth fixing in this unit or the immediately following one because they make a recorded
replay or a mixed-family run silently disagree with the shaper, which is the exact class of
bug the unit exists to prevent.
