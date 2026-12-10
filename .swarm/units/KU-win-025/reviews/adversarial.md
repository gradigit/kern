# KU-win-025 adversarial review

- **Unit:** KU-win-025 - `TextMetrics` shaping hooks + golden replay.
- **Reviewer:** adversarial (independent subagent).
- **Tree reviewed:** `f4bd9fe` plus the uncommitted KU-win-025 changes (`windows/crates/kern-layout/src/{metrics,replay,layout,hit,engine}.rs`, `tests/{shaping,wrap_equivalence}.rs`, `windows/crates/kern-shell/tests/paint_plan_golden.rs`, goldens).
- **Method:** line-by-line reading against the brief/plan/build report; differential testing of the new code against the pre-change `kern-layout` rlib; fuzzing the JSON loader and the shaped layout path; scratch repros under `.swarm/scratch/KU-win-025/`.
- **Severity:** S1 = must not merge (wrong behavior on the unit's main path or a false acceptance claim); S2 = should fix before the infrastructure is relied on; S3 = design gap or contract/doc mismatch to fix soon; S4 = minor / informational.

## Findings

### F-AR-001 - S2 - Replay collapses equal-text clusters to the first recorded advance

- **Confidence:** high.
- **Evidence:** `replay.rs:184-201` registers one `ShapedRun` per cluster but skips a text that is already registered (`if !runs.iter().any(|run| run.text == text)`, line 193). `ReplayMetrics::run` (`replay.rs:219-221`) then returns the first match for every later occurrence. The build report (limitations) says "`advance(ch)` cannot replay position-dependent advances; run-level hooks are the replay surface", and `ReplayMetrics`' docs say the same - but the run-level hook is also keyed by exact text, so it collapses duplicates exactly like `advance(ch)` did. `shaping.rs::run_advances_sum_to_the_line_width` asserts `metrics.run_advance(text) == line_width` ("whole run agrees"); that invariant fails for a valid fixture with a repeated cluster text.
- **Repro:** `.swarm/scratch/KU-win-025/repro/src/bin/replay_fidelity.rs` (run from the scratch crate with `CARGO_TARGET_DIR=.../windows/target`):
  ```rust
  let f = MetricsFixture { text: "aba".into(), advances: vec![1.0, 2.0, 3.0],
      clusters: vec![0, 1, 2, 3], breaks: vec![] };
  let m = ReplayMetrics::new(f).unwrap();
  // both 'a' clusters resolve to the first one
  assert_eq!(m.run_advance("a"), 1.0); // the second 'a' was recorded as 3.0
  let layout = Layout::build_with_metrics(&BlockIndex::new("aba"), 1000.0, m);
  ```
- **Expected vs actual:** expected `layout.lines()[0].width == 6.0` (the recorded whole-run advance, `1+2+3`); actual `4.0` (`1+2+1`). A capture from a real shaper repeats cluster texts constantly (kerning, different neighbours), so replay silently lays out a document the recorder never measured.
- **Fix:** stop keying by text. Record `(byte range, advance)` per cluster and resolve by position (ordered cursor, or a range map keyed by the run the hook was last asked about), or change the hook to return all cluster advances for a run in one call (ideas doc §1.1b) and have layout consume that vector. Add the `"aba"` fixture as a regression test.

### F-AR-002 - S2 - Hand-written JSON parser panics on a malformed `\u` escape

- **Confidence:** high.
- **Evidence:** `replay.rs:451-460` (`hex4`) slices `&rest[..4]` without checking that byte 4 is a char boundary. `shaping.rs:222` states "Malformed JSON is an error, not a panic", and the loader is the only consumer of a checked-in fixture file.
- **Repro:** `.swarm/scratch/KU-win-025/repro/src/bin/json_parser.rs`:
  ```rust
  MetricsFixture::from_json(
      "{\"text\":\"\\u12€\",\"advances\":[1],\"clusters\":[0],\"breaks\":[]}")
  ```
- **Expected vs actual:** expected `Err(ReplayError)`; actual panic at `replay.rs:456`: `byte index 4 is not a char boundary; it is inside '€'`. A 300k-case random-input fuzz (`repro/src/bin/fuzz_json.rs`) found only this panic, so it is the one gap.
- **Fix:** use `rest.get(..4).ok_or_else(...)` (returns `None` on a non-boundary) before `from_str_radix`, and add the case to `the_fixture_loader_rejects_inconsistent_records`.

### F-AR-003 - S3 - `run_advance` is documented as whole-run shaping but is only ever called per cluster

- **Confidence:** high.
- **Evidence:** `metrics.rs:60-73` says "the whole run is shaped at once, so kerning and ligatures across clusters are exact", but `layout.rs:715-742` (`push_text_atoms`) calls `metrics.run_advance(cluster)` once per cluster; the whole-run text is never measured by layout. A backend cannot recover cross-cluster kerning/Arabic joining from an isolated cluster, and it cannot even know which run a cluster belongs to. The acceptance test `run_advances_sum_to_the_line_width` is tautological under `ReplayMetrics`: cluster advances are computed by summing the same per-char advances the whole-run entry sums, so it would pass even if `run_advance` were never called with the full run. `refinement/ideas.md` §1.1 already names the gap, but the trait doc still claims exactness.
- **Repro:** `ShapedMockMetrics` with a kerned pair - `run_advance("AV")` can be made smaller than `run_advance("A") + run_advance("V")`, yet the layout width of `"AV"` is the sum of the two isolated calls (each `"A"`/`"V"` falls back to the base table unless separately listed).
- **Expected vs actual:** expected a line's width to come from shaping the run (or the contract to say "cluster share"); actual it is the sum of independent cluster measurements while the doc promises exact run shaping.
- **Fix:** shape once per run - `fn run_advances(&self, text) -> Vec<f32>` (per char, default = `advance`) or a consolidated `shape(text) -> ShapedText { clusters, advances, breaks }` - and correct the trait doc in the meantime. Add a test with a kerned pair proving which value drives the line width.

### F-AR-004 - S3 - `ShapedRun::advance` is silently ignored for multi-cluster runs

- **Confidence:** high.
- **Evidence:** `metrics.rs:390-426` (`ShapedRun`, `advance` documented as "Exact advance of the run"), but layout only asks for cluster texts (`layout.rs:735`). Unless the run is a single cluster, the declared `advance` is never returned: unlisted cluster texts fall back to `MockMetrics` defaults.
- **Repro:** `.swarm/scratch/KU-win-025/repro/src/bin/shaped_double.rs`:
  ```rust
  let m = ShapedMockMetrics::new().with_run(ShapedRun::new("abcd", 100.0));
  let layout = Layout::build_with_metrics(&BlockIndex::new("abcd"), 1000.0, m.clone());
  ```
- **Expected vs actual:** expected `layout.lines()[0].width == 100.0` (the declared shaped run); actual `32.0` (4 x mock 8.0), while `m.run_advance("abcd") == 100.0`. A shaping test that sets only `advance` silently does not test shaping.
- **Fix:** validate in `with_run` that every cluster of `text` has its own entry (fail loudly), or give `ShapedRun` per-cluster advances, or make layout consume the run entry once (F-AR-003's fix covers this).

### F-AR-005 - S3 - Replayed tabs ignore the fixture and use the mock's tab stops

- **Confidence:** high.
- **Evidence:** `replay.rs:225-243` - `advance` and `tab_advance` are always the `MockMetrics` table; `layout.rs:596-601` always measures a tab through `tab_advance(x)`, whose default is `4 * advance(' ')` (`metrics.rs:38-44`). A fixture's recorded tab advance and recorded space advance are therefore unused.
- **Repro:** `.swarm/scratch/KU-win-025/repro/src/bin/replay_fidelity.rs` (second case):
  ```rust
  let f = MetricsFixture { text: "a\tb".into(), advances: vec![4.0, 8.0, 4.0],
      clusters: vec![0, 3], breaks: vec![] };
  let m = ReplayMetrics::new(f).unwrap();
  let layout = Layout::build_with_metrics(&BlockIndex::new("a\tb"), 1000.0, m.clone());
  ```
- **Expected vs actual:** the recording says the run is 16 px; actual line width `40.0` (8 px `a`, tab to the 32 px mock stop = 24, 8 px `b`), while `m.run_advance("a\tb") == 16.0`. A capture from a font whose space is not 8 px replays tabbed text at the wrong width.
- **Fix:** override the space advance (and therefore tab stops) from the fixture when it contains a space, or record `tab_stops` in the fixture; document that pen-dependent tab geometry is not replayable from per-char advances alone.

### F-AR-006 - S4 - Hit testing panics on non-finite / negative line widths that shaped metrics can produce

- **Confidence:** high.
- **Evidence:** `hit.rs:82-86` does `point.x.clamp(0.0, line.width)`; `f32::clamp` panics when `max` is NaN or `min > max`. `ShapedMockMetrics::with_run` (`metrics.rs:462-465`) performs no validation of `ShapedRun` values (unlike `ReplayMetrics::new`, `replay.rs:137-160`), and `ReplayMetrics` accepts advances whose sum overflows to `inf`, after which `tab_advance(inf)` is NaN (`inf.rem_euclid(stop)`).
- **Repro:** `.swarm/scratch/KU-win-025/repro/src/bin/shaped_double.rs` and `tab_overflow.rs`:
  ```rust
  // (a) NaN cluster advance accepted
  let m = ShapedMockMetrics::new()
      .with_run(ShapedRun::new("ab", f32::NAN).with_clusters(vec![0, 2]));
  let layout = Layout::build_with_metrics(&BlockIndex::new("ab"), 1000.0, m);
  layout.offset_at_point(Point::new(1.0, 5.0)); // panics: min > max, or either was NaN
  // (b) loader-valid fixture, line width NaN, same panic
  // text "aa\tb", advances [f32::MAX, f32::MAX, 8.0, 8.0], breaks [2]
  ```
  A negative `ShapedRun` advance (`-5.0`) gives `line.width == -5.0` and the same `clamp` panic (`min > max`).
- **Expected vs actual:** expected either a rejected construction (`Err`/debug assert) or a total hit test; actual a panic from safe, accepted inputs.
- **Fix:** validate shaped values (finite, `>= 0`) in `ShapedRun`/`with_run`; make hit testing total by clamping only against a finite, non-negative width; make `tab_advance` return a finite value for non-finite `x`.

### F-AR-007 - S4 - The A/B oracle does not cover the one hit-testing behavior this unit changed

- **Confidence:** high (coverage gap); default equivalence itself was verified independently.
- **Evidence:** `wrap_equivalence.rs:114-160` samples `caret_rect` every 997th byte and `offset_at_point` at six x values on every 23rd line; it never calls `Affinity::After` variants (the unit made `x_at_display` affinity-aware, `hit.rs:158-182`), never hit-tests the `LayoutEngine`/`LayoutView` path (whose `caret_rect_with` also changed, `engine.rs:1590-1610`), and never digests `viewport` or the `line_at_*` queries. The digest is also a 64-bit non-cryptographic FNV-1a - fine against accidents, not a proof of byte identity.
- **Repro:** grep the oracle for `After`/`viewport` (no hits); inspect `digest_hits`.
- **Expected vs actual:** expected the AC's "hit testing byte-identically" to cover both affinities and both consumers; actual only the default-affinity `Layout` path, sampled.
- **Fix:** add After-affinity samples, engine hit samples and a viewport digest (cheap relative to the 3.8 MB layout pass), or reword the AC evidence to "sampled".

### F-AR-008 - S4 - The A/B capture path can be run on any tree

- **Confidence:** high.
- **Evidence:** `wrap_equivalence.rs:256-271` - `regenerate_wrap_defaults` is `#[ignore]`d and gated on `KERN_CAPTURE_AB=1`, but nothing ties the capture to `f4bd9fe`; running it now would rebless the changed tree and silently destroy the oracle. (For `paint_plan.golden` the same freedom is correct - it is meant to track the code.)
- **Repro:** `KERN_CAPTURE_AB=1 cargo test -p kern-layout --test wrap_equivalence -- --ignored regenerate_wrap_defaults` on the current tree rewrites the golden.
- **Expected vs actual:** expected capture to be refused off the pre-change commit (or the golden to carry a source hash that is re-checked); actual only a comment.
- **Fix:** store the capture commit/source hash in the golden header and assert it in the regenerate test (or require a clean tree at the recorded commit).

### F-AR-009 - S4 - Goldens are line-ending sensitive and nothing pins LF

- **Confidence:** medium (depends on the checkout's `core.autocrlf`).
- **Evidence:** both goldens are exact text comparisons over documents read from `test-fixtures/*.md` (`wrap_equivalence.rs:24`, `paint_plan_golden.rs:26`). The repo has no `.gitattributes` and no `core.autocrlf` config; a Windows checkout with the Git-for-Windows default (`true`) materializes CRLF fixtures, changing block structure, layout and the golden text. `refinement/ideas.md` §4 already lists "KERN_REGENERATE_GOLDEN works from a Windows checkout (paths, CRLF)" as a bring-up item.
- **Repro:** `git config core.autocrlf true` in a fresh clone on Windows, then run the two golden tests.
- **Expected vs actual:** expected the goldens to be checkout-independent; actual they depend on the working-tree line endings.
- **Fix:** add `.gitattributes` (`test-fixtures/** text eol=lf`, `*.golden text eol=lf`, `*.txt text eol=lf`) or normalize line endings when reading fixtures.

### F-AR-010 - S4 - `.swarm/program.md` is modified outside the brief's OWN scope

- **Confidence:** high (factual); attribution low.
- **Evidence:** `git diff .swarm/program.md` records KU-win-024 as accepted and KU-win-025 as in progress. The brief's OWN scope is `windows/...` plus `.swarm/units/KU-win-025/build/**`; AC-5 says no file outside it.
- **Expected vs actual:** expected no out-of-scope tracked changes; actual one, which looks like orchestrator bookkeeping rather than the build deliverable.
- **Fix:** none for the unit; confirm who owns the program table so AC-5 is checked against the right actor.

## What held up

- **Default-hook equivalence (the unit's central claim) - independently confirmed, not just trusted.**
  - Code: with the default hooks a text entry is atomized exactly as before - `default_clusters` is every char boundary, and each one-char cluster is measured by `run_advance`, whose default is `0.0 + advance(ch)` (bit-identical to `advance(ch)` for every finite f32; `-0.0` becomes `+0.0`, which is numerically identical everywhere it is used). `whitespace_breaks` is the same `is_whitespace` predicate as the old per-char flag, and the opportunity is applied to the atom ending at the offset, i.e. the same atom.
  - Golden provenance: I compiled `wrap_equivalence.rs` against the **pre-change** `libkern_layout-71d2e793` rlib (dated Dec 9, before this unit's Dec 10 changes) with its matching `kern_core`, regenerated the 34 entries in scratch, and diffed against the checked-in `tests/golden/wrap_defaults.txt` - exact match. The oracle genuinely describes the old tree.
  - Hit-testing differential: I built a dense digest program (every byte offset with `Before` and `After` caret rects, an x-grid x three y values of `offset_at_point` with both affinities, and a viewport grid) against the old and the new rlib and ran it on `stress-test.md` and `readme-showcase.md` at 4 widths x 2 mock metrics: all digests identical. (The 113 KB fixture was abandoned as too slow in debug, not because of a failure.)
- **The wrap oracle itself is well built:** it folds every `LineBox` and `BlockLayout` field, the display range and the total height bit-exactly (never `Debug`), uses four widths x two metrics x two reveals, and the two engine digests in the golden equal the materialized `Layout` digests for the same configuration.
- **Cluster/atom semantics:** forced boundaries around tabs, normalization of unsorted/duplicate/out-of-range cluster lists, break-inside-cluster snapping to the cluster end, an oversized cluster overflowing alone, and caret atomicity for combining marks and ZWJ emoji are all implemented as documented and covered by `shaping.rs` (11/11 pass).
- **Robustness of the loader on well-formed-but-inconsistent records:** wrong advance count, non-boundary/out-of-range offsets, and non-finite/negative advances are rejected with `ReplayError` rather than panicking. 20k randomized valid fixtures laid out and hit-tested produced only the F-AR-006 overflow case.
- **Golden regeneration safety:** both regenerate tests are `#[ignore]`d and env-gated (`KERN_CAPTURE_AB=1`, `KERN_REGENERATE_GOLDEN=1`); normal runs only read. The paint golden writes via tmp-file + rename and renders every field of `PaintPlan`, `LinePaint`, `TextRun`, `HitSpan`, `SelectionSpan`, `FindStrip` and the composition run.
- **No new dependencies; `kern-layout` stays JSON-free** (`windows/Cargo.toml`/`Cargo.lock` untouched).
- **Gates I re-ran myself:** `cargo check --workspace --target x86_64-pc-windows-gnu` (pass, only the pre-existing `windres` warning), `cargo clippy -p kern-layout -p kern-shell --all-targets -- -D warnings` (pass), `cargo fmt --all -- --check` (pass), `kern-layout/tests/shaping` and `kern-shell/tests/paint_plan_golden` (pass). The single workspace test failure (`kern-bench cli_contract`) is the pre-existing timing flake and does not involve these crates.

## Verdict

**pass-with-findings.**

No S1: the default-hook equivalence claim is true, and I verified it both by reasoning and by an independent differential against the pre-change binary. The A/B golden was genuinely captured from the pre-change tree.

Two S2 findings are in the new golden-replay infrastructure rather than in wrapping: `ReplayMetrics` can silently replay the wrong advances for repeated cluster texts (F-AR-001), and the fixture parser panics on malformed `\u` escapes (F-AR-002). Both should be fixed before the next unit relies on replay as a correctness oracle; neither invalidates the default-equivalence evidence.
