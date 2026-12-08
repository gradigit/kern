# KU-win-012 regression review

Unit: display map (source bytes <-> display UTF-16), `.swarm/units/KU-win-012/brief.md`.
Baseline: HEAD `4b564d6` (KU-win-011 accepted). Reviewed working tree:

- modified: `windows/crates/kern-core/src/lib.rs` (+2), `windows/crates/kern-core/tests/spec_conformance.rs` (+386/-0), `windows/crates/kern-bench/src/bench.rs` (+51/-1), `.swarm/program.md` (+2/-1)
- new: `windows/crates/kern-core/src/display.rs`, `.swarm/units/KU-win-012/`

Evidence produced for this review (scratch only, no repo source touched):

- `.swarm/scratch/KU-win-012/head-check/` - `git archive HEAD` checkout used to re-run the baseline.
- `.swarm/scratch/KU-win-012/head-full-test.log` - full `cargo test --workspace` at HEAD.
- `.swarm/scratch/KU-win-012/head-bench.json`, `head-bench-quiet.json` - kern-bench at HEAD (same fixture).
- Re-ran on the reviewed tree: `cargo test -p kern-core --lib` (144 ok), `--test spec_conformance` (2 ok, 1 ignored), `cargo test -p kern-bench`, `cargo fmt --all -- --check` (clean), `cargo clippy -p kern-core -p kern-bench --all-targets -- -D warnings` (clean).

## Verdict: pass-with-findings

Findings are S4 (informational) only. No behavioral regression, no weakened or removed test, no changed conformance statistic.

## Findings

### F-RR-001 - `.swarm/program.md` modified outside OWN scope
- Severity: S4 (informational)
- Confidence: high
- Evidence: `git diff .swarm/program.md` only records KU-win-011 as accepted (`4b564d6`) and adds the KU-win-012 row as "in progress". The KU-win-010 and KU-win-011 reconciliations accepted the same orchestrator bookkeeping.
- Expected: only OWN paths (`windows/crates/kern-core/**`, `windows/crates/kern-bench/src/{bench,main}.rs`, `.swarm/units/KU-win-012/build/**`).
- Actual: `.swarm/program.md` is also modified. No code, test or fixture is involved.

### F-RR-002 - adding a metric invalidates previously saved `--baseline` JSON
- Severity: S4 (informational)
- Confidence: high
- Evidence: `gate::validate_baseline` rejects a baseline that lacks a metric the harness measures, and `compare_metrics` rejects any name mismatch (`windows/crates/kern-bench/src/gate.rs`). `Metric::ALL` grew from 11 to 12 with `display_map_ms` while `SCHEMA_VERSION` stays 2 (`report.rs:21`). No baseline JSON is committed in the repo; KU-win-011's `inline_tree_parse_ms` addition had the identical effect.
- Expected: schema v2 is unchanged (as required by the brief) and old metric names are unchanged.
- Actual: old saved baselines must be re-saved before use with `--baseline`; the JSON schema itself is still v2 and all 11 previous metric names are still emitted.

### F-RR-003 - spec-corpus sweep does not exercise surrogate clamping
- Severity: S4 (informational)
- Confidence: high
- Evidence: `SPEC-CONFORMANCE-DISPLAY ... astral_text_entries=0` for both corpora (`.swarm/scratch/KU-win-012/spec-conformance.log`). The build report documents this. Emoji/astral coverage comes from `display::tests::mid_surrogate_clamps` and `differential_against_naive_unit_table`, whose generated documents include `🙂` and which asserts non-ASCII text was exercised.
- Expected (AC-2): surrogate clamp "including for emoji/astral text".
- Actual: the pinned corpora contain no astral visible text, so the spec sweep checks every other display invariant but not surrogate clamping; that invariant is covered by unit and generated-document tests instead.

## Comparison table

### Test suites (HEAD vs reviewed tree)

HEAD counts from `head-full-test.log`; current counts from `.swarm/scratch/KU-win-012/full-test-final.log` and the re-runs above.

| Suite | HEAD `4b564d6` | Current | Delta |
|---|---|---|---|
| kern-bench unit | 55 | 55 | 0 |
| cli_contract | 7 | 7 | 0 |
| kern-core lib | 133 | 144 | +11 (new `display::tests`) |
| block_decoration | 23 | 23 | 0 |
| block_differential | 1 | 1 | 0 |
| decoration | 8 | 8 | 0 |
| fixture_block_index | 1 | 1 | 0 |
| fixture_line_perf | 1 | 1 | 0 |
| incremental_blocks | 12 | 12 | 0 |
| inline_spans | 3 | 3 | 0 |
| randomized_buffer | 3 | 3 | 0 |
| reference_links | 15 | 15 | 0 |
| spec_conformance | 2 passed, 1 ignored | 2 passed, 1 ignored | 0 |
| doc-tests | 0 | 0 | 0 |

No test was removed or weakened: the only changed test file is `spec_conformance.rs` and its diff is +386/-0.

### Spec-conformance aggregate stats (HEAD vs current)

Identical strings, from the HEAD run in `head-check/` and `spec-conformance.log`:

```
HEAD/current total examples=1322 blocks=2032 inline_nodes=849 caret_runs=8537 pieces=5296
text_pieces=2906 hidden_pieces=1372 hidden_block_pieces=974 hidden_inline_bytes=2859
hidden_block_bytes=5989 widgets=44 definition_spans=165
```

Per corpus also identical (commonmark-0.31.2: 652/1001/423/4207/2592/.../82; gfm-0.29.0.gfm.13: 670/1031/426/4330/2704/.../83). The display assertions only add `SPEC-CONFORMANCE-DISPLAY` lines; they change no previous counter.

### Bench harness

| Check | Result |
|---|---|
| Only `kern-bench/src/bench.rs` touched | yes (`main.rs` unchanged; it iterates `Metric::ALL`) |
| `schema_version` | 2 -> 2 (`bench-final.json` vs HEAD `head-bench.json`) |
| Existing metric names | unchanged: 11 shared names all still present; only `display_map_ms` added |
| `display_map_ms` in JSON | yes: p50 0.2882, p95 0.3139, p99 0.3162, mean 0.2963, CV 6.0% |
| `display_map_ms` in table | yes: printed by `--runs 1 --warmup 0` (row `display_map_ms ... 0.449`; that one-run value is cold and not comparable to the claim-safe run) |
| Fixture | same sha256 `b353c617...` as the KU-win-011 bench JSON |
| Variance gate of the saved claim-safe run | PASS (`bench-final.json`), CV <= 10% for all metrics |

### Numbers

- The report's timing table matches `bench-final.json` exactly (display 0.2882/0.3139/0.3162/0.2963; decoration uncached 2.3273/2.5947/2.6185/2.4173; cache hit 1.1769/1.1963/1.1980/1.1732; inline 0.4796/0.4832/0.4836/0.4745).
- Against KU-win-011's reported values on the same fixture: decoration 2.257 -> 2.327 ms (+3%), cache hit 1.108 -> 1.177 ms (+6%), inline 0.447 -> 0.480 ms (+7%), inline tree 0.603 -> 0.619 ms (+3%). Within host noise on this shared machine.
- HEAD-vs-current timing A/B is inconclusive, not evidence of regression: the host is heavily loaded (loadavg 24.7 on 16 cores), the HEAD run failed its own variance gate (CV 10.6-15.9% on five metrics), and every metric - including ones this unit does not touch, such as `rope_build_ms` and the edit metrics - moved by the same ~30% factor. No metric-specific shift is visible, and all non-display code paths are byte-identical to HEAD.

## Check-by-check disposition

1. Public APIs compatible/additive; previous tests present and passing; none weakened - PASS. `lib.rs` only adds `pub mod display` and re-exports; the `Metric` variant is additive; test counts match HEAD except +11 new tests.
2. Decoration, inline spans, reference resolution, cache, block incremental and spec-conformance stats unchanged - PASS. Those source files are untouched, and the aggregate conformance counters are byte-identical to a HEAD run; the display additions changed no previous stat.
3. Harness: only `bench.rs`, schema v2, metric names unchanged, `display_map_ms` in table and JSON - PASS (see table above).
4. Numbers comparable where quiet - PASS with the caveat above: report numbers are faithful to the JSON, consistent with KU-win-011 on the same fixture, and no metric-specific change is measurable on the loaded host.
5. Scope - PASS except the orchestrator bookkeeping in `.swarm/program.md` (F-RR-001); all code changes are in OWN paths.
