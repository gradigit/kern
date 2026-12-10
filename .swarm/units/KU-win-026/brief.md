# KU-win-026 brief

## Objective
Wire the renderer to the shaped text model: a public caret-stop walk shared by layout and shell, a caching metrics wrapper, a shaped paint-plan golden, and the GDI host fixes that can be reasoned about without a Windows display (same font for measure and paint, baseline drawing, clipping, buffer/brush reuse, font variants).

## Why
After KU-win-025 layout uses clusters and run totals, but the shell still computes run widths and hit spans with per-char `advance` and `composition_paint` does the same. Under any shaped metrics the paint plan and layout disagree. This unit makes them agree and caches measurement.

## Non-goals
- No DirectWrite backend yet (next unit).
- No pixel-level Windows validation.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `windows/crates/kern-layout/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-026/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - the public stop walk (cluster starts + break positions + affinity) agrees exactly with layout line boxes over the fixture and generated documents;
  - shell `line_runs`/`line_stops`/`composition_paint` use the stop walk and produce widths that match `LineBox::width` under shaped metrics;
  - `CachingMetrics` returns identical values to the wrapped metrics and its hit/measure counts show repeated queries are served from cache;
  - a shaped paint-plan golden (using `ReplayMetrics`) is committed and matches;
  - a seeded randomized test over shaped fixtures asserting plan width == layout width per line and caret x == layout caret x.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-026/build/report.md` with the stop-walk API, cache design, golden format, GDI fix list, and headless-vs-Windows-only validation split.
