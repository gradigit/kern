# KU-win-058 build report - vendored parser capacity tuning

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/vendor/pulldown-cmark/**`:
- Vendored the exact `pulldown-cmark` 0.13.6 library source (MIT,
  `LICENSE` kept), `build.rs`, a stripped `Cargo.toml`, and `PATCHES.md`.
  Upstream tests, examples, benches and spec fixtures are not copied
  (an upstream `Cargo.toml.orig` copy is ignored by `.gitignore` and is not
  part of the commit).
- `src/firstpass.rs`: `let start_capacity = max(128, text.len() / 32);`
  -> `max(32, text.len() / 32);` so ordinary blocks do not reserve a 6 KiB
  node vector up front; blocks with more nodes still grow normally.
- `src/parse.rs`: `links: Vec::with_capacity(128)` -> `links: Vec::new()`
  so blocks without links do not reserve a 10 KiB link table.
- A file-by-file checksum comparison against the registry 0.13.6 source
  shows only `Cargo.toml` (stripped), `PATCHES.md` (new),
  `src/firstpass.rs` and `src/parse.rs` differ among tracked vendored files;
  every other tracked vendored file is byte-identical to upstream.

`windows/Cargo.toml`, `windows/Cargo.lock`:
- Added `[patch.crates-io] pulldown-cmark = { path = "vendor/pulldown-cmark" }`.
- Set the workspace dependency to `default-features = false`: Kern consumes
  parser events and uses neither the optional `html` renderer nor the CLI
  `getopts` feature.
- Lock update removes `getopts`, `pulldown-cmark-escape` and
  `unicode-width` (25 lines); the patched crate has no registry source or
  checksum entry.

`windows/crates/kern-core/tests/parser_capacity.rs`:
- Added two regression tests: one builds 96 mixed inline constructs
  (strong/emphasis/code/inline link) and checks the tree grows past 32
  nodes and the link table grows past its empty start, with shifted,
  ordered, in-range spans and exact inline destinations/text; the other
  resolves 64 reference links against 64 definitions and checks every
  `LinkTarget::Reference` destination/label/text.

`docs/dependencies.md`:
- Added the Windows/Rust workspace policy: direct dependency table
  (`ropey`, vendored `pulldown-cmark`, `unicase`, `png`, `serde`/`serde_json`,
  `sha2`, `windows`/`windows-core`/`windows-sys`, test-only helpers), MSRV
  note, and the `pulldown-cmark` vendoring/update/conformance policy.

## Evidence
### Deterministic allocation probes (37.9 MB fixture, 270,960 blocks)
Before = HEAD KU-win-057 (`28594bc`); after = final working tree. Wall-clock
times are omitted from claims because shared-host load varies; all probes
were run with the same fixture and deterministic allocator counters.

`parsealloc` (first 20,000 blocks):
| Phase | Before | After | Delta |
|---|---|---|---|
| `Parser::new_ext + drop` | 63,512 allocs / 333.6 MB / 16,682 B/blk | 44,379 / 45.0 MB / 2,252 B/blk | -30.13% allocs / -86.51% bytes |
| `parse_inline_tree_in_block_with` | 153,787 / 367.7 MB / 7.7 a/blk, 18,383 B/blk | 140,435 / 81.1 MB / 7.0 a/blk, 4,054 B/blk | -8.68% allocs / -77.94% bytes |

`enginealloc` (full fixture):
| Phase | Before | After | Delta |
|---|---|---|---|
| `BlockIndex::new` | 557,594 allocs / 165.4 MB | unchanged | — |
| `slice source x all blocks` | 344,884 / 51.2 MB | unchanged | — |
| `containers.to_vec x all` | 134,790 / 6.4 MB | unchanged | — |
| `cache.parse_tree_with_source` | 2,624,191 / 4,410.3 MB (9.68 a/blk, 16,277 B/blk) | 2,512,471 / 913.0 MB (9.27 a/blk, 3,369 B/blk) | -111,720 allocs (-4.26%) / -79.30% bytes |
| `block_map (parse+decorate)` | 2,998,999 / 4,645.7 MB | 2,887,279 / 1,148.4 MB | -111,720 (-3.73%) / -75.28% bytes |
| `block_map + DisplayMap` | 3,791,549 / 5,037.7 MB | 3,679,829 / 1,540.4 MB | -111,720 (-2.95%) / -69.42% bytes |
| `LayoutEngine::new ALL` | 3,963,772 / 5,316.7 MB (14.63 a/blk, 19,622 B/blk) | 3,852,052 / 1,819.4 MB (14.22 a/blk, 6,715 B/blk) | -111,720 allocs (-2.82%) / -65.78% bytes |

`parsebreak` (full fixture, uncached):
- `cache.parse_tree_with_source`: 2,624,191 allocs / 4,410.3 MB -> 2,512,471
  / 913.0 MB.
- `parse_inline_tree_in_block_with`: 2,735,864 allocs / 5,170.4 MB -> 2,601,834
  / 1,341.8 MB (-4.90% allocs / -74.05% bytes).

`allocbreak`:
- Total pipeline `ALL` parse phase: 12.03 allocs/blk / 20,984 B/blk -> 11.71
  allocs/blk / 4,759 B/blk (-2.66% allocs / -77.32% bytes).
- Table/report leaf breakdown: Paragraph parse 9.34 -> 8.95 a/blk,
  AtxHeading 6.50 -> 5.50, Table 22.91 -> 25.40 (a minority of wide table
  blocks grow their smaller start vector more than once, offset by the
  245k heading/paragraph blocks); FencedCode and ThematicBreak unchanged.
  Histogram tail `33+=` blocks 10,331 -> 6,170 and `4-5` 44,069 -> 75,061.
  Detailed per-class numbers are in the captured logs.

`abbench` final:
- `BlockIndex::new` 557,594 allocs / 165.4 MB; `definitions` 0 allocs / 0.0 MB;
  `LayoutEngine::new` 3,852,052 allocs / 1,819.4 MB.
- Invariant output unchanged: `blocks 270960 lines 547440 height
  11095800.000 checksum 053c2612e7444c7b`.

Capacity-floor tuning recorded during implementation (same fixture; selects
32 as the best allocation/byte balance; intermediate runs had workspace
default features irrelevant to parse runtime):
| Tree floor | `LayoutEngine::new` allocs | Bytes |
|---|---:|---:|
| upstream 128 | 3,963,772 | 5,316.7 MB |
| 16 | 3,932,722 | 1,761.1 MB |
| 24 | 3,903,642 | 1,849.0 MB |
| **32** | **3,852,052** | **1,819.4 MB** |
| 48 | 3,838,142 | 1,975.7 MB |

Floor 48 saved only another 13,910 allocations (+0.36%) at the cost of
156.3 MB (+8.6% over floor 32), so floor 32 was kept.

### Tests and gates
- `cargo fmt --all -- --check`: clean (after formatting the new test).
- `cargo clippy --offline --workspace --all-targets -- -D warnings`: clean.
- `cargo check --offline --workspace --target x86_64-pc-windows-gnu
  --target-dir=...`: clean.
- `cargo clippy --offline --workspace --all-targets --target
  x86_64-pc-windows-gnu ... -- -D warnings`: clean (only existing
  environment `windres` warning).
- `cargo test --offline --workspace --no-fail-fast -- --test-threads=4`:
  **1,406 passed, 0 failed, 4 ignored** across 83 suites. Includes
  `parser_capacity` (2 passed) and `kern-core` `spec_conformance`
  (2 passed, 0 failed, 1 ignored golden-regeneration test) over the pinned
  CommonMark/GFM corpus.
- The root `scripts/test-markdown-spec-conformance.sh` lane is macOS
  `xcodebuild`-only and cannot run on this Linux host; the Windows pinned
  conformance suite above ran and passed, and the Xcode lane is unchanged
  because the Swift project was not touched.

### Windows MSVC release build and install
- Synced `windows/Cargo.toml`, `windows/Cargo.lock`,
  `windows/vendor/pulldown-cmark/**` and the new test to
  `C:\kern-build-046`.
- `cargo build --release -p kern-shell --bin kern-shell` in
  `C:\kern-build-046`: exit 0, `Finished release profile ... in 8.88s`.
- Ran `C:\kern-build-046\scripts\install-windows.ps1 -NoPath`: exit 0.
- Verified SHA-256 of built `C:\kern-build-046\target\release\kern-shell.exe`
  and installed `%LOCALAPPDATA%\Programs\Kern\Kern.exe`:
  both `9A03AEF5D476FC81FCF69769C9F3BBECFC3F25B4A2201897857E399D6465CF69`
  (2,173,952 bytes).

## Review disposition
- Orchestrator review (subagent reviews unavailable): accepted. Audited the
  vendored tree against the registry 0.13.6 source (only the two documented
  capacity lines and local metadata differ), confirmed the patch only
  changes initial capacities and cannot alter parser semantics, checked the
  workspace `[patch.crates-io]` path and default-feature removal against
  actual imports (no `html`/`getopts` use), verified no unowned files
  changed, reviewed the dependency-policy text against the manifests, and
  confirmed regression tests exercise both vectors past their tuned initial
  sizes. Re-ran fmt, host/GNU clippy, GNU check, workspace tests and
  deterministic probes after the final edit; Windows app rebuilt/reinstalled
  and hash-verified.
