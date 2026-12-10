# KU-win-026 adversarial review

Unit: KU-win-026 - Renderer R1a: stop walk, caching metrics, shaped paint golden, GDI polish
Role: adversarial reviewer (read-only on the repo; probes in `.swarm/scratch/KU-win-026/ar-probe/`)
Date: 2026-12-11
Base: HEAD `16bf3b7` (KU-win-025); the unit's changes are uncommitted in the working tree.

Severities: **S1** blocking, **S2** major, **S3** minor, **S4** note.

## How this was attacked

A standalone probe crate (`ar-probe`, path deps on the workspace crates) drives the public
API with a shaping double that joins combining marks and ZWJ sequences into clusters, gives
each cluster `4 + 2 * bytes` px, applies a cross-cluster kerning residual, breaks after wide
chars as well as whitespace, and keeps tabs position-dependent. Documents mix Markdown
markers, widgets, tabs, CRLF, ZWJ emoji, astral chars, control chars, BOM and long
unbreakable words; widths include `0`, `0.5`, `8`, `13`, `32`, `97.5`, `400` and
`+inf`; the 3.8 MB benchmark fixture is walked at two widths. The full probe suite is
`25` tests: `22` pass, `3` fail - the three failures are F-AR-001/F-AR-002 below; F-AR-003 is
demonstrated by three passing "assert the bug" tests.

## Findings

### F-AR-001 - A zero-display line loses its first source preimage: `source_at(Before)` returns the line end

- **Severity:** S3 · **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/stops.rs:105-111` breaks as soon as
  `atom.display.start >= line.display.end`; on a line whose display range is empty every atom
  starts at that offset, so none is visited. `stops.rs:120` then pushes only
  `(line.source.end, line.display.end, x)`, and `stops.rs:243-291` (`normalize`) can only pair
  sources that reached `raw`. Docs at `stops.rs:10-14` and `stops.rs:26-28` promise the first
  stop answers `Before` with the *smallest* preimage.
- **Expected:** on a hidden-only line (fence marker, reference definition, thematic
  break), `source_at(display, Before) == Some(line.source.start)` and
  `After == Some(line.source.end)`.
- **Actual:** the walk is a single `Both` stop at the line end. Probe: document
  `"```\n```\n"`, line 0 (`source 0..4`, `display 0..0`) yields
  `[LineStop { source: 4, display: 0, x: 0.0, affinity: Both }]`, so `source_at(0, Before)`
  is `Some(4)` instead of `Some(0)`.
- **Impact:** `source_at` is public API with no consumer today, so no paint is wrong; every
  source offset of such a line maps to display 0, so the walk has silently dropped the first
  one. A related scoping nit: on normal lines `source_at` is line-local, while the block's
  display map may resolve a shared boundary to a preimage of the previous line - the docs
  should say "smallest preimage *of this line*".
- **Fix:** seed `raw` with `(line.source.start, line.display.start, 0.0)` before the atom loop
  (`normalize` collapses it with the first atom on normal lines and produces the correct pair
  on empty ones), and add a unit test on a fence/definition line for both affinities.

### F-AR-002 - Find hit spans resolve the match end with `Before`, so a match ending inside a shaped cluster loses its highlight

- **Severity:** S3 · **Confidence:** high
- **Evidence:** `windows/crates/kern-shell/src/app.rs:1987-1989` -
  `let x0 = stops.x_at(start); let x1 = stops.x_at(end); if x1 > x0`. `x_at` is
  Before semantics (`stops.rs:141-158`), while the match end was converted to display with
  `Affinity::After` at `app.rs:1956`. This path is new in this unit (it now consumes the stop
  walk instead of the old per-char table).
- **Expected:** a match covering the base of a shaped cluster but ending before its
  combining mark highlights at least the covered cluster; a match entirely inside one
  cluster highlights that cluster.
- **Actual (probe, shaped metrics):** document `"cafe\u{301} and more"`, query `cafe`:
  the span is `width = 18` (c, a, f) but the `é` cluster ends at `x = 28` - the matched `e`
  is not highlighted. Document `"e\u{301}x"`, query `e`: `hits == []` - no highlight at all.
- **Fix:** `let x1 = stops.x_at_with(end, Affinity::After);` (keep Before for the start).
  Add a shaped find-bar scenario to the golden or to `tests/shaped.rs`: no shaped test
  exercises `hit_spans` today.
- **Related:** the same Before-for-the-end policy exists in the selection geometry
  (`state.rs:1629-1661`), where a selection ending inside a cluster paints short.

### F-AR-003 - A contract-legal shaped run can make a line width negative, the stop x non-monotone, and the view clamps panic

- **Severity:** S3 (S2 impact if a shaped backend reports such a total; not reachable with
  today's `GdiMetrics`, whose default shape has zero residual) · **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/src/layout.rs:860-876` puts the whole
  `total - cluster_sum` residual on the last cluster; `metrics.rs:210-229` (`is_valid_for`)
  only requires every cluster advance and the total to be finite and non-negative, so a run
  with a large negative residual is accepted. The new walk then reports decreasing x
  (`stops.rs`), and two consumers call `f32::clamp(0.0, line.width)`, which panics when
  `line.width < 0`: `windows/crates/kern-view/src/state.rs:375-376` (composition x) and
  `state.rs:1601-1602` (`range_lines`, used by selection and find geometry).
- **Expected:** for every run the documented `shape` contract accepts, pen x never moves
  backwards and a line width is never negative.
- **Actual:** minimal repro -

  ```rust
  let metrics = ShapedMockMetrics::new().with_entry(ShapedEntry::new(
      "abc",
      ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0), (2..3, 8.0)]).with_advance(1.0),
  ));
  let layout = Layout::build_with_metrics(&BlockIndex::new("abc"), 0.0, metrics);
  // line widths: [8.0, -7.0]
  // line 1 stops x: [0.0, 8.0, -7.0]
  ```

  With a 200-char run at width 0, `EditorState::selection_lines` over the document and
  `composition_paint` at the end both panic inside `clamp` (both reproduced under
  `catch_unwind`). The same text at width 120 keeps a positive line width but still walks
  backwards: line 1 is `width 45.5` with stops `[0, 6, ..., 54, 45.5]`.
- **Fix:** harden the contract and the arithmetic - require in `is_valid_for` (or in
  `push_text_atoms`) that `total >= sum - last.advance`, or distribute/clamp a negative
  residual so no atom becomes negative; independently, use `line.width.max(0.0)` in the two
  clamps. Add a unit test with a residual larger than the last cluster.

### F-AR-004 - The committed stop-walk differential tests never use a clustered (shaped) metrics

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `windows/crates/kern-layout/tests/shaping.rs:316-354`
  (`stop_walk_agrees_with_line_boxes_on_the_fixture`) uses `MockMetrics::monospace()`;
  `shaping.rs:360-427` (`stop_walk_agrees_with_line_boxes`) and `shaping.rs:431-452`
  (`view_stop_walk_matches_the_whole_layout`) use `MockMetrics::proportional()`. Both mocks
  take the default `shape`, i.e. one cluster per char - cluster starts are never exercised
  by these tests, though AC-3 names "cluster starts + break positions + affinity".
- **Expected:** the differential test that guards the walk runs at least once with
  multi-char clusters and a kerning residual.
- **Actual:** shaped walks are covered by one unit test (`stops::tests::
  a_shaped_cluster_has_no_interior_stop`), the shell's run-width test and one composition
  test; the fixture/generated differential itself is per-char only. My probe repeats those
  differentials with a shaping double and they pass, so this is a coverage gap, not a
  known defect.
- **Fix:** parameterize the differential over `MockMetrics` and a shaped double (or add a
  shaped case over a fixture slice) and keep the per-stop affinity assertions.

### F-AR-005 - The build report names the counting wrapper in the wrong nesting order

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `.swarm/units/KU-win-026/build/report.md:86-87` claims a second layout
  "measures zero chars through `CountingMetrics<CachingMetrics<_>>`", but
  `windows/crates/kern-layout/src/metrics.rs:1052-1053` builds
  `CachingMetrics::new(counted.clone())`, i.e. `CachingMetrics<CountingMetrics<M>>`.
- **Expected:** the claim names the type that proves it.
- **Actual:** with the counter outermost, `CountingMetrics::shape` counts every call before
  the cache is consulted, so the zero-chars assertion could not hold; the counter must be
  inside the cache. The test is right, the report is wrong.
- **Fix:** swap the names in the report.

## What held up

Every attack below was tried and did not break the implementation (probe names in
`ar-probe/tests/attacks.rs`):

- **Stop walk vs line boxes.** Over 30 documents x 8 widths (shaped clusters, a bounded
  kerning residual, tabs, CRLF, widgets, hidden runs, ZWJ, astral, control chars, BOM), the
  first 2000 lines of the 3.8 MB fixture at two widths, and the same documents with
  kerning that adds width: first stop is `line.display.start`, last is
  `line.display.end`, x is monotone and ends exactly at `LineBox::width`, every stop's
  source maps back to its display under its claimed affinity, every segment's source maps
  to its display range, and segments tile the content display and sum to the width. No
  disagreement.
- **LayoutView == Layout.** Identical stops for the same document at four widths, after a
  metrics change, after an edit before every block (slots move and rebase), and with
  revealed markers at four caret positions - the per-slot atom cache never returned stale
  geometry.
- **Caret x.** For every source offset and both affinities under shaped metrics,
  `caret_rect_with().x - line.x` equals the walk's `x_at_with(display, affinity)`.
- **Seeded paint plan.** 24 seeds x 3 widths: every run x is a stop x, runs are ordered,
  and run widths sum to `LineBox::width` per line (1e-3 tolerance).
- **Composition.** For every char-boundary anchor, the composition x is a stop x of the
  line it paints on, within `[0, line.width]`, and its width equals `text_advance` of the
  text from that pen.
- **CachingMetrics.** 500 random calls return bit-identical values to the wrapped metrics;
  400 random calls with a full FIFO model match hit/miss counters, `shaped_len` and
  `advance_len` exactly; capacity 0 and 1 behave (0 disables only the shaped cache);
  returned `ShapedRun`s are not aliased to the cache; a second full layout through
  `CachingMetrics<CountingMetrics<_>>` measures zero chars.
- **Goldens.** Not stale: `paint_plan_golden` and `shaped` pass on the current tree; the
  regeneration tests are `#[ignore]`d and `write_golden` refuses without
  `KERN_REGENERATE_GOLDEN=1`. The pre-existing mock golden was not regenerated, which shows
  the stop-walk-backed `line_runs` reproduces the old output on `readme-showcase.md`.
- **GDI geometry helpers.** `scale_for_dpi` matches an exact MulDiv reference (round half
  away from zero, sign preserved) over 9 DPIs x 8 pixel values; `baseline_top` always
  satisfies `top + ascent == line_y + baseline`; `guarded_height` maps every non-positive
  value to 1.0.
- **Degenerate inputs.** Empty document, `NaN`/negative/`+inf` width, zero line height, and
  a `f32::MAX` shaped advance: no panic, the walk stays total, hit testing clamps safely.
- **GDI/Win32 static read.** `FontInner` restores the DC's previous object before deleting
  its fonts and DC; `BackBuffer` restores and deletes its bitmap on resize and in `Drop`;
  `GdiBrushes` creates seven brushes once and deletes them once; paint state is saved,
  clipped to the plan and restored; the per-style `HFONT` used for drawing is the same
  variant whose ascent places the baseline. No defect found - but none of it ran.
- **Gates.** `cargo fmt --all -- --check` is clean, and `cargo test` for `kern-layout`,
  `kern-view` and `kern-shell` passes on the current tree.

Notes: `CachingMetrics` has no production wiring (`win32.rs:73` is `App<GdiMetrics>`); that is
a scope-intent question rather than an AC failure, since AC-3 only requires the tested
wrapper. The tree also contains untracked non-OWN paths (`windows/BRING-UP.md`,
`windows/.swarm/`) that postdate the build report and cannot be attributed to this unit; the
tracked diff is within OWN scope.

## Verdict

**pass-with-findings.** The stop walk is a faithful, genuinely shared geometry source: in
all my differential probes it agrees exactly with the line boxes, the incremental view and
the paint plan, and the cache returns exact values with exact counters. No blocking defect.
The findings are edge-case correctness (F-AR-001, F-AR-002, F-AR-003), one coverage gap
(F-AR-004) and one report inaccuracy (F-AR-005). F-AR-002 and F-AR-003 should be fixed before
the shaped backend lands, since both become user-visible (or panicking) exactly there.
