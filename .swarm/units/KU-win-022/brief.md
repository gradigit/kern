# KU-win-022 brief

## Objective
Add replace and replace-all to the find feature: a replacement field, replace-one at the active match, replace-all as a single undoable edit, correct non-cascading semantics, and undo/redo integration.

## Why
Find without replace is incomplete for a Markdown editor, and replace-all is a classic correctness trap (cascading replacements, partial application at the match cap, broken undo grouping).

## Non-goals
- No regex.
- No background search worker.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-022/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - replace-one replaces the active match and advances to the next match after the replacement;
  - replace-all computes matches on the ORIGINAL text and applies them right-to-left (no cascading: replacing `a` with `aa` must not re-match the inserted text);
  - replace-all is ONE undo step that restores the exact original text and selection;
  - replacement may be empty (deletion), contain the query, contain unicode, or contain `$`-like characters (literal);
  - case sensitivity follows the find query; no matches = no-op; the match cap truncation is reported and replace-all refuses or reports partial application;
  - selection is set to the replaced region after replace-one;
  - a seeded randomized test: random documents, queries, replacements, compare against a naive independent implementation and assert undo restores the original.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-022/build/report.md` with the API, replace semantics, undo evidence, and limitations.
