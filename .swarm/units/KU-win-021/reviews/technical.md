# Technical review - KU-win-021 (find bar)

Reviewer: technical subagent. Scope: `windows/crates/kern-view/src/{find,state,lib}.rs`,
`kern-view/tests/find.rs`, `windows/crates/kern-shell/src/{app,paint,gdi,win32,lib}.rs`,
`kern-shell/tests/find.rs`, and the unit record (`brief.md`, `plan.md`, `build/report.md`).
Read-only review: no repo file was modified; probes live in `.swarm/scratch/KU-win-021/`
(git-ignored).

Verified locally (from `windows/`):

- `cargo test -p kern-view -p kern-shell --no-fail-fast` -> 223 passed, 0 failed
  (kern-shell 117 + kern-view 106) - matches `build/report.md:211-218`.
- `cargo build --release`, `cargo check --workspace --target x86_64-pc-windows-gnu`,
  host and GNU-target `cargo clippy -- -D warnings`, `cargo fmt --all -- --check` - all clean;
  the report's gate claims reproduce.
- `cargo test --workspace --no-fail-fast` passed on one run; on other runs two different
  timing-budget tests failed under machine load: the known `kern-bench` `cli_contract` flake and
  `kern-core` `fixture_line_perf` (`line_queries_on_fixture_stay_within_budget`, 9.7 ms vs an
  8 ms budget). Both are pre-existing load-sensitive tests in untouched crates. The report's
  flaky-test note (`build/report.md:200-207`) is credible but names only the first.
- An exhaustive matcher probe (`.swarm/scratch/KU-win-021/exhaustive`) cross-checked
  `find_matches` against a naive char-by-char reference over 745,290 (document, query, case
  mode, cap) combinations from a targeted Unicode alphabet (`a A b é É İ i I ẞ ß 中 🙂` combining
  mark, `Σ σ ς`): no disagreement.
- Release-mode probes over the 3.8 MB `test-fixtures/native-editor-benchmark.md` and a
  synthetic 3.8 MB prose document (`.swarm/scratch/KU-win-021/{fold-perf,app-perf}`). The
  machine is shared, so absolute timings vary run to run; the ratios are stable.

## Findings

### F-TR-001 - Case-insensitive find allocates ~24 bytes per haystack byte and costs ~0.1 s per keystroke on the 3.8 MB fixture

- Severity: MEDIUM
- Confidence: HIGH (measured)
- Evidence: `windows/crates/kern-view/src/find.rs:118-126` (`case_insensitive_matches` builds
  `folded` and `origins` on every call), `find.rs:119` (`String::with_capacity(haystack.len())`),
  `find.rs:121` (`Vec::with_capacity(haystack.len())` of `(usize, usize, usize)` = 24 bytes per
  haystack byte); `windows/crates/kern-shell/src/app.rs:1091` and `app.rs:1141` (`self.state.text()`
  materializes the whole document before every query and refresh). The report's limitations
  (`build/report.md:268-293`) do not mention the cost.
- Expected: on the project's benchmark-scale document (3.8 MB is the fixture every performance
  unit uses), a find keystroke is keystroke-scale (a few ms) with no document-sized temporaries;
  `find.rs:8-10` presents the cap as the per-keystroke protection, and the cap does bound the
  match vector.
- Actual (release, measured): `find_matches` on the fixture is ~91-171 ms for `"the"`/`"e"`/
  `"zzzzzz"` case-insensitive versus ~2 ms case-sensitive; on the synthetic 3.8 MB prose document
  88 ms versus 0.77 ms. Through `App::handle(FindQueryChanged)` it is ~100 ms steady state and
  0.5-2.3 s for the first query after opening (fresh pages being faulted); `state.text()` adds
  ~1 ms warm (11 ms first call). Memory: `origins` reserves 3.79 M x 24 B ~ 91 MB (87 MiB) plus a
  3.8 MB folded copy per query; a probe holding two copies peaked at 190 MB RSS. The cap does not
  help because the fold happens before the scan.
- Fix: (a) ASCII fast path - the fixture is 99.9% ASCII, so an ASCII query over an ASCII window can
  scan bytes with `eq_ignore_ascii_case`/`memchr` and skip both allocations; (b) cache the folded
  haystack and origins in `FindState`, keyed by a document revision, so only the scan repeats;
  (c) shrink origins (`u32` offsets, sparse entries for non-ASCII) and size the capacity by chars,
  not bytes; (d) skip `state.text()` for an empty query and consider a borrowed text accessor on
  `EditorState`. The unit's own refinement notes
  (`.swarm/units/KU-win-021/refinement/ideas.md` section 2) already list most of these; the build
  report does not.

### F-TR-002 - Hit spans re-walk the whole viewport and recompute caret geometry once per match

- Severity: LOW
- Confidence: HIGH (measured; document-shape dependent)
- Evidence: `windows/crates/kern-shell/src/app.rs:1374-1410` (`hit_spans`), `app.rs:1397`
  (`self.state.range_lines(m.clone(), lines.clone())` inside the per-match loop);
  `windows/crates/kern-view/src/state.rs:1357-1414` (`range_lines` iterates every line in `lines`
  and calls `selection_start_x`/`selection_end_x`, i.e. `caret_rect_with`, for each covered line).
- Expected: hit painting cost is bounded by what is visible, not by matches x viewport lines x
  caret geometry.
- Actual: each visible match re-walks the full viewport line range and pays two caret-geometry
  calls per covered line (`caret_rect_with` measured ~70 us per call on the synthetic document).
  `paint_plan` with a one-character query on the 3.8 MB synthetic prose document measured 19.5 ms
  per frame versus 0.64 ms with the bar closed (~30x). On the fixture's first screen it is 0.38 ms
  for 135 visible matches because those lines are cheap to measure - the cost is not bounded by
  anything.
- Fix: compute hits per line instead of per match: for each visible line, binary-search the
  matches intersecting its source range and derive x/width from one per-line stop table (or
  cache `walk_line_stops` per line). A cheap first step is clamping `lines` to
  `line_at_source(m.start)..line_at_source(m.end)` per match, which removes the viewport walk.

### F-TR-003 - `FindState` cannot set the active match or continue from a position, so replace-next and search-from-caret are not expressible

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-view/src/find.rs:200-203` (`select_active` only returns
  `active_range`), `find.rs:205-223` (`set_query` resets active; `refresh` keeps it only when the
  exact range survived), `find.rs:225-257` (`next`/`prev` advance from the active index only);
  `plan.md:4` says "`select_active` applying a selection".
- Expected per the plan: a way to apply or choose the active match. For a replace-next flow, a way
  to continue from the position just replaced.
- Actual: `select_active` selects nothing (the `App` does the selection in
  `app.rs:1120-1133`), and there is no `set_active`/`next_from(offset)`. After a replacement,
  `refresh` clears the active index (the range changed), so the next `next()` restarts at match 0.
  Enter after a query change also picks the first match of the document, not the first at/after
  the caret (open question at `build/report.md:288-289`).
- Fix: add `select(index)`/`set_active(index)` and `next_from(offset)`/`prev_from(offset)` (or let
  `refresh` take an anchor offset and re-activate the first match at/after it); rename or drop
  `select_active` since `active_range` already exists.

### F-TR-004 - The match cap has no truncation signal: the strip reports a capped prefix as the whole count, and later matches are unreachable

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-view/src/find.rs:87-95` (at most `cap` ranges),
  `windows/crates/kern-shell/src/app.rs:1356-1362` (the strip carries only `match_count` and
  `active`), `windows/crates/kern-shell/src/gdi.rs:425-434` ("N matches" / "n/m"),
  `build/report.md:279-280` (acknowledged limitation).
- Expected: a user searching a common word in a large document can tell the list is truncated and
  can reach later matches.
- Actual: 10,000 matches render exactly like "all matches"; `next`/`prev` wrap inside the first
  10,000; matches past the cap are neither navigable nor painted, and `FindState` cannot report
  the exact total.
- Fix: carry `truncated: bool` (or `more`) in `FindState`/`FindStrip` and show `10000+`, or count
  matches past the cap without storing them; if navigation past the cap matters, re-search from
  the active end instead of wrapping.

### F-TR-005 - Test gaps: the app-level edit-while-open refresh, direct find events and several matcher edges are untested

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-shell/tests/find.rs:20-243`, `windows/crates/kern-view/tests/find.rs:18-207`,
  `build/report.md:130-131` (claims edit-while-open refresh), `build/report.md:161-173` (test list).
- Gaps: no app-level test that a document edit while the bar is open refreshes matches and keeps
  the active range (only `FindState::refresh` directly, `kern-view/tests/find.rs:98-111`);
  `Event::FindOpen`/`FindClose` are never sent directly (only Ctrl+F/Escape);
  `FindNext` with no matches is untested; matcher edges (empty haystack, query longer than the
  haystack, cap exactly equal to the match count) are absent; no test paints a scrolled viewport
  (matches outside it must not produce hits). The seeded randomized test
  (`kern-view/tests/find.rs:175-207`) is a real oracle but small: documents under 70 chars, cap
  under 9.
- Fix: add those cases and extend the randomized document length/cap. The exhaustive probe above
  suggests this is regression insurance rather than a bug hunt.

### F-TR-006 - The report and module docs omit the performance and memory cost of the fold

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-view/src/find.rs:19-28` (fold rationale) and `find.rs:8-10`
  (cap as per-keystroke protection), `build/report.md:268-293` (limitations).
- Expected: the limitations section names the per-query O(document) fold and the 24-byte-per-byte origins vector - the dominant cost of the feature - and the module docs state the trade-off.
- Actual: the report says only that matching is "recomputed synchronously on each query edit or
  document edit" with no magnitude, and says nothing about memory. The module docs justify the
  offset-exactness (true) without the cost. This is incompleteness, not a false claim.
- Fix: add one limitation bullet with the measured numbers and the planned mitigations, and a
  sentence in `find.rs`'s module docs.

### F-TR-007 - A match that lies only in hidden Markdown is counted but paints no hit span

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-shell/src/app.rs:1397`, `windows/crates/kern-view/src/state.rs:1393-1405`
  (a span whose x0 == x1 on a non-empty line is dropped), `build/report.md:273-275` (documents
  invisible-source selection but not the missing highlight).
- Expected: a match the strip counts is visible somewhere, or the user is told it is hidden.
- Actual: for a query matching only hidden syntax (e.g. `**` in `**bold**`) the strip counts the match but nothing is highlighted; it becomes visible only after Enter selects it and the caret reveal turns the marker into text.
- Fix: paint a thin marker or a distinct hidden-match style for collapsed spans, or filter
  hidden-only matches and say so (see `refinement/ideas.md` section 1.4 A).

## Assessment by check area

- **API.** `FindQuery`/`FindState` is a small, sensible surface, and the byte-range match
  representation is right: source UTF-8 coordinates are exactly what the caret, selection and
  display map consume, and every range is on a char boundary. The smart-case constructor is
  documented and pinned. Gaps: no active-index setter or search-from-offset (F-TR-003), no
  truncation flag (F-TR-004), `select_active` duplicates `active_range` without selecting.
  Viewport-only search is not an API feature, but it does not need to be: a caller can slice the
  haystack, and hit spans already filter to the viewport; the document-wide cap is the right
  default.
- **Matching algorithm.** Correct (exhaustive probe), O(n) time and O(n) memory with a large
  constant; the fold is a documented approximation; non-overlap and cap semantics match the
  docs. The allocation is the problem (F-TR-001).
- **App integration.** `find: Option<FindBar>` is the right shape. Viewport shrink/restore is
  careful: resize updates the remembered full height, a document switch resets to the full
  height, and `open_decoded` drops the bar. Selection restore, focus routing and key swallowing
  behave as documented. `SetFindStrip(bool)` is a reasonable state-carrying effect even though
  the Win32 host only invalidates the window (`win32.rs:539-543`) - the paint plan carries the
  strip. One note: while the query field is focused, Ctrl+Z/Y/A/C/X/V are swallowed with no
  query-side equivalent (no undo, select-all or copy in the field); acceptable for M0 but worth
  documenting.
- **Paint hits.** Geometry is correct - it reuses the selection's range-to-line oracle, maps the
  active index through the visible window, and tiles wrapped matches - but the per-match cost is
  real (F-TR-002).
- **Win32 host.** Key routing is coherent: while the bar is open the app receives keys the
  keymap would drop; `WM_CHAR` still delivers text; the control characters `TranslateMessage`
  also produces (`\r`, `\b`, `\t`, `\x1b`) are ignored by both paths, so nothing acts twice. The
  `VK_F` addition shadows nothing. Strip painting is bounded to the strip rectangle and reads
  only the paint plan. No child `EDIT` is documented in the plan and the report. Host-only code
  is type-checked, not run - stated honestly in `build/report.md:261-266`.
- **Tests.** Independent (own app per test, seeded rng, unique scratch paths), fast and
  deterministic with mock metrics; good coverage of the headless behavior; gaps in F-TR-005.
- **Docs/report.** The limitations and open questions are candid and mostly honest - a strength
  in this project - but the performance/memory story is missing (F-TR-006) and the plan's
  `select_active` wording is not reconciled (F-TR-003).

## Strengths

- The matching core is small, documented and Unicode-considered: one folded char per source
  char keeps offsets exact, and the `İ`/`ẞ`/final-sigma approximations are pinned by tests rather
  than hand-waved.
- Byte-range matches in source coordinates are the right seam: they feed `range_lines`, the
  selection and the caret with no coordinate conversion.
- `range_lines` as the shared selection/hit oracle is a good refactor - one geometry, two
  consumers - and the selection suites stayed green.
- The app integration covers the edges that usually rot: resize while open, document switch
  while open, pre-find selection restore, focus handoff between strip and editor, Escape from
  either focus, and smart-case recomputation on every query edit.
- `FindState::refresh` preserving the active match by exact range is a pragmatic choice that
  survives edits after the match.
- The Win32 changes are minimal and principled: one VK mapping, one routing condition, one
  effect arm; no matching or painting policy leaked into the host.
- Eighteen new tests, all independent; the naive reference matcher is genuinely independent of
  the folded-string algorithm; the wrap/partial-line/soft-wrap hit tests catch off-by-one
  geometry.
- Honest report: gate claims reproduce, the flaky workspace test is disclosed, and the
  limitations (fold approximation, source vs display search, cap, no `EDIT`, strip position,
  Escape policy) are listed rather than hidden.

## Verdict

**Accept with revisions.** The feature is correct and complete against the brief, and every gate
passes on this machine. The main concern is F-TR-001: case-insensitive find costs ~0.1-0.2 s per
keystroke and ~95 MB transient on the project's 3.8 MB benchmark document. The cheap fixes
(empty-query early-out, ASCII fast path, cached haystack) should land before the replace unit or
be explicitly deferred in the report. F-TR-002 is a smaller but real per-frame cost. The rest are
API polish, cap visibility, hidden-match painting and test/doc completeness.
