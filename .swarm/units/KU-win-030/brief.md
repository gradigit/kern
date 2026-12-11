# KU-win-030 brief

## Objective
Apply the persisted `readable_width` setting to layout: a centered content column with left/right insets, correct wrapping at the reduced width, and hit testing that accounts for the inset. Default (no readable width) must be byte-identical to today.

## Why
`readable_width` is currently persisted and adjustable but a no-op. The brainstorm found this needs a three-crate change because `LineBox.x` and the layout engine hardcode 0, and both hit-test clamps ignore `line.x`.

## Non-goals
- No settings UI changes beyond the existing sheet row.
- No per-block or per-window override.

## File scope
- OWN: `windows/crates/kern-layout/**`, `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-030/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - with no readable width, layout output is byte-identical to HEAD (A/B oracle);
  - with a readable width W on a client width C > W: every line box has `x == (C - W)/2`, wrapping uses W, and total width is consistent;
  - C <= W: margin 0 (no negative width);
  - hit testing round-trips at every caret inside the column, clicks in the left/right margin clamp to the line start/end (not to a wrong line), and `offset_at_point(x, y)` is the inverse of `caret_rect` within the column;
  - the empty-document caret/composition uses the inset;
  - status/find strips/settings sheet are unaffected;
  - readable-width changes through the settings sheet re-lay out (they are layout-affecting now), and the caret is preserved;
  - a seeded randomized test over widths, margins, carets and edits.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-030/build/report.md` with the inset API, A/B evidence, hit-test rules, and limitations.
