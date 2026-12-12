# KU-win-035 technical review - DirectWrite pure half

Reviewer: technical reviewer subagent. Read-only over the repository; no repo file was
modified. Scratch probes live under `.swarm/scratch/KU-win-035/technical-reviewer/`.

Method: read `metrics.rs`, `utf16.rs`, `fallback.rs`, `replay.rs`, `layout.rs`, the
engine's metrics surface, `tests/styled_seam.rs`, the unit brief/plan/build report and
KU-win-034's refinement ideas. Ran `cargo test -p kern-layout` (76 lib tests, all
integration tests including `styled_seam`, 1 doc test), `cargo clippy -p kern-layout
--all-targets -- -D warnings` on the host and the GNU target, `cargo check --workspace
--target x86_64-pc-windows-gnu`, `cargo fmt --all -- --check` and `cargo check -p
kern-layout --features testkit`; all green. The full-workspace test log in the build
report was spot-checked (73 result lines: 1113 passed, 0 failed, 4 ignored - matches the
report) rather than re-run. Scratch probes exercised the converter, `FamilyTable`,
`CachingMetrics` and the replay path through the public API.

## Answers to the review questions

- **API / seam for a DWrite adapter**: the shape is right - one run in, `ShapedRun`
  out, exact keys, composition through `FallbackMetrics`. But it is *dormant*: layout
  never passes a style and there is no `StyleSet` bridge (F-TR-001), it has no bidi
  direction input (F-TR-002), and vertical metrics/tab stops are styleless (F-TR-006).
- **Converter contract**: boundary mapping, surrogate classification, merge and
  trailing fold are correct and tile by construction; `u32` in / `usize` out matches
  DWrite and is documented. The error order is under-specified (F-TR-008), advances
  with no owning cluster are dropped, and the total sum is unbounded (F-TR-007).
- **CachingMetrics key change**: complete and correct (style in both caches, no digest
  key, a miss calls `inner.shape_styled`). Memory/eviction is the weak part (F-TR-009).
- **Replay**: serde over a hand-written parser is the right call (existing optional
  dependency, no `Cargo.toml` change); version dispatch and `deny_unknown_fields` are
  sound. Provenance is missing (F-TR-003) and v2 validation is weaker than v1's
  (F-TR-005).
- **RTL heuristic**: acceptable *as an error-variant heuristic* (both outcomes are
  errors, never wrong ranges), but it is not a contract a real adapter can use; it
  should take a bidi level (F-TR-002).
- **Fallback table**: sound composition and fingerprinting; the family set is closed
  and the overlap rule is mis-documented (F-TR-011).
- **Tests**: the A/B evidence is strong (bitwise unit matrix + 1008 layout pairs + the
  pre-change wrap golden). The randomized converter oracles the implementation's own
  policy (F-TR-010).
- **Docs/report**: honest and unusually complete; two claims need correction - the
  "kern-shell needed no change" line (F-TR-004) and the ignored-test characterization
  (F-TR-012).

## Findings

### F-TR-001 - medium - confidence high - The style seam has no consumer in layout and no `StyleSet` bridge

- Evidence: `windows/crates/kern-layout/src/layout.rs:849` matches `DisplayKind::Text { .. }`
  and discards `styles`; `layout.rs:932` calls `metrics.shape(text)`; a grep finds no
  `shape_styled`/`advance_styled`/`ShapeStyle` in `layout.rs`, `engine.rs`, `hit.rs` or
  `stops.rs`; `windows/crates/kern-layout/src/metrics.rs:19-77` has no constructor from
  `kern_core::StyleSet` (`windows/crates/kern-core/src/decoration.rs:101`);
  `.swarm/units/KU-win-035/build/report.md:239-241` declares the limitation.
- Expected: the style the display map already carries reaches measurement, and there is
  a documented `StyleSet -> ShapeStyle` mapping (KU-win-034 ideas 1.1; its acceptance
  wants a `StyledMockMetrics` proving wrapping, caret stops and hit testing consume the
  style).
- Actual: style is dropped before shaping. The seam is only exercised by tests that call
  it directly, or by a wrapper whose styled hooks delegate to the plain ones. A DWrite
  backend that overrides only `shape_styled` would never be called by layout.
- Fix: add `ShapeStyle::from_set(StyleSet)` (plus a block base from `BlockKind`; CODE
  wins, then STRONG|EMPHASIS; LINK/MARKER/STRIKETHROUGH are paint) and thread it through
  `display_line_atoms -> push_text_atoms` and the fallback/tab advance paths. Add one
  style-varying `StyledMockMetrics` test (bold wraps earlier; caret and
  `offset_at_point` agree) and keep `REGULAR` as the A/B gate.

### F-TR-002 - medium - confidence high - No bidi direction input; RTL runs are rejected and the heuristic cannot scale

- Evidence: `windows/crates/kern-layout/src/utf16.rs:207-210` (signature takes only the
  map and text); `utf16.rs:249-263` (a decrease becomes `RtlUnsupported` when
  `text.chars().any(is_right_to_left)`); `utf16.rs:371-396` (hardcoded script ranges);
  `.swarm/units/KU-win-035/build/report.md:147-150,262-264`.
- Expected: DirectWrite reports glyph clusters in visual order for RTL runs, so the
  adapter needs the run's bidi level (or an explicit direction) to reverse or tag them;
  the text heuristic should be a fallback, and the script list should come from
  `unicode-bidi`/`unicode-script` when bidi is real work.
- Actual: there is no direction parameter. A real DWrite RTL run (decreasing map) is
  rejected as `RtlUnsupported`; a single RTL char anywhere makes any decrease "RTL";
  the list misses many RTL scripts (Adlam, Hanifi Rohingya, Yezidi, Old Hungarian,
  Sogdian, Chorasmian, Nabataean, Palmyrene, Hatran, Mende Kikakui, Arabic Extended-B/C,
  ...).
- Fix: add an options/direction argument now so the API does not churn later, e.g.
  `clusters_from_utf16_with(map, text, Option<u8>)` with the current function delegating
  `None`; when a level is known, reverse visual-order entries into logical order (or
  return a tagged visual-order result). At minimum document that the adapter must pass
  logical-order maps, and replace the range list when bidi lands.

### F-TR-003 - medium - confidence high - v2 fixtures carry no provenance or reproducibility fields

- Evidence: `windows/crates/kern-layout/src/replay.rs:132-159` (the v2 fields);
  `.swarm/units/KU-win-035/build/report.md:233-236,253-254`; KU-win-034 refinement ideas
  lines 102-107 recommended a `source: synthetic | recorded` field precisely because
  synthetic fixtures encode our assumptions about DWrite.
- Expected: a checked-in fixture says whether it is an observation or an assumption,
  and ideally records the font family/size/DPI, the bidi/script context and the run
  total, so a Windows recording cannot be confused with a guess.
- Actual: only text, cluster starts, advances, family names, breaks and one vertical
  pair. No `source`, no font identity, no style, no run total, no place to keep the raw
  map when conversion fails. Because `deny_unknown_fields` is on, adding any of these
  later is a schema-version bump.
- Fix: decide now and add at least optional `source` (default `synthetic`) plus a font
  block; the unit's refinement sketch (a v3 with `runs` keyed by style+text and
  `raw_on_error`) is a reasonable target. At minimum record `source` before the first
  real recording.

### F-TR-004 - medium - confidence high - `TabbedMetrics` drops the styled hooks, so the seam dies in the real host stack

- Evidence: `windows/crates/kern-shell/src/metrics.rs:79-137` overrides `advance`
  (line 80) and `shape` (line 124) but defines neither `advance_styled` nor
  `shape_styled`; `windows/crates/kern-shell/src/lib.rs:79` makes
  `PlatformMetrics = TabbedMetrics<CachingMetrics<GdiMetrics>>`; `win32.rs:749` builds
  that stack. `.swarm/units/KU-win-035/build/report.md:30-32` says kern-shell needed no
  metrics wiring change.
- Expected: a wrapper forwards the styled pair to its base; otherwise the outermost
  wrapper in the real stack measures regular before the cache or the backend is reached.
- Actual: `TabbedMetrics::shape_styled` is the default, i.e. `TabbedMetrics::shape` =
  `base.shape`; `advance_styled` is the default, i.e. `base.advance`. A style-aware
  backend wrapped in it is silently measured regular.
- Fix: forward both hooks (`self.base.advance_styled(ch, style)`,
  `self.base.shape_styled(text, style)`) with a test wrapping a style-sensitive base in
  `TabbedMetrics`, and correct that report sentence.

### F-TR-005 - low - confidence high - v2 validation is weaker than v1's for tab-spanning clusters

- Evidence: the v1 tab rule is at `windows/crates/kern-layout/src/replay.rs:234-241`;
  v2 `validate` (`replay.rs:308-360`) has no tab check; `to_metrics_fixture`
  (`replay.rs:364-384`) does not validate its output and `from_utf16_fixture`
  (`replay.rs:422-431`) stores it directly. Probe: a v2 fixture `"a\tb"` with
  `clusters_utf16 [0, 2]` and `advances [10.0, 8.0]` gives v2 `validate = Ok(())`, the
  converted v1 fixture gives `Err("a tab must be its own cluster, never inside a
  multi-char one")`, and `from_utf16_fixture` accepts it.
- Expected: a v2 fixture that converts to a v1 fixture `ReplayMetrics::new` rejects is
  rejected too - or the v1 rule is obsolete and should be removed.
- Actual: the replay is accepted; layout then splits the tab cluster and discards the
  recorded advance, so replay silently differs from the recording.
- Fix: run `MetricsFixture::validate` in `to_metrics_fixture`/`from_utf16_fixture` (or
  duplicate the tab rule in v2) and add the test.

### F-TR-006 - low - confidence high - Styled hooks are not composition-closed; vertical metrics and tab stops are styleless

- Evidence: `windows/crates/kern-layout/src/metrics.rs:208-225` (default `shape` folds
  `self.advance(ch)`), `:162-168` (`run_advance`), `:129-138` (`tab_advance`), `:110-112`
  (`advance_styled`). Probe: an `advance_styled`-only backend gives
  `advance_styled('a', BOLD) = 1` while `shape("a").advance = 8`. The report documents
  the `shape_styled` half at lines 242-245.
- Expected: if `advance` means "the regular style", the default `shape`/`run_advance`/
  `tab_advance` should measure through `advance_styled(ch, REGULAR)` so an
  `advance_styled` override is never bypassed. `line_height`/`ascent` should either be
  declared regular-only by decision or grow defaulted styled hooks.
- Actual: the default shape bypasses `advance_styled`; `line_height`/`ascent` take no
  style and `FallbackMetrics` uses the primary's for every family; tab stops use
  `advance(' ')`.
- Fix: route the default folds through `advance_styled(REGULAR)` (behavior-identical
  for every existing backend) and either record "one line height per layout" as final
  or add `line_height_styled`/`ascent_styled` later.

### F-TR-007 - low - confidence high - Converter edge contracts: advances dropped with no owner; total sum can overflow

- Evidence: `windows/crates/kern-layout/src/utf16.rs:316-327` folds only into an
  existing cluster; `utf16.rs:309-314` checks only per-group overflow. Probes:
  `clusters_from_utf16([(0, 4.0)], "")` returns `Ok([])` (4.0 lost), and
  `clusters_from_utf16([(0, MAX), (1, MAX)], "ab")` returns two finite clusters whose
  f32 sum is `inf`.
- Expected: an advance with no owning cluster is an error (or a documented drop), and
  the returned clusters' total is finite - `Utf16MetricsFixture::shaped` relies on
  `is_valid_for` to catch the overflow, but a direct caller has no such check.
- Actual: silent drop and an unbounded total.
- Fix: error on a zero-width group with no previous cluster (or document and test the
  drop), and fold a running total in the merge loop, returning `InvalidAdvance` on
  overflow.

### F-TR-008 - low - confidence medium - Error-ordering contract is ambiguous, and the report's table overstates it

- Evidence: doc `windows/crates/kern-layout/src/utf16.rs:181-188`; implementation phases
  `utf16.rs:225-296`; report table `.swarm/units/KU-win-035/build/report.md:135-145`.
  Probe: text `"🙂"` with map `[(1, 8.0), (3, 8.0)]` returns
  `InsideSurrogate { index: 0 }`, while the table lists `OutOfRange` before
  `InsideSurrogate` and entry 1 is out of range.
- Expected: one precise rule callers and tests can rely on.
- Actual: per-entry priority among range/boundary/monotonic, then global tiling, then
  global advances; the prose mixes "first offending entry" with a category list.
- Fix: document the hybrid rule exactly (or implement strict category priority with
  separate passes) and add explicit ordering cases to the tests.

### F-TR-009 - low - confidence high - `CachingMetrics` memory and eviction

- Evidence: `windows/crates/kern-layout/src/metrics.rs:689-707` (two-level map plus FIFO
  order), `metrics.rs:875-905` (the text is cloned into both the map key and the order
  queue); `.swarm/units/KU-win-035/build/report.md:253-256` acknowledges FIFO across
  styles.
- Expected: bounded memory and a style-aware policy; the text should be stored once.
- Actual: every cached run stores its `String` twice; FIFO is global, so a hot regular
  run can be evicted by a cold style; the per-char map is unbounded across the 16 style
  combinations (bounded by distinct chars in practice).
- Fix: share one `Rc<str>` key between the map and the queue (or queue a token), and
  consider LRU or per-style capacity. Cross-style eviction already has a test.

### F-TR-010 - low - confidence high - The randomized converter test's reference mirrors the implementation's policy

- Evidence: `windows/crates/kern-layout/src/utf16.rs:592-728` (the reference repeats
  the same phase order, merge and fold), `utf16.rs:810-855` (the seeded test).
- Expected: the AC's "valid tiling or the specific error" is met, but a differential
  test should be independent enough to catch a policy error; this reference repeats
  the phase order, merging and folding.
- Actual: it independently verifies boundary mapping (real UTF-16 units vs the boundary
  table) and tiling invariants, not error ordering, merging or folding.
- Fix: add targeted ordering/merge cases (the probe cases above would do) or derive the
  reference from an independently written spec; keep the tiling assertions.

### F-TR-011 - low - confidence high - Fallback family set is closed, and the overlap lookup rule is not implemented

- Evidence: `windows/crates/kern-layout/src/fallback.rs:41-48` (three variants),
  `:50-66` (`name`/`from_name`), `:70-85` (Hebrew/Arabic classify Latin),
  `:182-192` (the documented overlap rule), `:211-231` (`validate` rejects overlap);
  `replay.rs:349-358` rejects any family name outside the three. Probe: overlapping
  table `[0..=100] = Cjk`, `[0x40..=0x60] = Emoji` gives `family('p') = Latin`, while
  the doc says the latest-start range *that contains the char* wins (`Cjk`).
- Expected: either the documented containing-range rule for unvalidated tables, or a
  doc saying only the latest-start range is consulted; and a way to record a real
  fallback family name (or a doc that the three names are abstract oracle classes, not
  DWrite families).
- Actual: a char contained only in an earlier range is classified Latin; a recorded
  `"Segoe UI Emoji"` cannot be stored; Hebrew/Arabic get the Latin family.
- Fix: scan backward to the first containing range (or document + validate first), and
  treat recorded family names as opaque strings mapped to the oracle only for
  comparison (or extend `Family`).

### F-TR-012 - nit - confidence high - Small report and message inaccuracies

- Evidence: `.swarm/units/KU-win-035/build/report.md:53-55` calls the 4 ignored tests
  "platform-gated"; the gate log shows they are golden regenerators
  (`regenerate_spec_golden`, `regenerate_wrap_defaults`, `regenerate_paint_plan_golden`,
  `regenerate_shaped_paint_plan_golden`). `windows/crates/kern-layout/src/utf16.rs:162-166`
  prints "advance -1 is not finite and non-negative" for a negative advance.
  `windows/crates/kern-layout/src/replay.rs:434-444` reports `{"version": 2.0, ...}` as
  "fixture has no version" because `as_u64` is `None` for a float.
- Expected: accurate characterization and messages.
- Actual: as above.
- Fix: reword the report line; say "must be finite and non-negative"; dispatch on the
  raw number and let serde report the type error (or say "version is not an integer").

## Strengths

- **Converter core is well designed.** The UTF-16 boundary table with an explicit
  surrogate-interior classification, `u32` offsets matching DirectWrite, a dedicated
  variant per failure, merge-by-equal-offset with advance summing, the trailing fold,
  and tiling by construction are all right. Hostile inputs (offset `u32::MAX`, empty
  text with a non-empty map) do not panic.
- **Strong A/B evidence for the seam.** Unit tests compare bit patterns, not float
  equality; `tests/styled_seam.rs` runs 14 documents x 6 widths x 2 mock flavours x 6
  styles = 1008 layout pairs comparing every numeric line field as bits, blocks,
  display ranges and caret stops, and the pre-change wrap golden still passes. This is
  the right gate for "defaults preserve output".
- **The sharp edge of the cache was handled.** A miss calls `inner.shape_styled`, never
  `inner.shape`; both caches key on the style; keys are exact (a digest is never the
  key); cross-style eviction and the styled-only backend both have tests.
- **Replay reuses what exists.** serde/serde_json were already optional/dev dependencies
  (`Cargo.toml`/`Cargo.lock` untouched), dispatch is on `version`, `deny_unknown_fields`
  prevents half-reads, validation re-runs the conversion, and v1 behavior is preserved.
- **Fallback composition is clean.** Per-family metrics, segment splitting with stitched
  byte ranges, merged breaks/starts, a fingerprint that folds every input and returns
  `None` rather than lying, plus a test double proving delegation and sensitivity.
- **Report honesty.** The gates reproduce (I re-ran the crate tests, clippy on both
  targets, fmt and the GNU check), the full-suite arithmetic matches the log, the
  limitations and open questions are complete and accurate, and the scope discipline is
  real: only the declared files changed; `.swarm/program.md`'s mtime predates the build
  and is the orchestrator's launch update, not the unit's.

## Verdict

**Accept with follow-ups.** The brief and every acceptance criterion are met, the gates
reproduce, and there is no blocking defect: the converter, the cache key change, replay
v2 and the fallback table are correct and well tested on this host.

The follow-ups worth scheduling before the DWrite adapter is called "thin and
mechanical": F-TR-004 (forward the styled hooks through `TabbedMetrics` - a small real
defect in the host stack), F-TR-001 (thread the existing `StyleSet` into
`push_text_atoms` and add `ShapeStyle::from_set`), F-TR-002 (decide the bidi direction
parameter now), and F-TR-003 (provenance in the fixture before the first recorded
golden). The rest are polish or contract documentation.
