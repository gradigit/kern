# KU-win-026 technical review

Unit: KU-win-026 - Renderer R1a: stop walk, caching metrics, shaped golden, GDI polish
Role: technical reviewer (read-only; probes under `.swarm/scratch/KU-win-026/`)
Date: 2026-12-11
Base: 16bf3b7 (KU-win-025); the unit's changes are uncommitted in the working tree.

Scope reviewed: `windows/crates/kern-layout/src/{stops,layout,metrics,hit,engine,lib}.rs`,
`windows/crates/kern-layout/tests/shaping.rs`, `windows/crates/kern-view/src/{state,lib}.rs`,
`windows/crates/kern-shell/src/{app,paint,gdi,win32}.rs`,
`windows/crates/kern-shell/tests/{shaped.rs,paint_plan_golden.rs}` and the shaped golden,
`windows/Cargo.{toml,lock}`, the two `Cargo.toml`s, and
`.swarm/units/KU-win-026/{brief,plan,build/report}.md`.

## Verification performed

Environment: Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed. Logs are in
`.swarm/scratch/KU-win-026/`.

| Check | Result |
|---|---|
| `cargo test -p kern-layout --lib --test shaping` | pass (42 unit + 12 shaping tests) |
| `cargo test -p kern-shell --test paint_plan_golden --test shaped` | pass (2 + 1, 2 ignored) |
| `cargo test -p kern-view --test composition` | pass (14) |
| `cargo build --release` | pass |
| `cargo test --workspace --no-fail-fast` | pass, exit 0: **782 passed, 0 failed** (57 test binaries; the report says 58 suites, same 782 total) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass (only the pre-existing `windres` warning) |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo fmt --all -- --check` | clean |

Probes: `.swarm/scratch/KU-win-026/probe/` (a scratch crate over `kern-layout`, `kern-view`
and `kern-shell`) exercises the empty-display stop groups, a contract-legal shaped run with a
negative kerning residual, shaped find hit spans and shaped selection spans. Its output is
quoted below. The reported gate numbers of the build report reproduce exactly.

## Findings

### F-TR-001 - Find hit spans use Before x for the match end, so a match ending inside a shaped cluster loses its highlight

- Severity: medium · Confidence: high
- Evidence: `windows/crates/kern-shell/src/app.rs:1987-1989` (`let x0 = stops.x_at(start); let x1 = stops.x_at(end); if x1 > x0`); `windows/crates/kern-layout/src/stops.rs:141-158` (`x_at` is Before semantics: "the last stop at or before it"). The match end is converted with `Affinity::After` (`app.rs:1956`) but then measured with `x_at`.
- Expected: a match that covers the base of a shaped cluster but ends before its combining mark is highlighted over that cluster (the caret cannot sit inside it; a range should use After at its end).
- Actual (probe, shaped metrics with `e` + combining acute one 10 px cluster): query `"e"` on `"e\u{301}x"` produces `hits=[]` - no highlight at all - while the same query under `MockMetrics` produces `HitSpan { x: 0.0, width: 8.0 }`; query `"\u{301}"` highlights the whole 10 px cluster. The selection geometry highlights the same ranges differently (F-TR-004).
- Fix: `let x1 = stops.x_at_with(end, Affinity::After);` (keep `x_at`/Before for the start). Add a shaped find-bar scenario to the golden or to `tests/shaped.rs`; this path has no shaped test today (F-TR-010).

### F-TR-002 - `CachingMetrics` is not wired into the editor; the host still measures with bare `GdiMetrics`

- Severity: medium (scope intent, not an AC failure) · Confidence: high
- Evidence: `windows/crates/kern-shell/src/win32.rs:73` (`app: App<GdiMetrics>`), `windows/crates/kern-shell/src/lib.rs:52-54` (`PlatformMetrics = gdi::GdiMetrics`). `CachingMetrics` appears only in `kern-layout/src/metrics.rs`, its tests and the `kern-view` re-export (no construction outside tests). The report's status says "`CachingMetrics` memoizes..." without saying it is unused.
- Expected: the brief's why ("This unit makes them agree and caches measurement") suggests the running editor caches measurement.
- Actual: nothing in the host wraps its metrics, so every caret query and paint re-measures; the cache is a tested library facility only.
- Fix: either wire it (`App<CachingMetrics<GdiMetrics>>`, and decide what a DPI change does to the cache - today `set_metrics` replaces the wrapper and drops it) or state explicitly in the report that it is a library deliverable for the DirectWrite unit. Do not leave it implicit.

### F-TR-003 - Style-aware metrics gap: layout measures regular, the painter draws bold/italic variants

- Severity: medium (architectural, forward-looking) · Confidence: medium-high
- Evidence: `windows/crates/kern-shell/src/gdi.rs:9-12` (doc admits regular-only measurement), `gdi.rs:219-228` (`handle_for`/`ascent_for` per run style), `gdi.rs:568-590` (paints the variant); `windows/crates/kern-layout/src/metrics.rs:30-43` (the trait has no style input); report open question at `build/report.md:212-216`.
- Expected: the geometry the layout produces is the geometry the painter draws. A run painted with a bold/italic `HFONT` whose advances differ from the regular font is positioned at regular-font x/width.
- Actual: the variants are assumed cell-compatible. For Consolas they usually are for ASCII, but nothing verifies it, and a fallback font or a future proportional family breaks the assumption silently (the paint plan and GDI would disagree on every bold/italic run).
- Fix: add a Windows probe test comparing `GetTextExtentPoint32W` of regular/bold/italic over ASCII plus a sample of wide/combining text. If they differ, evolve the seam - e.g. `fn shape_styled(&self, text: &str, style: StyleId) -> ShapedRun` with a default that delegates to `shape`, and carry the entry's `StyleSet` on the atom; `CachingMetrics` keys must then include the style. If they agree, record the probe result in the report and keep the assumption explicit.

### F-TR-004 - Partial-cluster ranges have an inconsistent selection/hit policy

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-view/src/state.rs:1629-1661` (`selection_start_x`/`selection_end_x` use `caret_rect_with` with Before unless a widget edge is involved), `state.rs:942-945` (`normalize_in_map` snaps through the display map, which is cluster-agnostic), `state.rs:1548-1622` (`range_lines`).
- Expected: one documented rule for a range whose end falls inside a shaped cluster (either "any overlap highlights the whole cluster" or "no partial cluster is highlighted").
- Actual (probe, `e` + combining acute = one 10 px cluster): selection `0..1` paints **no** span, `1..3` paints the whole 10 px cluster, `3..4` paints 6 px. The zero-width case is then dropped by the "only a line break is selected" branch. Caret normalization cannot produce an inside-cluster position as legal, but selections built from source ranges (find, replace, external setters) can.
- Fix: decide the policy and implement it in one place - e.g. normalize range ends through `LineStops` (start: Before, end: After) like F-TR-001 - and add unit tests with a combining cluster for selection and find spans.

### F-TR-005 - The stop walk is materialized per query, and skips to the visual line linearly

- Severity: low-medium (performance) · Confidence: high
- Evidence: `windows/crates/kern-layout/src/stops.rs:84-124` (`from_atoms` allocates and walks from the first atom of the display line, `continue`-ing past earlier visual lines), `layout.rs:330-349`, `engine.rs:1524-1543`, `hit.rs:187-206` (every `caret_rect`/`offset_at_point` builds a `LineStops`), `state.rs:371`, `app.rs:1955` and `app.rs:2094` (`hit_spans` and `line_runs` each build one per line per frame).
- Expected: geometry reused like the atoms it comes from.
- Actual: the atoms are cached but the walk, its `Vec`, and `segments()`'s `Vec` are rebuilt for every query. For a display line wrapped into k visual lines, the k-th line walks all preceding atoms (O(k) per line, O(k²) per display line) - inherited from the old `walk_line_stops`, but the new code adds allocation and normalization on every caret query. `x_at_with` also does a linear `any` before the binary search (`stops.rs:165-174`).
- Fix: start the walk at `atoms.partition_point(|a| a.display.start < line.display.start)` and cache `Rc<LineStops>` per visual line next to `AtomCache` (cleared when the slot is re-wrapped), or compute the stops once per line in `paint_plan` and pass them to `line_runs` and `hit_spans`. The report already lists this as an open question; it is the one place where the "single source of truth" costs more than the old path.

### F-TR-006 - A line with an empty display range produces one `Both` stop at the largest preimage

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/stops.rs:105-111` (the walk breaks as soon as `atom.display.start >= line.display.end`), `stops.rs:120` (final push of `line.source.end`), `stops.rs:243-291` (`normalize` only makes a Before/After pair from multiple raw sources). Probe: a fence line `src=0..4 disp=0..0` yields `[LineStop { source: 4, display: 0, x: 0.0, affinity: Both }]`.
- Expected: per the module contract (`stops.rs:10-14`, `23-28`), `source_at(0, Before)` is the smallest preimage (0) and After the largest (4).
- Actual: `Both(source 4)` answers Before with 4. Every source offset of the line maps to display 0, so the walk has lost the first preimage. Affected: every hidden-only line (fence markers, `---`, reference definitions) and bare break lines. Nothing in production calls `source_at` today, but it is public API with a documented contract.
- Fix: seed `raw` with `(line.source.start, line.display.start, 0.0)` before the atom loop; `normalize` collapses it with the first atom on normal lines and gives the correct pair on empty ones. Add a unit test on a fence line.

### F-TR-007 - A contract-legal shaped run can make the last atom's advance negative and the stop x non-monotone

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/layout.rs:860-876` (`residual = total - sum` is added to the last cluster); `windows/crates/kern-layout/src/metrics.rs:210-229` (`is_valid_for` requires non-negative clusters and total, not `total >= sum - last.advance`).
- Expected: pen x never moves backwards when the caret moves right.
- Actual (probe): `ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0)]).with_advance(1.0)` is valid; the line width is 1 and the stops are `x = 0, 8, 1`. `nearest_display` still works but a caret at display 2 sits left of display 1.
- Fix: reject such runs in `is_valid_for` (require the residual not to exceed the last cluster) or distribute a negative residual so no atom becomes negative; document the choice. Add a unit test.

### F-TR-008 - The GDI ASCII fast path assumes `tmAveCharWidth` is the real cell advance

- Severity: low (type-checked only) · Confidence: medium
- Evidence: `windows/crates/kern-shell/src/gdi.rs:275-279` (ASCII returns `char_width`; non-ASCII goes through `GetTextExtentPoint32W`), `gdi.rs:203-211`.
- Expected: measure and paint agree for every char. If the Consolas face is missing and the font mapper substitutes a non-fixed-pitch family, the average width is not the per-char width, so ASCII is measured with one number while GDI draws another (and non-ASCII is measured exactly).
- Actual: no verification that the selected font is fixed pitch.
- Fix: check `tmPitchAndFamily & TMPF_FIXED_PITCH == 0` (or that `tmAveCharWidth == tmMaxCharWidth`) and fall back to `GetTextExtentPoint32W` otherwise - cheap once `CachingMetrics` is wired (F-TR-002).

### F-TR-009 - GDI still draws runs as unshaped `TextOutW`; a shaped plan is only as good as the glyph advances GDI chooses

- Severity: low (forward-looking) · Confidence: high
- Evidence: `windows/crates/kern-shell/src/gdi.rs:583-590` (one `TextOutW` per run at `run.x`), `windows/crates/kern-shell/src/paint.rs:92-103` (the run carries the layout width), `gdi.rs:568-590` (tabs are drawn as text).
- Expected: the painter consumes the shaped geometry it is given.
- Actual: GDI advances glyphs with its own (unshaped) rules inside a run. With `GdiMetrics` today the layout is per-char, so they agree; once a DirectWrite-backed `TextMetrics` produces clusters and kerning, run x positions stay correct but glyphs inside a run can drift from the plan. Tabs are passed to `TextOutW` as `'\t'`, whose GDI advance is not the layout's tab stop (the next run is still positioned absolutely, so only the tab's own rendering and same-run text after it are off).
- Fix: state this explicitly in the report's validation split (GDI remains unshaped), and split a run at tabs (draw spaces up to the stop) or draw per segment when a shaper-backed painter arrives.

### F-TR-010 - Test independence and shaped coverage gaps

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/tests/shaping.rs:398-421` (the "caret x is the walk's x" assertion compares `caret_rect_with`, which is itself `LineStops::from_atoms` via `hit.rs:194`, with `stops.x_at_with`); `shaping.rs:316-354` (the 3.8 MB fixture runs only `MockMetrics::monospace`, i.e. per-char clusters); `windows/crates/kern-shell/tests/shaped.rs:179-182` (`if let (Some(caret), Some(rect))` silently skips the caret check when either side is missing); `shaped.rs:149` (exact `stop.x == run.x - line.x` equality holds only while `line.x == 0`).
- Expected: the differential test is an oracle for the stop walk, not a restatement of it.
- Actual: the x assertion is circular (it still validates display-offset resolution and line ownership); the fixture never exercises shaped clusters; the shaped caret assertion can silently do nothing; find hit spans are not covered under shaped metrics (F-TR-001 hides there).
- Fix: add a genuinely independent per-char oracle for `MockMetrics` (walk the display entries and sum advances, tabs at the pen) and compare caret x to it; run the shaped double over a slice of the fixture; `assert!(caret.is_some() && rect.is_some())` before comparing; add a shaped find-bar scenario.

### F-TR-011 - GDI degenerate metrics: only height is guarded, and a failed font re-creation at a DPI change is ignored

- Severity: low (type-checked only) · Confidence: high
- Evidence: `windows/crates/kern-shell/src/gdi.rs:203-211` (`line_height` is guarded, `char_width`/`ascent` are not: a failed `GetTextMetricsW` gives 0 width for all ASCII and 0 ascent), `gdi.rs:186-189` (failure recorded as a default `TEXTMETRICW`), `windows/crates/kern-shell/src/win32.rs:336-343` (`if let Some(font) = GdiFont::new(hwnd)` - on failure the app keeps the old metrics while `Event::DpiChanged` still records the new DPI).
- Expected: the report's "failed `GetTextMetricsW` is clamped ... instead of collapsing the editor" covers the degenerate case.
- Actual: only the vertical dimension is guarded; a font that fails to re-create leaves stale metrics silently.
- Fix: guard `char_width`/`ascent` (fall back to a measured value or the mock), and report or retain the old font explicitly when `GdiFont::new` fails in `WM_DPICHANGED`.

### F-TR-012 - The cache is valid only if the wrapped metrics never changes what it measures, which the docs do not state

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/metrics.rs:578-593` (docs promise "a hit returns a value identical to what the inner metrics would compute"), `metrics.rs:658-666` (`Clone` shares the cache but clones the inner).
- Expected: the invariant that makes the exact-key cache sound is documented and enforced.
- Actual: an `M` with interior mutability (or a `Clone` that measures differently) makes shared-cache hits stale. `GdiMetrics` and `MockMetrics` are immutable, so nothing is wrong today.
- Fix: document "M must be immutable and its clones must measure identically for the life of the cache", or fold `inner.fingerprint()` into the cache identity. This also answers the `(u64, char)` key question: the plain key is sound only under that invariant.

### F-TR-013 - Report names the counting wrapper in the wrong order

- Severity: nit · Confidence: high
- Evidence: `build/report.md:86-87` ("measures zero chars through `CountingMetrics<CachingMetrics<_>>`") vs `windows/crates/kern-layout/src/metrics.rs:1052-1053` (`CachingMetrics::new(counted.clone())`, i.e. `CachingMetrics<CountingMetrics<M>>`).
- Expected: the claim names the type that actually proves it - the counter must be inside the cache to count misses.
- Actual: the reversed composition would count hits too and could not show zero.
- Fix: swap the names in the report.

### F-TR-014 - `testkit` public surface: acceptable, but the replay module doc is stale

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-layout/Cargo.toml:9-19`, `windows/crates/kern-layout/src/lib.rs:47-51,65-68`, `windows/crates/kern-shell/Cargo.toml:14-17`, `windows/crates/kern-layout/src/replay.rs:3-5` ("never part of a consumer's build").
- Assessment: a default-off, documented feature is acceptable for a workspace-internal crate: `ReplayMetrics` is needed by `kern-shell`'s integration test, which cannot reach a `#[cfg(test)]` module of another crate, and a separate testkit crate would add a workspace member for one module. It does not reach a release build (`cargo build --release` does not build dev-dependencies). Alternatives worth a sentence in the report: a `kern-testkit` crate, or moving the golden's replay into `kern-shell/tests/common`.
- Actual: the module doc still says it is never part of a consumer's build, which the feature makes false; the `testkit` feature is not documented in the crate docs.
- Fix: update the module doc to "compiled for this crate's tests and, through the `testkit` feature, for consumer test harnesses" and document the feature in `lib.rs`.

### F-TR-015 - `MetricsFixture` accepts a tab inside a multi-char cluster

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-layout/src/replay.rs:150-194` (`validate` only calls `is_valid_for`), `metrics.rs:114-121` (the shape contract says tabs are never part of a multi-char cluster), `layout.rs:837-859` (layout splits such a cluster and discards the recorded run total).
- Expected: an invalid recording fails loudly.
- Actual: it is accepted, then silently re-measured per char with no residual.
- Fix: reject `self.text[cluster.start..cluster.end].contains('\t')` for clusters longer than one char in `validate`.

### F-TR-016 - Golden line endings: the documented CRLF risk does not actually fail the test

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-shell/tests/paint_plan_golden.rs:298-328`; no `.gitattributes` in the repo. `str::lines()` strips a trailing `\r` of a `\r\n` terminator, so a CRLF-materialized golden fails only the byte-equality fast path, then matches line by line and passes.
- Expected: the report's limitation (`build/report.md:226-229`) says the comparison "reads the checked-in file verbatim" and a Windows checkout would change it.
- Actual: the comparison is CRLF-tolerant (the fast path is lost, not the test). The fixture inputs are normalized in code (`paint_plan_golden.rs:97-101`, `shaping.rs:299-310`).
- Fix: no code change needed; either drop or soften the limitation, and add a `windows/.gitattributes` (`*.golden -text` or `eol=lf`) when scope allows so the fast path survives.

## Strengths

- **The stop walk is a faithful extraction, not a rewrite.** The diff replaces `walk_line_stops` with `LineStops::from_atoms` and keeps the same start/skip/break rules and the same Before/After query semantics; the mock paint-plan golden was not regenerated and still passes, which independently shows `line_runs` reproduces the old per-entry output on the fixture.
- **One geometry source is real.** Hit testing (`hit.rs:187-206`), the shell paint plan (`app.rs:2094`), find spans (`app.rs:1955`) and IME composition (`state.rs:371`) all read the same walk; the private per-entry stop table and the per-char composition width are gone. `text_advance` applies the same cluster/tab/residual rules to the overlay.
- **The shaped golden is small and readable** (15 lines), locks the exact numbers (two-unit cluster, -1 kerning residual, widget 24, tab 64, selection 20, composition x/width), and its regeneration is doubly gated (`#[ignore]` plus `KERN_REGENERATE_GOLDEN=1`, tmp+rename).
- **The cache design is honest about its trade-offs.** Exact keys (no digest), FIFO with a configurable bound and a `0`-disable, counters, shared clones, documented `!Sync`, and a test that proves a second full layout measures zero chars through the inner counter.
- **Good progressive coverage:** unit stops tests (hidden runs, shaped clusters, segment tiling), a 3.8 MB fixture consistency test, seeded Markdown documents, a view-vs-whole-layout equality test, a seeded shaped shell test, and a shaped composition test.
- **The GDI object lifetimes read correctly:** `FontInner` restores the previous object before deleting its fonts and DC; `BackBuffer` restores the original bitmap before deleting it and deletes the memory DC in `Drop`; `GdiBrushes` creates once and deletes once; paint state is saved/restored and the clip is bounded by the plan.
- **The report is thorough and mostly accurate**, with an explicit headless-vs-Windows validation split and four honest open questions. The gates reproduce exactly (782 tests, host and GNU clippy, GNU check, fmt).
- **All six ACs are met** as written: release build, GNU check, the listed tests, clippy/fmt, and no tracked file outside OWN scope (`.swarm/program.md` and `windows/BRING-UP.md` are pre-existing/attributed elsewhere).

## Verdict

**APPROVE WITH CHANGES.**

The stop walk is the right single source of truth and the default-path behavior is preserved; the shaped golden and the cache tests are solid. Before this is relied on as the shaped renderer:

- fix F-TR-001 (one-line affinity fix plus a shaped find test) and F-TR-006 (one-line seed);
- decide F-TR-002 (is the cache meant to be wired, or a library deliverable?), F-TR-003 (probe the variants and evolve the seam if needed), F-TR-004 (partial-cluster policy) and F-TR-005 (cache the walk or document the cost);
- correct the report/module docs in F-TR-013/F-TR-014.

F-TR-007 through F-TR-012 are hardening items for the DirectWrite unit; F-TR-015/F-TR-016 are optional cleanup.
