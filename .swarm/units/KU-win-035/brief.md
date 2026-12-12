# KU-win-035 brief

## Objective
Prepare the pure, host-independent half of a DirectWrite backend: a style-aware shaping seam (`shape_styled`), a UTF-16 cluster-map converter for DWrite's cluster output, a UTF-16 replay fixture schema, and a deterministic fallback-family table. No COM, no glyph runs, no painting.

## Why
DirectWrite reports clusters in UTF-16 code units and advances per shaped run, while the core is UTF-8 chars. Getting the conversion and the style seam correct and tested on Linux means the eventual Windows adapter is thin and mostly mechanical.

## Non-goals
- No DirectWrite COM adapter, no glyph ids, no painting.
- No bidi (documented limitation).

## File scope
- OWN: `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**` (only if metrics wiring needs it), `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-035/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `ShapeStyle { bold, italic, underline, monospace }` and `shape_styled(text, style)`, whose default delegates to `shape` (A/B: existing layout output byte-identical);
  - `CachingMetrics` keys on `(ShapeStyle, String)` and a style change misses while an identical style hits;
  - `clusters_from_utf16(cluster_map_utf16, text) -> Result<Vec<Cluster>, ClusterError>`: converts UTF-16 cluster boundaries to char ranges, merges adjacent equal clusters, rejects offsets inside a surrogate pair, rejects non-monotonic/decreasing maps, rejects gaps/overlaps that don't tile the text, and returns a dedicated error variant per case; ASCII, emoji/astral, combining marks, and a cluster spanning a surrogate pair are tested;
  - a UTF-16 replay fixture format (`kern-metrics-replay v2`) with unit tests for parse/validate/replay;
  - a fallback-family table: per-codepoint family selection (e.g. Latin, CJK, emoji) delegating to per-family metrics, with a test double.
  - a seeded randomized test: random texts and random UTF-16 cluster maps, asserting either a valid tiling or the specific error.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-035/build/report.md` with the seam API, converter contract, fixture schema, fallback table, and limitations.
