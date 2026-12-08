# KU-win-007 brief

## Objective
Add a bounded inline-span cache to `kern-core`: spans for a block are cached by `(block content hash, block start, definitions fingerprint, parser version)` and reused across renders; only changed blocks (or all blocks after a definition change) miss.

## Why
A full-document inline sweep re-parses every block on every render. The block index already exposes `content_hash` and the cached `DefinitionMap` fingerprint, so a cache makes re-renders and viewport scrolls cheap and gives the future decoration layer a stable input.

## Non-goals
- No tree/ancestor span model (decoration unit).
- No UI.
- No eviction policy beyond a simple bounded map.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-007/build/**`
- DENY: macOS sources, `wiki/`, `.okf/`, harness internals other than bench.rs/main.rs

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - a cache hit returns spans identical to an uncached parse;
  - editing one block invalidates only that block (miss count grows by one, other blocks hit);
  - changing a definition invalidates all entries (definitions fingerprint in the key);
  - a seeded randomized test interleaving edits and cached/uncached parses asserts equal spans and bounded cache size.
- AC-3: bench reports cached vs uncached sweep times; the second sweep of an unchanged document is substantially cheaper.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-007/build/report.md` with status, results, and limitations.
