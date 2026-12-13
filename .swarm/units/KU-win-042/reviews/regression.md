# KU-win-042 regression review

- Unit: KU-win-042 (local image rendering)
- Reviewer role: regression reviewer
- Date: 2026-12-13
- Baseline: working tree vs `HEAD` (`7a7302f`). The task prompt named `e7bd304` as the last commit; that is the KU-win-041 commit and `e7bd304..HEAD` is documentation/evidence only (`git diff --stat e7bd304..HEAD` touches `windows/BRING-UP.md`, `windows/LIMITATIONS.md`, `windows/USAGE.md`, `wiki/windows-bring-up.md` and a benchmark report), so the code baseline is identical.
- Method: read every hunk of the working-tree diff, ran the Linux gates on the final tree, reproduced the Windows capture pixel analysis with the unit's own pure-python decoder, and probed the `png` limit behavior in scratch.
- Scratch: `.swarm/scratch/KU-win-042/` (git-ignored): `regression-tests.log`, `independent-pixel-analysis.txt`, `png-limit-probe/` + `png-limit-probe.log`.

**Verdict: pass-with-findings** (no S1/S2; 1 × S3, 3 × S4, none a regression of pre-existing behavior).

## Comparison table

| # | Check | Expected | Actual | Result |
|---|---|---|---|---|
| 1 | No test removed or weakened; previous suites pass | Test count grows by the new tests, none removed, all targets pass with `--no-fail-fast` | `cargo test --workspace --no-fail-fast --offline`: **1245 passed, 0 failed, 4 ignored**. `1245 = 1218 (KU-win-041 figure) + 27 new` (13 `image::tests`, 7 `widget_size`, 6 `images`, 1 `metrics` unit test) - exact arithmetic match. `#[test]` count per modified file never decreased; no new `#[ignore]`/`todo!`; golden files unmodified. One earlier run failed `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` (variance gate `n=2 < min_runs=3` under load; it failed again in a targeted rerun and passed 7/7 in the second full run). That is the pre-existing timing flake recorded in `.swarm/program.md` backlog, not caused by this change | PASS |
| 2 | Default behavior unchanged with mock metrics; wrap A/B and paint-plan goldens pass unmodified | Golden files byte-identical and tests green | `tests/golden/wrap_defaults.txt`, `paint_plan.golden`, `paint_plan_shaped.golden` unchanged (`git status` clean for tests/golden). `wrap_equivalence`: `default_hooks_reproduce_the_pre_change_layout` **ok** (98.7s, pre-change oracle pinned by source hash); `paint_plan_golden`: `paint_plan_matches_the_golden` + `shaped_paint_plan_matches_the_golden` **ok**. The default `widget_size` is `widget_advance × line_height`, so widget advance and per-line height are exactly the old values | PASS |
| 3 | Incremental layout differential passes with new line heights | Engine view equals fresh layout, including fractional heights | `tests/incremental.rs` all 29 pass (it compares ranges, widths, `y`, heights, total height at line heights 20.0/18.4/13.7/0.5/0.0); the new seeded randomized tall-widget test compares incremental against fresh layout line-by-line over 40 edits and asserts a taller-than-line widget was exercised | PASS |
| 4 | Cargo.lock changes additive (`png` 0.17 tree), no version churn | Only additions, no removed/upgraded packages | `+8` packages: `bitflags 1.3.2`, `crc32fast 1.5.6`, `fdeflate 0.3.7`, `flate2 1.1.11`, `miniz_oxide 0.8.9`, `png 0.17.16`, `simd-adler32 0.3.10`, `zlib-rs 0.6.9`; 0 removed, 0 version changes. The only edited lines are dependency references disambiguated (`bitflags 2.13.2`, `miniz_oxide 0.9.1`) plus a `simd-adler32` feature edge on the existing `miniz_oxide 0.9.1` | PASS |
| 5 | GNU-target check passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 | Exit 0; only the documented `windres` warning (no resource compiler on this host) | PASS |
| 6 | Scope: only OWN paths modified (+ orchestrator `program.md`) | No tracked file outside `windows/crates/kern-{core,layout,shell}/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, `.swarm/units/KU-win-042/build/**`, `.swarm/program.md` | Modified: `.swarm/program.md`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, 5 files under `kern-layout`, 6 under `kern-shell`. New: `widget_size.rs`, `image.rs`, `images.rs` (all OWN). No deletions. `windows/.swarm/` is pre-existing untracked scratch (mtimes Dec 8-12, older than this unit), not created here | PASS |
| 7 | LIMITATIONS.md updated honestly (PNG only, etc.) | States what renders and what does not, without overclaiming | States local PNG renders (path resolution, `..` allowed, schemes rejected, nothing fetched, height reserved, GDI paint, cache key path+mtime+size+column), and that JPEG/GIF/WebP/SVG and remote images show `[image: alt]`, scale-down-only, 4096 px cap. Matches the implementation and the report. Minor: the "149 native Windows tests" figure is the lib suite only (the natively run integration tests add 13 more), and the alpha/selection caveat lives in the report, not here | PASS |

Extra gates (not required): `cargo build --release` exit 0, `cargo clippy --workspace --all-targets -- -D warnings` exit 0, `cargo fmt --all -- --check` exit 0.

## Findings

Severity: S1 blocker · S2 major · S3 minor · S4 nit. Confidence is about the claim, not the severity.

### F-RR-001 - `MAX_DECODE_BYTES` does not bound the decode output buffer

- Severity: S3 · Confidence: high for the mechanism, medium for practical impact · Regression: no (new-feature robustness).
- Evidence: `windows/crates/kern-shell/src/image.rs:487-493` does `let mut buffer = vec![0u8; reader.output_buffer_size()]` before `next_frame`. `png` 0.17.16's own docs say caller allocations are **not** part of `Limits` (`decoder/mod.rs:152-156`), `read_info` only checks for `usize` overflow of `rowlen * height`, and the IDAT inflater writes into that caller buffer. Probe (904-byte 100×100 RGBA PNG, `png::Limits { bytes: 1024 }`): `read_info` accepted, `output_buffer_size = 40000`, `next_frame` decoded all 40000 bytes - a 1 KiB limit did not bound a 40 KB frame (`.swarm/scratch/KU-win-042/png-limit-probe.log`).
- Expected: a decompression bomb is rejected before allocating/filling the frame (the brief asks for this and the report claims it: "`MAX_DECODE_BYTES = 128 MiB` rejects decompression bombs").
- Actual: a small PNG with huge IHDR dimensions can make the app allocate and inflate a `width × height × 4` buffer far above 128 MiB; a crafted all-zero image compresses to a tiny file, so this can end in an allocation failure/OOM abort. Requires the user to open a document naming such a local file (no remote fetch). Suggested fix: check `info.size()` and bytes-per-pixel against `MAX_DECODE_BYTES`/`MAX_IMAGE_DIMENSION` right after `read_info`, before `output_buffer_size`.

### F-RR-002 - An externally changed image leaves a stale reserved line height

- Severity: S4 · Confidence: high for the mechanism, low for impact · Regression: no.
- Evidence: `CacheKey` (`image.rs:179-186`) includes mtime/len, so a repaint re-decodes a changed file, but `ImageMetrics::fingerprint` (`image.rs:710-717`) folds only `generation` and `max_width` - `generation` changes only on `set_document_dir`/`set_max_width` (`image.rs:246-272`), never on a file change. The engine's `key_matches` path (`engine.rs:1834-1844`) therefore skips re-wrapping, and `line_runs` uses a fresh `widget_size` (`app.rs:4904`) for the paint rect height while `LinePaint.height` is the old reserved height.
- Expected: after an image file is replaced on disk, the next paint reserves the new height (or paints at the reserved height).
- Actual: until an edit in that block or a width/metrics change forces a re-wrap, the image rect can be taller than its line and overlap the next line (or leave a gap). Any later full re-layout corrects it.

### F-RR-003 - Placeholder text is measured Regular but painted with the block base style under DirectWrite

- Severity: S4 · Confidence: medium (code-derived; the DWrite path cannot be executed on Linux) · Regression: no (the same seam existed for `U+FFFC`; the longer placeholder makes it more visible).
- Evidence: a failed image reserves `self.base.run_advance(&placeholder_text(widget))` (`image.rs:665-671`), and the default `run_advance` measures every char with `ShapeStyle::REGULAR` (`kern-layout/src/metrics.rs:238-244`). The paint plan carries the block base style on the placeholder run (`shape: base`, `app.rs:4921-4927`), and the DirectWrite sink shapes with `run.shape` (`dwrite_com.rs:778`). The GDI path selects the Regular variant for `Style::Widget` (`gdi.rs:71-83`), so only DWrite can disagree.
- Expected: the placeholder is measured and painted with the same style.
- Actual: in a heading/strong block a missing image's placeholder can be painted wider than its reserved advance and overlap the following run. Low impact (rare content, bounded 40-char alt).

### F-RR-004 - Native integration-test claims have no captured gate log

- Severity: S4 · Confidence: high · Regression: no.
- Evidence: the report claims `cargo test -p kern-layout --test widget_size` 7 passed and `cargo test -p kern-shell --test images` 6 passed natively, but `build/gates/` contains only the shell lib log (`windows-test-shell-lib[-round1].log`) besides the Linux and Windows build logs.
- Expected: every claimed run has its log in the evidence directory (the other gates do).
- Actual: the two native integration runs are asserted in prose only. The Linux runs of the same tests pass, so this is a provenance nit, not a correctness doubt.

## Observations (not findings)

- The `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` timing flake is pre-existing and documented; it failed twice under load (variance gate, `n=2 < min_runs=3`) and passed in the final full run.
- The report itself documents the accepted costs: filesystem probe per image lookup (twice per visible widget per paint: once via `layout.metrics().widget_size`, once via `store.lookup`), a 32-entry cache with no byte budget (up to 4096² RGBA each), and re-decode on column change.
- The Windows capture evidence was reproduced independently: 1600 green px in a 40×40 bbox, 1524 blue px framing exactly 160×100 at 1:1, and 0 green/0 blue in the missing-image capture.
