# KU-win-013 regression review

- **Unit:** KU-win-013 - new `kern-layout` crate (`windows/crates/kern-layout`)
- **Reviewer:** regression reviewer subagent
- **Date:** 2026-12-08
- **Baseline:** HEAD `6069b17` (KU-win-012 accepted)
- **Reviewed tree:** working tree with KU-win-013 (`HEAD` + uncommitted changes)
- **Verdict:** **pass** (no findings)

## Scope reviewed

`git status --porcelain`:

```
 M .swarm/program.md
 M windows/Cargo.lock
 M windows/Cargo.toml
?? .swarm/units/KU-win-013/
?? windows/crates/kern-layout/
```

`git diff --stat` for tracked files: `.swarm/program.md` (+2/-1), `windows/Cargo.lock` (+7/-0),
`windows/Cargo.toml` (+1/-1) - 3 files, 10 insertions, 2 deletions. `git ls-files -m windows/crates/`
is empty: no existing crate source or test file is modified. The new crate is 144 KB, 14 files
(no symlinks, no binaries, no `build.rs`, `#![forbid(unsafe_code)]` in `src/lib.rs`).

## Evidence produced for this review

Scratch only (`.swarm/scratch/KU-win-013/`, git-ignored); no repo source was touched:

- `build-release.log` - `cargo build --release` on a fresh `CARGO_TARGET_DIR`.
- `test-workspace.log` - full `cargo test --workspace`.
- `clippy.log`, `fmt-check.log` - lint/format gates.
- `layout-bench.log` - re-run of `layout-bench` on the 3.8 MB fixture.

Baseline per-suite counts come from `.swarm/scratch/KU-win-012/fix1-full-test.log` (the last
KU-win-012 run). Its test binaries are byte-identical to the ones built now (same cargo hashes,
e.g. `kern_core-20dc84e8a2d985c4`, `kern_bench-154fe82347ab6c60`, `cli_contract-2e1cf5a30610d99c`),
and the pre-existing sources are unmodified, so the baseline applies to HEAD.

## Findings

None. No regression, no weakened or removed test, no lockfile churn, no out-of-scope source change.

## Comparison table

### Test suites (HEAD `6069b17` vs reviewed tree)

| Suite | HEAD | Current | Delta |
|---|---|---|---|
| kern-bench unit | 55 | 55 | 0 |
| cli_contract | 7 | 7 | 0 |
| kern-core lib | 152 | 152 | 0 |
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
| doc-tests kern_core | 0 | 0 | 0 |
| kern-layout lib | - | 10 | +10 |
| layout-bench bin | - | 0 | 0 |
| hit_testing | - | 10 | +10 |
| layout_contract | - | 24 | +24 |
| randomized (layout) | - | 1 | +1 |
| viewport_contract | - | 8 | +8 |
| doc-tests kern_layout | - | 0 | 0 |
| **Total** | **283 passed, 1 ignored** | **336 passed, 1 ignored** | **+53** |

All 21 `test result:` lines are `ok`, 0 failed. The report's quoted counts (336 passed, 1 ignored,
53 for kern-layout) match exactly. (Its prose "20 test targets" is one short of the 21 result lines
observed - 19 test binaries including the 0-test `layout-bench` bin, plus 2 doc-test targets - a
cosmetic count, not a regression.)

### Lockfile

| Check | Result |
|---|---|
| Diff shape | +7/-0 lines: one added `[[package]] name = "kern-layout"` entry with a single `kern-core` dependency |
| Existing package versions/checksums | unchanged (no other hunk) |
| New external crates | none (`cargo tree -p kern-layout`: kern-layout -> kern-core -> the existing deps) |
| `cargo metadata --locked` | exit 0 |

### Build / benchmark reproduction

| Check | Report | Re-run |
|---|---|---|
| `cargo build --release` | succeeds | exit 0, fresh target, finished in 6.57 s |
| `cargo test --workspace` | 336 passed, 1 ignored | 336 passed, 0 failed, 1 ignored |
| clippy `-D warnings` / fmt | clean | clean |
| Document shape (fixture, width 960) | 27,096 blocks, 56,454 lines, 1,129,080 px | identical |
| layout-build p50 | 221.766 ms | 225.722 ms |
| caret-rect p50 | 1,769.9 ns/op | 1,826.8 ns/op |
| point-offset p50 | 1,518.2 ns/op | 1,560.5 ns/op |

Timings differ by ~2-3%, within host noise on this shared machine; the structural numbers are exact.

## Check-by-check disposition

1. **Additive only - PASS.** The only tracked changes are workspace membership (`windows/Cargo.toml`),
   the lockfile entry, and `.swarm/program.md` bookkeeping. No existing crate source or test changed,
   so no test can have been weakened; the new crate adds 53 tests and no `#[ignore]`/`todo!`/
   `unimplemented!`.
2. **Previous suites still pass - PASS.** kern-core and kern-bench counts are unchanged (283 passed,
   1 ignored; table above), 0 failures.
3. **Lockfile additive - PASS.** One new package entry, no version churn of existing packages.
4. **Build/test reproduce - PASS.** `cargo build --release` and `cargo test --workspace` both succeed
   from the reviewed tree; clippy and fmt are clean; the benchmark output matches the report's
   document statistics.
5. **Scope - PASS.** Only OWN paths (`windows/crates/kern-layout/**`, `windows/Cargo.toml`,
   `windows/Cargo.lock`, `.swarm/units/KU-win-013/**`) plus the allowed orchestrator bookkeeping in
   `.swarm/program.md`.

## Notes and residual risk (not findings)

- MSRV 1.71.1 was not exercised (only the 1.94.0 toolchain is installed here). A grep of the new
  crate found no obviously post-1.71 API (`let-else` is 1.65, `is_some_and` is 1.70 are the newest
  constructs seen), but this is not a compile check.
- `cli_contract` is the known load-sensitive suite; it passed here in 57.7 s.
- Benchmark numbers are load-dependent; only their order of magnitude and the document shape were
  compared against the report.
