# Technical review - KU-win-012 (display map: source bytes <-> display UTF-16)

Reviewer: technical subagent. Scope: `windows/crates/kern-core/src/display.rs`, its wiring in
`lib.rs`, the display half of `tests/spec_conformance.rs`, the `display_map_ms` bench metric, and the
unit report. Contract baseline: KU-win-011 `refinement/ideas.md` section 2.

Verified locally:

- `cargo test -p kern-core --lib` -> 144 passed (11 display tests); `cargo test -p kern-bench`
  passes (55 bin unit tests + 7 CLI-contract tests);
  `every_spec_example_decorates_without_panicking_or_losing_an_invariant` passes and prints the
  exact `SPEC-CONFORMANCE-DISPLAY` totals quoted in the report.
- `cargo clippy -p kern-core -p kern-bench --all-targets -- -D warnings` clean; `cargo fmt --all --
  --check` clean. `RUSTDOCFLAGS="-D warnings" cargo doc -p kern-core` fails only on a pre-existing
  redundant link in `inline.rs:43`, not on `display.rs`.
- `kern-bench --runs 1 --warmup 0` reports `display_map_ms`; the saved
  `.swarm/scratch/KU-win-012/bench-final.json` (3 runs, variance gate PASS) matches every p50 in the
  report.
- An independent reviewer fuzz (`.swarm/scratch/KU-win-012/probe/src/bin/fuzz.rs`): 20,000 random
  exactly-tiling piece lists over random text (newlines, `\r`, tabs, combining marks, astral chars,
  multi-line widgets) at random `display_base`, with the expected cell table derived from the
  *pieces* rather than from `map.entries()`, found no forward/inverse mapping error. The line-table
  check in the same fuzz found F-TR-001.

## Findings

### F-TR-001 - A content `\r` before a CRLF is retracted as part of the break

- Severity: MEDIUM
- Confidence: HIGH (reproduced with real `BlockIndex` + `decorate_block` decoration)
- Evidence: `windows/crates/kern-core/src/display.rs:607-628` (retraction in `build_lines`);
  reproduced with `.swarm/scratch/KU-win-012/probe/src/bin/crlf_real.rs`.
- Expected: for `"a\r\r\nb"` the first line's content is `0..2` (`"a\r"`), matching
  `TextBuffer::line_range(0) == Some(0..2)` and the module contract "the `\r` of a CRLF is never
  content" (`display.rs:48-53`): the second `\r` is the CRLF's, the first is a lone CR and is
  ordinary content. Break source should be `"\r\n"`.
- Actual: `lines[0].content_source == 0..1`, `content_display == 0..1`, `break_kind == CrLf` but
  the bytes from `content_source.end` to `line.source.end` are `"\r\r\n"`. The retraction at
  `display.rs:613-621` fires on the last byte of the previous entry even when the break entry
  already owns its own `\r` (`"\r\r\n"` is split into a text `"\r"` entry and a `"\r\n"` break
  entry). `assert_lines` (`display.rs:748-793`) would fail on this source if it were in a test
  case; it is not.
- Fix: only retract when the break entry is a bare `\n`, e.g. `if retractable && entry.source.len()
  == 1 && pos + 1 == entry.source.start && source.as_bytes()[pos - block_start] == b'\r'`. Add
  `"a\r\r\nb"` and `"\r\r\n"` to `lines_cover_block`.

### F-TR-002 - `line_of_display` doc claim about empty hidden lines is false

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:437-452` (claim at 440-441); probe
  `.swarm/scratch/KU-win-012/probe/src/main.rs` ("hidden empty line starts [0, 1, 1]").
- Expected (per doc): "an empty line between two hidden breaks is visited".
- Actual: for `"a\n\nb"` with both breaks hidden, line starts are `[0, 1, 1]`;
  `line_of_display(1)` returns line 2, so line 1 is never returned for any display offset (the
  ropey rule picks the last line starting at the offset). The code is defensible; the sentence is
  not.
- Fix: reword to "an offset at a line start belongs to the last line starting there; an empty line
  whose successor shares its display start is reachable via `line_of_source`, not
  `line_of_display`". A renderer that uses `line_of_display` for caret up/down must know this.

### F-TR-003 - Lookups are O(log n + entry length), not O(log n)

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:454-489` (`utf16_prefix`, `source_at_prefix`
  walk the entry from its start, char by char); the entry search itself is a `partition_point`
  (`display.rs:317-323, 383-396`).
- Expected: the module's whole point is a mapping over potentially large blocks; a lookup cost
  bound should be stated. Actual: for a block that is one long `Text` entry (a plain paragraph or
  code block), every `source_to_display`/`display_to_source_with` is O(bytes before the offset) -
  worst case O(block length) per call. No doc mention and no bench covers lookups (`display_map_ms`
  times construction only).
- Fix: document the complexity, and if hit-testing ever measures hot, store per-entry checkpoints
  (every K chars: `(byte, utf16)`) or keep the `Rope`/`TextBuffer` handle and use its O(log n)
  UTF-16 index.

### F-TR-004 - Missing range and caret-validity helpers for selection / IME

- Severity: LOW
- Confidence: MEDIUM (the primitives can be composed by a view layer)
- Evidence: `windows/crates/kern-core/src/display.rs:326-417` (only point mappings);
  `display.rs:472-476` clamps a mid-surrogate offset silently.
- Expected by the brief's "selection, IME" goal: a way to map a source range to display and back
  with an explicit end affinity, and a way to know whether a display offset is a legal caret
  boundary. Actual: `display_to_source` defaults to `Before` (a footgun for range ends), there is
  no range API, no `is_caret_boundary`, and no canonical way to obtain the display string a
  DirectWrite layout consumes (entries vs `content_display` disagree about the `\r` of a visible
  CRLF).
- Fix: add `source_range_to_display(range, end: Affinity)`, `display_range_to_source(range,
  end: Affinity)`, `is_caret_boundary(display) -> bool` and a `display_text()`/documented
  reconstruction rule; state that a selection end uses `After` to include hidden markers.

### F-TR-005 - `DisplayMap::build` bypasses the KU-win-011 inline cache

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:174-179` calls `decorate_block`;
  `decorate_block_cached` exists in `decoration.rs:317-331`.
- Expected: the obvious per-block entry point should not silently re-parse every block on every
  frame when a warmed `InlineCache` is available. Actual: there is no cached display entry point;
  a renderer must know to call `decorate_block_cached` and then `from_pieces` itself. The bench
  prepares decoration outside the timer, so `display_map_ms` does not expose this cost.
- Fix: add `build_cached(cache, index, block_index, reveal, display_base)` (or document the
  `from_pieces(decorate_block_cached(..))` recipe on `build`).

### F-TR-006 - `from_pieces` documents a source-identity panic it does not check

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:191-196` (Panics: "when `source` is not the
  block's slice") vs `display.rs:203-207` (only `source.len() == block_range.len()` is asserted).
- Expected: the documented panic, or a doc that says source identity is a caller precondition.
  Actual: a different string of the same byte length is accepted and every entry then indexes the
  wrong text.
- Fix: reword the contract ("`source` must be the block slice; only its length is validated") or
  take `&BlockIndex` and slice internally.

### F-TR-007 - Out-of-range block sentinel is indistinguishable from a real empty block

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:165-173`; the ideas contract proposed
  `of_block(..) -> Option<Self>` (`ideas.md:274-279`).
- Expected: an explicit absence signal. Actual: block `0..0`, display `base..base`, no entries -
  the same shape as a genuine empty block at source 0 (`build`'s doc at `display.rs:143-152` even
  says "block and display both empty", which is only true when `display_base == 0`).
- Fix: return `Option` from `build`, or expose `is_empty()` plus the block index/id.

### F-TR-008 - `DisplayKind::Hidden` drops marker identity

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:74-86` and the mapping at
  `display.rs:243-250`; `PieceKind::Hidden { marker_of }` / `HiddenBlock { role }` are discarded
  (`decoration.rs:178-193`).
- Expected for a WYSIWYG renderer: the map refines decoration and keeps enough identity to draw
  role-specific chrome (quote bar, task checkbox, table pipe) or for diagnostics. Actual: a hidden
  run is opaque; a consumer must hold the original pieces alongside the map. Note the ideas
  contract had the same unit variant (`ideas.md:237-244`), so this is a design question, not a
  deviation.
- Fix: carry an optional marker/role (or a piece index) in the hidden variant, or document that
  `DisplayMap` is offsets-only and the renderer walks `DecorationPiece`s in parallel.

### F-TR-009 - Per-entry memory and per-map source copy

- Severity: LOW
- Confidence: HIGH
- Evidence: measured in `.swarm/scratch/KU-win-012/probe/src/main.rs`:
  `DisplayEntry` = 112 B, `DisplayKind` = 80 B, `DisplayLine` = 72 B, `DisplayMap` = 104 B; the block
  source is copied into every map (`display.rs:136, 271`), and every entry pays for the largest
  `DisplayKind` variant (`WidgetKind` with three `String`s) even when it is text.
- Expected: a viewport of maps stays small. Actual: ~112 B/entry plus a full copy of each block's
  text; a 200-block viewport with 20 entries/block is ~450 KB plus the source copies, rebuilt per
  frame. The report acknowledges the source copy and widget clone (`build/report.md:135-136`).
- Fix: `Box<WidgetKind>` (or an `Arc` to the parse's payload) to shrink `DisplayKind`; accept
  `Arc<str>` or a rope range for the source. Not blocking.

### F-TR-010 - Coverage gaps in tests and the corpus sweep

- Severity: LOW
- Confidence: HIGH
- Evidence: `windows/crates/kern-core/src/display.rs:668-1386`; corpus stats at
  `build/report.md:94-105`.
- Gaps: `line_starts` (`display.rs:308-310`) has no test; the out-of-range `build` path
  (`display.rs:165-173`) and the `from_pieces` panic paths (`display.rs:191-196`) are untested (no
  `#[should_panic]`); the generated differential documents (`display.rs:1187-1221`) contain no
  tabs; the pinned corpora contain 25 tabs but zero `\r` (verified), so the corpus sweep never
  exercises `LineBreak::CrLf` or a `LineBreak::None` line (every spec example ends in `\n`); the
  `"\r\r\n"` case of F-TR-001 is absent everywhere; the naive oracle derives its cell table from
  `map.entries()` (`display.rs:1247-1282`), so it validates the mapping but not the entry
  partition or line segmentation (a swallowed `\n` inside a `Text` entry would still pass
  `assert_lines`).
- Fix: add the missing cases (`line_starts`, out-of-range block, `should_panic` tiling cases,
  `"a\r\r\nb"`, a tab in a generated document, a corpus-level CRLF document); derive the oracle
  from the pieces in at least one test.

### F-TR-011 - `.swarm/program.md` is modified outside the unit's OWN scope

- Severity: LOW
- Confidence: MEDIUM (attribution unclear)
- Evidence: `git status` shows `M .swarm/program.md`; the diff adds the KU-win-012 "in progress"
  row and the KU-win-011 accept commit. `build/report.md:3` claims no file outside OWN scope
  changed.
- Expected (AC-5): only `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/**`,
  `.swarm/units/KU-win-012/build/**`. Actual: program state also changed.
- Fix: confirm this is orchestrator bookkeeping (most likely) and note it in the report, or revert
  it if the builder wrote it.

## Assessment by check area

- **API design.** `DisplayMap`/`DisplayEntry`/`DisplayKind`/`DisplayLine`/`LineBreak`/`Affinity`
  are coherent and documented; `build`/`build_at`/`from_pieces` cover index-driven and pure use, and
  `entry_at_source`, `line_of_source`, `line_of_display`, `line_starts` cover the point queries.
  For DirectWrite the point mapping is sufficient (hit test trailing flag = `Affinity::After`);
  selection ranges, a validity predicate and a display-string helper are the missing pieces
  (F-TR-004). Deviations from the ideas contract are defensible: affinity on the forward map is
  only meaningful inside a widget (`ideas.md:664` argued it away when the forward map was treated as
  single-valued), `display_to_source` gained a `Before` convenience default, and revision tags /
  `DecoratedBlock` / `decorate_viewport` were left out with the brief's non-goal covering them
  (`build/report.md:143-148`).
- **Data model.** Absolute source bytes + absolute UTF-16 with an explicit `display_base`, no
  local/global mixing; hidden breaks are zero-width `LineBreak` entries that still end lines;
  widgets are atomic one-unit entries; the line table is a clean second view. `DisplayLine`
  intentionally has no metrics (layout's job) and the map carries no revision tag (the report's
  open questions cover it).
- **Complexity/memory.** Construction is O(n) and fast (~0.7 µs/map on the fixture sample, 0.29 ms
  for the 416-map sweep). Lookups are not strictly O(log n) (F-TR-003); memory is acceptable but
  entry-heavy (F-TR-009).
- **Correctness.** The forward/inverse mapping survived the in-repo differential, the corpus sweep,
  and an independent 20k-map piece-derived fuzz at random bases. The one real defect is the line
  content retraction (F-TR-001); the doc claims are otherwise accurate except F-TR-002.
- **Tests.** Strong for the mapping (naive per-unit oracle, 60 generated documents, 1,322-example
  corpus sweep with aggregate stats that I reproduced exactly); gaps are tabs/CRLF/None-break
  lines in the corpus, `line_starts`, panic paths, and the oracle's dependence on entries
  (F-TR-010).
- **Bench.** `display_map_ms` measures exactly what the report says: `from_pieces` over the same
  `(block, reveal)` sample as decoration, decoration prepared outside the timer, base chained. It
  is claim-safe (batch mean, variance gate) and honest about not measuring decoration, lookups or
  the Windows layout. Noise is handled by the existing harness; a single run varies (0.44 ms vs
  the 3-run p50 0.29 ms) but the saved gate passed.
- **Docs/report honesty.** The report is unusually honest: corpus stats match a fresh run, bench
  numbers match the saved JSON, `astral_text_entries=0` is explained and true (the pinned corpora
  contain no astral characters), and the limitations/open questions name the source copy, widget
  clone, tab policy, CRLF policy and absent viewport tree. Not stated: that the pinned corpora
  contain no CRLF at all, the lookup complexity, and the F-TR-001 edge.

## Strengths

- Clean coordinate contract (absolute UTF-8 source, absolute UTF-16 display, `display_base`
  chaining) stated once and kept everywhere, including the inverse affinity rules.
- `from_pieces` is a pure, assert-checked core; `build` is a thin adapter - exactly the shape that
  made the differential test possible.
- Deliberate, documented handling of the hard cases: widget atomicity across newlines, hidden
  breaks ending lines at zero width, CRLF as one break, no phantom trailing line, surrogate
  clamping, and the multiline-widget exception to "every `\n` splits".
- The naive one-cell-per-UTF-16-unit oracle, the base-shift and reveal-stability tests, and the
  corpus sweep give real regression value; all invariants and aggregate numbers were reproducible.
- The bench metric is additive, uses the same sample as decoration, and does not pollute the
  claim-safe harness.
- No unsafe code, no clippy/fmt issues, rustdoc-clean module.

## Verdict

**Accept with minor revisions.** The display map is well designed, documented and tested, and the
mapping (the unit's core) is correct under an independent 20k-map fuzz. The one correctness defect,
F-TR-001 (`"\r\r\n"` line content), should be fixed with its test case before the map is used for
selection or line-content work; the remaining findings are API ergonomics, complexity
documentation, and coverage improvements that can follow in the layout lane.
