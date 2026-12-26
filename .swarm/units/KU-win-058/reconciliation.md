# KU-win-058 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Minimal vendored `pulldown-cmark` 0.13.6 with only capacity tuning (`firstpass.rs` tree floor 32, `parse.rs` links `Vec::new()`), `LICENSE` + `PATCHES.md`, no semantic changes | Registry checksum comparison: only two `src/*.rs` lines differ; `diff -u` shows only `max(128,...) -> max(32,...)` and `with_capacity(128) -> Vec::new()`; all other vendored files byte-identical | complete |
| AC-2 | `[patch.crates-io]` redirect; unused default `html`/`getopts` disabled; lock updated | `windows/Cargo.toml` patch + `default-features = false`; `windows/Cargo.lock` diff removes 25 lines / `getopts`, `pulldown-cmark-escape`, `unicode-width`; offline workspace check/tests pass | complete |
| AC-3 | Windows/Rust dependency policy + vendoring/update workflow documented | `docs/dependencies.md` new `Windows / Rust workspace policy` table and `Vendored pulldown-cmark policy` steps | complete |
| AC-4 | Regression tests past initial capacities; workspace/conformance/clippy/check/fmt clean | `parser_capacity` 2 passed; workspace **1,406 passed / 0 failed / 4 ignored** across 83 suites; `kern-core` `spec_conformance` 2 passed / 1 ignored; host clippy, GNU check, GNU clippy, fmt all exit 0 | complete |
| AC-5 | Deterministic allocation/byte cuts + identical layout output; Windows release rebuilt/reinstalled | `enginealloc`: 3,963,772 -> 3,852,052 allocs, 5,316.7 -> 1,819.4 MB; parse cache 2,624,191 -> 2,512,471 allocs, 4,410.3 -> 913.0 MB; `abbench` blocks 270960 / lines 547440 / height 11095800.000 / checksum `053c2612e7444c7b` identical; Windows MSVC rebuild + install exit 0, built/installed SHA-256 `9A03AEF5D476FC81FCF69769C9F3BBECFC3F25B4A2201897857E399D6465CF69` | complete |
| Scope | Only OWN paths and unit docs/wiki | `windows/vendor/pulldown-cmark/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/crates/kern-core/tests/parser_capacity.rs`, `docs/dependencies.md`, `.swarm/units/KU-win-058/**`, `.swarm/program.md`, `wiki/log.md` | complete |

## Review disposition
- Orchestrator review (subagent reviews unavailable): accepted. Verified the
  vendored diff is limited to the two documented capacity lines plus local
  metadata, checked the lockfile/feature removal and dependency policy, ran
  the focused regression tests and all workspace/GNU/fmt gates, re-ran
  deterministic probes with unchanged output/checksum, and rebuilt,
  reinstalled and hash-verified the Windows release app.

## Residual risk
- Shared-host load makes wall-clock timings noisy; deterministic allocation
  counts, byte totals and the exact layout checksum are the primary evidence.
- The root `scripts/test-markdown-spec-conformance.sh` lane requires macOS
  `xcodebuild` and could not run on this Linux host; the equivalent Windows
  pinned-corpus `kern-core` `spec_conformance` suite passed.
- Further engine allocation reductions (cache/display/slot storage) remain
  possible in follow-up units; this unit intentionally touches only the
  parser dependency plus policy/tests.
