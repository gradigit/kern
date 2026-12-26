# KU-win-058 brief

## Objective
Cut per-block Markdown parser allocation traffic on the Windows layout path
without changing any parse, decoration, layout, height, rendering or golden
output: vendor the exact `pulldown-cmark` 0.13.6 release under
`windows/vendor/pulldown-cmark`, tune only its per-block capacity heuristics
(node tree start floor and link-table initial capacity), disable unused
default parser features, and document the Windows/Rust dependency and
vendoring policy.

## Why
After KU-win-057 the 37.9 MB fixture (`270,960` blocks) still allocated
3,963,772 times / 5,316.7 MB for `LayoutEngine::new`; the parser phase alone
was 2,624,191 allocations / 4,410.3 MB (`16,277 B/block`). `pulldown-cmark`
0.13.6 pre-sized every parser with `Tree::with_capacity(max(128, len/32))`
(6,144 B for every ordinary block) and `Allocations.links` with capacity 128
(10,240 B for every block, including blocks without links). The parser also
enabled its unused `html` and `getopts` default features, keeping
`pulldown-cmark-escape`, `getopts`, and `unicode-width` in the lockfile.

## File scope
- OWN: `windows/vendor/pulldown-cmark/**`, `windows/Cargo.toml`,
  `windows/Cargo.lock`, `windows/crates/kern-core/tests/parser_capacity.rs`,
  `docs/dependencies.md`, `.swarm/units/KU-win-058/**`,
  `.swarm/program.md`, `wiki/log.md`
- DENY: everything else

## Acceptance criteria
- AC-1: `windows/vendor/pulldown-cmark` is a minimal copy of
  `pulldown-cmark` 0.13.6 with `LICENSE` and `PATCHES.md`; the only Rust
  source changes are reducing the tree start-capacity floor from 128 to 32
  in `src/firstpass.rs` and starting `links` as `Vec::new()` in
  `src/parse.rs`; no parsing rules, event order, spans or token semantics
  change.
- AC-2: `windows/Cargo.toml` redirects the crate via `[patch.crates-io]`,
  disables the unused default `html`/`getopts` features, and the updated
  `windows/Cargo.lock` preserves the workspace dependency graph without the
  dropped packages.
- AC-3: `docs/dependencies.md` documents the Windows/Rust direct dependency
  policy and the vendored `pulldown-cmark` update/conformance workflow.
- AC-4: New regression tests force both the node tree and link table past the
  tuned initial capacities and verify spans, links, byte offsets and
  reference-definition targets; workspace tests (including the pinned
  CommonMark/GFM conformance lane), host + GNU clippy/check and fmt pass.
- AC-5: Deterministic probes on the 37.9 MB fixture show material parser and
  engine allocation/byte reductions with identical output (`blocks 270960
  lines 547440 height 11095800.000 checksum 053c2612e7444c7b`); the Windows
  MSVC release app is rebuilt and reinstalled with hash verification.
