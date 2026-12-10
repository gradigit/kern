# KU-win-025 technical review

Unit: KU-win-025 - TextMetrics shaping hooks + golden replay
Role: technical reviewer (read-only; probes under `.swarm/scratch/KU-win-025/`)
Date: 2026-12-10
Base: f4bd9fe (KU-win-024); the unit's changes are uncommitted in the working tree.

Scope reviewed: `windows/crates/kern-layout/src/{metrics,replay,layout,hit,engine,lib}.rs`,
`windows/crates/kern-layout/tests/{shaping,wrap_equivalence}.rs`,
`windows/crates/kern-shell/tests/paint_plan_golden.rs`, the two goldens, and
`.swarm/units/KU-win-025/{brief,plan,build/report}.md`.

## Verification performed

Environment: Linux, rustc 1.94.0, target `x86_64-pc-windows-gnu` installed.

| Check | Result |
|---|---|
| `cargo test -p kern-layout -- --skip default_hooks_reproduce_the_pre_change_layout` | pass (15 lib + 86 integration tests) |
| `cargo test -p kern-layout --test wrap_equivalence` | pass (170.59 s) |
| `cargo test -p kern-shell --test paint_plan_golden` | pass; 3 repeated runs identical |
| `cargo test --workspace --no-fail-fast` | completed; the captured tail shows no failure and no end-of-run error summary, so the kern-bench flake in the report did not reproduce this run (the piped command hides the exit code) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | clean |

A/B oracle independence: I materialized HEAD with `git archive HEAD` into
`.swarm/scratch/KU-win-025/head/`, copied the new `wrap_equivalence.rs` and
`wrap_defaults.txt` into it, and ran the test with an isolated target dir
(`.swarm/scratch/KU-win-025/head-target`). It passed against HEAD sources
(65.30 s), which independently confirms the golden was captured from the
pre-change behavior rather than blessed from the new code.

Probes: `.swarm/scratch/KU-win-025/probe/` (a scratch crate depending on
`kern-layout`) demonstrates the replay, kerning, parser and break-at-run-end
findings below. Its output is quoted in the findings.

## Findings

### F-TR-001 - Per-cluster `run_advance` cannot capture cross-cluster shaping

- Severity: high (design risk for the DirectWrite unit; not a default-path defect) · Confidence: high
- Evidence: `windows/crates/kern-layout/src/layout.rs:735` (`metrics.run_advance(cluster)` inside `push_text_atoms`); `windows/crates/kern-layout/src/metrics.rs:60-66` ("the whole run is shaped at once, so kerning and ligatures across clusters are exact"); `windows/crates/kern-layout/src/metrics.rs:10-14`.
- Expected: a shaping backend's exact advance reaches layout, including kerning between adjacent clusters.
- Actual: layout calls the hook once per cluster substring with no surrounding context. A DirectWrite implementation can only shape that substring in isolation, so inter-cluster kerning (and any shaping that depends on neighbors) is lost. The probe's metrics reports `AV` as 10 in one run but the layout width is 12 (6 + 6). The same context-free signature is the root cause of F-TR-002 (identical cluster text is indistinguishable).
- Fix: shape the display-line text run once and expose the result, e.g. `fn shape(&self, text: &str) -> Vec<ShapeCluster>` (source range + advance + break flag), cached per run in `Layout`/`BlockData`. If the three-hook surface stays, state in the trait docs that `run_advance` is context-free per substring and cannot represent inter-cluster kerning, and add a two-cluster test that pins the accepted loss.

### F-TR-002 - `ReplayMetrics` silently replays the first cluster with a given text for every occurrence

- Severity: medium · Confidence: high
- Evidence: `windows/crates/kern-layout/src/replay.rs:193-200` (`if !runs.iter().any(|run| run.text == text)` drops later duplicates); `windows/crates/kern-layout/src/replay.rs:219-221` (`find(|run| run.text == text)`); `windows/crates/kern-layout/tests/shaping.rs:142-152` (fixture with distinct cluster texts, so the test cannot catch it).
- Expected: each recorded cluster replays its own advance ("the fixture text and each of its clusters are answered exactly", `build/report.md:54`).
- Actual: fixture `text="abab"`, `advances=[8,0,16,0]`, `clusters=[0,2,4]`: `run_advance("ab")` returns 8 both times and the line width is 16 instead of 24 - no error, silently wrong.
- Fix: key records by source range (requires the hook to pass ranges), or detect at construction that one cluster text maps to different advances and return `ReplayError`; at minimum document and assert the limitation.

### F-TR-003 - Hand-written JSON parser panics on a malformed `\u` escape

- Severity: medium · Confidence: high
- Evidence: `windows/crates/kern-layout/src/replay.rs:451-459` (`&rest[..4]` at line 456); `build/report.md:59` claims invalid fixtures are "rejected with `ReplayError` instead of panicking".
- Expected: a `ReplayError` for malformed input.
- Actual: `MetricsFixture::from_json("{\"text\":\"\\u000é\",...}")` panics with "byte index 4 is not a char boundary; it is inside 'é'". Additional leniency found: `hex4` accepts a leading `+` through `from_str_radix`; `skip_value` accepts `+-` as an unknown-key number; raw control characters are accepted in strings; duplicate keys silently last-win.
- Fix: use `rest.get(..4)` and validate four ASCII hex digits; validate number tokens against the JSON grammar; or replace the parser with serde_json (F-TR-004).

### F-TR-004 - Replay/test-double infrastructure is shipped in the production library

- Severity: medium · Confidence: high
- Evidence: `windows/crates/kern-layout/src/replay.rs:1-27`; `windows/crates/kern-layout/src/lib.rs:47,59`; `windows/crates/kern-layout/tests/shaping.rs:12`; `plan.md:11` ("prefer serde_json as a dev-dependency only"); `windows/crates/kern-core/Cargo.toml:17` already dev-depends on serde_json (in the lock via kern-bench).
- Expected: a dev/test-only fixture loader, per the plan.
- Actual: a 588-line module, a hand-written JSON parser and public API compiled into every `kern-layout` consumer, used by one integration test. The "no new dependencies" rationale (`build/report.md:13-15`) is true but the workspace lock already contains serde_json, and the hand parser has F-TR-003's defect.
- Fix: move `replay` (and `ShapedMockMetrics`/`ShapedRun` if nothing else needs them) to `tests/common/` or a `kern-layout-testkit` crate with serde_json as a dev-dependency; or gate it behind a non-default feature and document it as public API. The paint-plan golden does not use it.

### F-TR-005 - Fixture schema cannot represent a shaped run faithfully

- Severity: medium · Confidence: medium-high
- Evidence: `windows/crates/kern-layout/src/replay.rs:17-24` (one advance per char), `:38-39`, `:168` (whole-run advance is the sum of chars), `:185-200` (cluster advance is the sum of its chars); no line height, ascent or widget advance in `MetricsFixture`.
- Expected: a recording of a shaping backend - cluster advances (not per-char decomposable), the run advance, and the vertical metrics needed to reproduce a layout.
- Actual: per-char advances are arbitrary weights; the module doc says "captured from a shaping backend", but a backend produces cluster/glyph advances. `line_height`/`ascent`/`widget_advance` come from `MockMetrics`, so a replayed layout is not the recorded layout vertically. There is no schema version, and unknown keys are silently ignored (`replay.rs:25-27,351-357`), so a future field would be ignored rather than rejected.
- Fix: `{"version":1,"text":...,"run_advance":...,"clusters":[{"start":..,"end":..,"advance":..}],"breaks":[...],"line_height":..,"ascent":..}`; validate that clusters tile the text and advances are finite in `ReplayMetrics::new`.

### F-TR-006 - No shaping cache; hit testing re-shapes the whole display line per event

- Severity: medium (performance, DirectWrite unit) · Confidence: high
- Evidence: `windows/crates/kern-layout/src/hit.rs:192-233` (`walk_line_stops` calls `display_line_atoms` at line 203); `hit.rs:47-54` and `hit.rs:87` (every caret rect and every point lookup walks); `windows/crates/kern-layout/src/layout.rs:722-736` (`cluster_starts` + one `run_advance` per cluster on every walk). The trait never requires the hooks to be pure across calls.
- Expected: a DirectWrite backend shapes once per run per layout version.
- Actual: every `caret_rect`/`offset_at_point` re-invokes the hooks over the entire display line, and the view calls these for the caret, selection ends and clicks (`windows/crates/kern-view/src/state.rs:362,888,1210`). With real shaping this is O(events x line length) shaping work, and correctness relies on the hooks being pure.
- Fix: cache atoms/shaped runs in `BlockData` keyed by metrics fingerprint and display-line index; document that the hooks must be pure (same input -> same output).

### F-TR-007 - A break offset at the run end is not a no-op, contrary to the contract and the report

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/metrics.rs:46-55` ("The end of the run is implicit and need not be reported"); `windows/crates/kern-layout/src/layout.rs:681-691` (offset == `text_len` marks the last atom); `build/report.md:230-234` ("a break exactly at a run boundary ... is not expressible").
- Expected: reporting the end offset has no effect, and run-boundary breaks are not expressible.
- Actual (probe): `"abcd"` advance 32 at width 30 with `breaks=[4]` gives one line `[0..4]` (the last atom hangs), without it `[0..3,3..4]`; `"abcd**ef**"` at width 44 with a break at the end of `"abcd"` gives `[0..4,4..10]` vs the default `[0..7,7..10]`. The end offset is a run-boundary break and changes overflow.
- Fix: document that offset == len lets the last atom hang / is a break at the run boundary (or ignore it explicitly), and correct the report limitation to "breaks adjacent to widgets or hidden runs are not expressible".

### F-TR-008 - `cluster_starts` contract is incomplete and unenforced

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/metrics.rs:75-85` ("offsets where a cluster starts, sorted"); `metrics.rs:517-522` returns `[0,1,2]` for `"ab"` (the end is not a start); `windows/crates/kern-layout/src/layout.rs:746-759` silently drops out-of-range/non-boundary offsets and sorts; `windows/crates/kern-layout/src/replay.rs:19-21` says 0 and len are implied, which the trait does not.
- Expected: one precise contract.
- Actual: three components assume different things; unsorted/duplicate/invalid input is accepted by layout but declared invalid by the docs.
- Fix: document "0 and `text.len()` are always implied and may be included; unsorted input is normalized" (or enforce sortedness), and add a test with unsorted/duplicate offsets.

### F-TR-009 - A/B oracle coverage and report wording

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/tests/wrap_equivalence.rs:28` (four widths), `:114-160` (`caret_rect` and `offset_at_point` use Before affinity only), `:196-205` (`LayoutEngine::new` only, no edit/sync); `build/report.md:72` ("2 incremental-engine configurations").
- Expected: the equivalence guard covers the paths the change touched, including affinity and incremental sync.
- Actual: only Before-affinity hit testing, one fixture, no tabs, no width 0/inf, and no incremental edits (just initial engine layout). Default clusters make an After-affinity regression unlikely, but the report's "incremental-engine configurations" overstates what ran.
- Fix: add After-affinity sampling, a tab-containing document, width 0/inf, and an edit+sync engine digest; or state the limits in the report.

### F-TR-010 - `WorkCounts` semantics are blurred by the new hooks

- Severity: low · Confidence: high
- Evidence: `windows/crates/kern-layout/src/metrics.rs:261-263` ("advance calls, i.e. chars measured"), `:365-371` (`run_advance` counts chars although no `advance` calls happen), `:359-363` and `:373-375` (break/cluster calls uncounted, commented "the shaped hooks have no work fields" while `run_advance` is a shaped hook).
- Expected: counters name what they count.
- Actual: `chars` now means "chars covered by advance or run_advance", and only some hooks are counted.
- Fix: add a `run_chars` field or document the merged meaning; decide and document each hook's accounting.

### F-TR-011 - Stale or misleading source and report docs

- Severity: low · Confidence: high
- Evidence:
  - `windows/crates/kern-layout/src/layout.rs:579-580` - `Atom.advance` is documented as "advance of the last UTF-16 unit"; it is now the whole cluster advance.
  - `windows/crates/kern-layout/src/layout.rs:582-583` - `break_after` "(it is whitespace)"; it is now any break opportunity.
  - `windows/crates/kern-layout/src/layout.rs:761-768` - "breaks at the last whitespace atom", "whitespace never triggers the overflow check"; now any break atom.
  - `windows/crates/kern-layout/src/metrics.rs:87-96` - `fingerprint` does not mention that shaped metrics return `None` (and why).
  - `build/report.md:9` - "byte-identical" is a 64-bit digest argument over a sampled fixture (fine as shorthand, but not literal).
  - `build/report.md:54` - "each of its clusters are answered exactly" is false (F-TR-002).
  - `build/report.md:59` - "instead of panicking" is false (F-TR-003).
- Expected: docs describe the shipped behavior.
- Actual: as listed.
- Fix: update the comments and the report claims.

### F-TR-012 - Out-of-scope working-tree modification

- Severity: low · Confidence: medium (attribution)
- Evidence: `git diff .swarm/program.md` adds "KU-win-025 ... in progress" and the KU-win-024 commit hash; the brief's OWN scope is `windows/...` and `.swarm/units/KU-win-025/build/**` (`brief.md:14-16`), and AC-5 forbids files outside it (`brief.md:28`).
- Expected: no file outside OWN scope.
- Actual: `.swarm/program.md` is modified. It is orchestration bookkeeping and is probably the parent session's change, not the builder's.
- Fix: confirm attribution and commit it as orchestrator bookkeeping, not as part of this unit.

### F-TR-013 - `fingerprint` is `None` even when a shape double is identical to its base

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-layout/src/metrics.rs:512-514`; `windows/crates/kern-layout/src/replay.rs:264-266`.
- Expected: equal metrics compare equal so `set_metrics` can skip re-measuring.
- Actual: `ShapedMockMetrics` with no overrides still re-measures; `ReplayMetrics` could hash its fixture.
- Fix: return the base fingerprint when `runs.is_empty()`; hash the fixture in `ReplayMetrics`.

### F-TR-014 - The "sum of run advances equals line width" test excludes the case where it does not hold

- Severity: nit · Confidence: high
- Evidence: `windows/crates/kern-layout/tests/shaping.rs:132-153`; `windows/crates/kern-layout/src/layout.rs:727-738` (tab clusters use `tab_advance`, not `run_advance`).
- Expected: the invariant is stated with its precondition.
- Actual: with a tab in the text, the sum of `run_advance` over clusters is not the line width, because the tab is position-dependent; the test avoids tabs and the name/doc reads as universal.
- Fix: qualify the test name/doc or include tab advances in the sum.

## Strengths

- **Default equivalence is real and independently checkable.** I re-ran the A/B test against a `git archive HEAD` tree with an isolated target dir and it passed against the checked-in golden (65 s). The current tree passes too (170 s). The golden is a digest of explicit `LineBox` fields and sampled hit tests, not `Debug` output, and it is regenerated only from an env-gated `#[ignore]`d test.
- **Minimal, well-placed wiring.** `wrap_atoms` is untouched; atoms remain the only seam; `display_line_atoms` applies break opportunities after atomization so widgets/hidden runs are handled uniformly. Forcing cluster boundaries around tabs is a thoughtful detail (position-dependent tab advances), and source/display ranges still tile.
- **Caret affinity at cluster boundaries is correct and tested.** Before/After resolve inside a cluster to its two edges, and clicks never resolve inside a cluster in the tests. The trait is object-safe (`&dyn TextMetrics` compiles).
- **Golden painter.** Deterministic across repeated runs, covers every `LinePaint`/`PaintPlan`/`FindStrip` field, has a reviewed regeneration protocol (env gate, `#[ignore]`, tmp+rename), and the 115-line golden is readable.
- **Report quality.** The report is detailed, states its limitations, documents the capture and regeneration commands, and the A/B capture story is reproducible (and verified). Most of its claims check out; the exceptions are listed above.
- **All gates pass** in this environment: workspace tests, host and GNU clippy, GNU check, fmt.

## Verdict

**APPROVE WITH CHANGES.**

The wrapping/caret work and the default-equivalence evidence are solid and mergeable. Before the replay infrastructure is relied on, F-TR-002 (silent wrong replay) and F-TR-003 (parser panic) must be fixed, and F-TR-004/F-TR-005 (location and schema) should be decided. F-TR-001 is the one architecture question that should be settled before the DirectWrite backend: as specified, `run_advance` is called per cluster and cannot deliver the cross-cluster shaping the unit exists to enable.
