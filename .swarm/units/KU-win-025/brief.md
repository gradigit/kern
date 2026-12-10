# KU-win-025 brief

## Objective
Evolve `TextMetrics` for real shaping without breaking anything: add defaulted `break_opportunities`, `run_advance`, and `cluster_starts` hooks whose defaults reproduce today's behavior exactly, wire layout to use break opportunities, and add a golden-replay infrastructure for shaped metrics and paint plans.

## Why
The current per-char `advance` cannot express shaping (ligatures, clusters, bidi), and GDI/DirectWrite need a line-break policy. Doing this headlessly now means the Windows backend only has to implement the hooks, and every existing test stays a regression oracle.

## Non-goals
- No DirectWrite code this unit (backend unit next).
- No GDI paint changes.
- No bidi.

## File scope
- OWN: `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**` (golden fixtures/tests only), `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-025/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - default hooks reproduce current wrapping and hit testing byte-identically over the 3.8 MB fixture across widths/metrics (A/B against HEAD);
  - a custom metrics double with different break opportunities changes line breaks in the expected way;
  - cluster maps: caret stops never land inside a cluster; emoji/combining sequences are atomic when the metrics declares them;
  - run advance: sum of run advances equals the line width for shaped text;
  - golden replay: a JSON fixture (text -> advances/clusters/breaks) round-trips through a loader and drives layout deterministically; a recording painter golden captures the paint plan for a fixture document and compares exactly.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-025/build/report.md` with the trait extension, default-equivalence evidence, golden format, and limitations.
