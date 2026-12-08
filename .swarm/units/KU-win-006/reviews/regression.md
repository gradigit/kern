# Regression review: KU-win-006 (definition map + cross-block reference links)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `f89612c` (KU-win-005, accepted) for `kern-core` and `kern-bench`;
  earlier accepted behavior from KU-win-003/004/005 reconciliations.
- Inputs: `.swarm/units/KU-win-006/{brief,plan,build/report}.md`,
  `.swarm/units/KU-win-00{3,4,5}/reconciliation.md`, `windows/crates/kern-core`,
  `windows/crates/kern-bench`.
- Method (read-only on the repo; scratch only under `.swarm/scratch/KU-win-006/`):
  per-path diffs against HEAD; test-name/count comparison per modified file; full
  `cargo test`, `clippy --all-targets -D warnings`, `fmt --check` in `windows/`; a scratch
  A/B probe comparing the new `parse_inlines` (broken-link callback path) against
  `parse_inlines_in_block` (the pre-unit path, which HEAD's `parse_inlines` called verbatim)
  over 2,024 definition-free documents; one `--runs 3 --warmup 1 --json` benchmark run.
- Environment: shared 16-CPU machine, load average ~11 during the review; benchmark numbers
  below carry that caveat.

**Verdict: pass-with-findings** - no regression of KU-win-001/003/004/005 behavior and no
weakened test. Findings are non-blocking: one performance regression of the *default*
inline entry point at document scale (S3) and one exotic label-normalization deviation of
the new feature (S4, not a regression of prior behavior).

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S3 | High | `parse_inlines` is now **O(document) per call** because it rebuilds the whole-document `DefinitionMap` (full text copy + full pulldown parse) on every block. Iterating all blocks of the 3.8 MB fixture with the default entry point is quadratic (~11.7 min), where a shared map makes it milliseconds. Documented in the code and build report, and `parse_inlines_with` avoids it; no in-repo caller loops over a whole document with the default entry point (`inline_spans.rs` only uses bounded 4-12 KB slices), so nothing currently regresses. | Scratch probe: fixture has 27,096 blocks, one `DefinitionMap::from_index` = 25.9 ms (release), so a full sweep ≈ 701 s; the A/B probe's full-fixture sweep actually ran ~10.4 min at ~100% CPU before completing. With a shared map the same sweep is ~0.054 s of inline work (200 blocks = 0.41 ms) + one 25.9 ms build. `inline.rs:96-104` documents the cost. | Expected: the pre-unit default API was O(block) and a whole-fixture span dump was cheap. Actual: O(document) per call; callers must switch to `parse_inlines_with` to keep the old cost. Complexities differ by ~4 orders of magnitude at fixture scale. |
| F-RR-002 | S4 | High | `normalize_label` uses `split_whitespace` (all Unicode whitespace), while CommonMark normalizes only spaces/tabs. Labels differing only by e.g. NBSP are treated as equal, so a reference can resolve against a definition the whole-document parser would not match, and two distinct definitions collapse into one with a destination chosen by pulldown's HashMap iteration order (nondeterministic across processes). Not a regression: before this unit reference links did not resolve at all. The build report documents the case-folding gap but not the whitespace-class gap. | Scratch probe over `[foo\u{A0}bar]: /url\n\n[foo bar]\n` (and the reverse): map resolves 1 link, whole-document pulldown resolves 0. With both definitions present, `DefinitionMap::len() == 1` (kept `/b`) while pulldown resolves both uses. | Expected (CommonMark): labels differing in non-space/tab whitespace are distinct. Actual: they normalize to the same key. Exotic input; no test covers non-ASCII whitespace labels. |

## Test-suite comparison

Every suite at HEAD is still present; only additions (no test removed, renamed or
`#[ignore]`d; `inline.rs` 17 -> 17 and `buffer.rs` 15 -> 15 `#[test]`s, `bench.rs` 8 -> 9 with
only `reference_section_exercises_reference_resolution` added).

| Suite | KU-win-005 accepted | Now | Delta |
|---|---|---|---|
| kern-bench unit | 52 | 53 | +1 (reference section) |
| cli_contract | 7 | 7 | 0 (passed; the known load flake did not appear) |
| kern-core lib | 66 | 74 | +8 (`definitions` module) |
| block_differential | 1 | 1 | 0 |
| fixture_block_index | 1 | 1 | 0 |
| fixture_line_perf | 1 | 1 | 0 |
| incremental_blocks | 12 | 12 | 0 |
| inline_spans | 3 | 3 | 0 |
| randomized_buffer | 3 | 3 | 0 |
| reference_links | 0 | 8 | +8 (new) |
| **Total** | **146** | **163** | **+17, all additive** |

## Benchmark comparison (p50 ms, same fixture sha256 `b353c617...364ca`)

Prior accepted = KU-win-005 fix-round run; Build report = KU-win-006 report; This review =
`--runs 3 --warmup 1 --json`, variance gate **PASS** (all CV <= 6.85%), load ~11/16 CPUs.

| Metric | Prior accepted | Build report | This review | Assessment |
|---|---|---|---|---|
| `parse_ms` | 31.154 | 29.539 | 32.453 | comparable; within the documented 26.8-32.6 load spread |
| `edit_rope_ms` | 0.668 | 0.679 | 0.719 | comparable; within spread |
| `edit_flat_vec_char_ms` | 267.583 | 230.076 | 248.869 | comparable; within spread |
| `edit_flat_string_incl_utf8_index_ms` | 2358.730 | 2252.135 | 2513.636 | comparable; within the 2184-2582 spread |
| `incremental_reparse_ms` | 0.0528 | 0.053 | 0.0536 | unchanged |
| `rope_build_ms` | 1.0795 | 1.078 | 1.0817 | unchanged |
| `inline_parse_ms` | 0.4233 | 0.410 | 0.4259 | **not directly comparable**: the measured workload now includes the fixed reference-link section (AC-3); same order of magnitude |

Schema is still v2 and the seven metric names are identical to HEAD; `main.rs` is untouched.

## Check results

1. **Public APIs and existing tests: PASS.** All HEAD exports are preserved and everything
   new is additive: `TextBuffer::byte_to_char` (new method, tested as the inverse of
   `char_to_byte`), `BlockIndex::parse_inlines_with`, `parse_inlines_with`,
   `parse_inlines_in_block_with`, the `definitions` module and its re-exports
   (`DefinitionMap`, `Definition`, `normalize_label`). `fnv1a64` went private -> `pub(crate)`
   (not public API). `InlineKind` variants and `InlineSpan` fields are unchanged (docs only).
   `parse_inlines` keeps its signature; its behavior for documents with definitions is the
   intended new resolution (see F-RR-001 for its complexity). All 163 tests pass; no test
   weakened or removed.
2. **Definition-free inline spans unchanged: PASS.** The pre-unit `parse_inlines` body was
   exactly the slice + `parse_inlines_in_block` call (verified from `git show HEAD`), and the
   A/B probe found exact span equality between the new callback path and that path on
   **2,024 definition-free documents / 85,626 spans** (whole fixture, the golden documents,
   CRLF/tab/unicode/HTML/fence/setext edge cases, and 2,000 seeded fuzz strings). The tiling
   oracle suites (`inline_spans`: golden documents, 2,000-string fuzz, fixture slices) pass
   3/3.
3. **Block incremental invariant: PASS.** `incremental_blocks` 12/12,
   `fixture_block_index`, and `block_differential` pass. `block_index.rs` changed only the
   visibility of `fnv1a64`, so block parsing and suffix reuse are untouched; `definitions.rs`
   reads `BlockIndex` without mutating it.
4. **Harness: PASS.** Only `windows/crates/kern-bench/src/bench.rs` is modified (`main.rs`,
   `cli.rs`, `env.rs`, `gate.rs`, `metrics.rs`, `report.rs`, `Cargo.toml`, `Cargo.lock`
   unchanged). `SCHEMA_VERSION = 2`; the seven metric names are byte-identical to HEAD; the
   new `Metric`/sample code is not added (no rename). The `Workload` builds both
   `DefinitionMap`s outside the timer.
5. **Numbers comparable: PASS with load caveat.** Table above: every pre-existing metric is
   within the observed load-induced spread of the accepted values; the variance gate passed
   in this run. `inline_parse_ms` must be quoted as a range and not compared to KU-win-005
   because its workload changed. The machine was not quiet (load ~11), so individual p50s
   are indicative only.
6. **Scope: PASS.** `git status --porcelain` shows only OWN paths:
   `windows/crates/kern-core/src/{block_index,buffer,inline,lib}.rs`,
   `windows/crates/kern-core/src/definitions.rs` (new),
   `windows/crates/kern-core/tests/reference_links.rs` (new),
   `windows/crates/kern-bench/src/bench.rs`, and the untracked
   `.swarm/units/KU-win-006/`. No `main.rs`, no `Cargo.toml`/`Cargo.lock`, no fixture change
   (sha256 matches KU-win-003/005), no `wiki/` or `.okf/` change. Scratch files are
   git-ignored.

## Notes (not findings)

- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` are clean.
- `cli_contract` passed 7/7 in the full run during this review; the KU-win-004/005 load flake
  did not reproduce.
- The JSON run reports `git_dirty: true` and commit `f89612c`, as expected for a working-tree
  review.
