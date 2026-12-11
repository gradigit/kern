# KU-win-032 brief

## Objective
Add an outline overlay: extract headings from the block index (level, text, source offset), list them in the reusable overlay with level indentation, filter them, and jump the caret/scroll to the selected heading.

## Why
Headings already exist in the block model; the overlay exists from KU-win-031. This is cheap, fully headless, and a core navigation feature.

## Non-goals
- No persistent outline sidebar (product decision; would force asymmetric insets).
- No heading editing/renaming in the outline.

## File scope
- OWN: `windows/crates/kern-shell/**`, `windows/crates/kern-view/**` (only if a heading-text helper is needed), `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-032/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - extraction: ATX levels 1-6, setext H1/H2, headings inside blockquotes/lists (level from the leaf), inline markers stripped for display text, source offset = heading block start, order = document order;
  - filtering over heading text with the shared overlay policy, empty document, no headings;
  - accept: caret moves to the heading start and the viewport scrolls to it; overlay closes;
  - paint: rows indented by level, selected row distinguished, long headings elided;
  - modal stacking with quick open, find strip, and settings sheet (defined precedence);
  - a seeded randomized test over documents/edits/outline events.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-032/build/report.md` with the extraction rules, overlay integration, headless-vs-Windows-only split, and limitations.
