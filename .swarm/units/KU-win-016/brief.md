# KU-win-016 brief

## Objective
Close the definition-map rebuild gap and wire `LayoutEngine` into `kern-view`, so a keystroke costs a one-block sync instead of a full document rebuild.

## Why
KU-win-015 measured a one-block layout sync at ~4.2 ms vs ~247 ms full rebuild, but blocks with block-level claims still force `BlockIndex::definitions()` to rebuild (~30 ms), and `kern-view` still calls the full rebuild path. Until both are fixed, typing on a large document stays at ~4 commands/s.

## Non-goals
- No Win32, no rendering.
- No viewport-limited layout.

## Repo state
- `kern-core`: `decorate_block` uses the cached `DefinitionMap`; `DefinitionMap` has `spans()`, `fingerprint()`, `identity()`.
- `kern-layout`: `LayoutEngine` with block reuse.
- `kern-view`: `EditorState` rebuilds `Layout` per command.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-view/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-016/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - a `kern-core` seam so decoration can run with a caller-supplied definition map and span list (`decorate_block_with_definitions` / `InlineCache::parse_tree_with`), with a test that passing the index's own map is output-identical;
  - `DefinitionMap::rebase(at, delta)` (or an equivalent span-list parameter) with tests over insert/delete before, inside and after a definition, including multi-line definitions;
  - `BlockIndex::last_edit()` exposing the edit envelope;
  - `kern-view` uses `LayoutEngine::sync` after commands; a differential test asserts the view's layout equals a fresh build after every command in a seeded sequence;
  - the claimed-block sync path no longer rebuilds the whole definition map (work-counter test).
- AC-3: Command throughput benchmark on the 3.8 MB fixture improves at least 10x over the KU-win-014 baseline (~3.9 commands/s), measured p50 over 3 runs with the same command mix.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-016/build/report.md` with the API, differential evidence, before/after command timings, and limitations.
