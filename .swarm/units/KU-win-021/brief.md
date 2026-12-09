# KU-win-021 brief

## Objective
Add find-in-document: a matching engine in `kern-view`, find-bar state and navigation in `kern-shell`'s headless App, hit painting in the paint plan, and a Win32 find strip that shrinks the editor viewport while open.

## Why
Find is a core editor feature and the macOS Kern has a find/replace bar. It also exercises the display-map and selection plumbing end to end.

## Non-goals
- No replace yet (find only; replace is the next unit).
- No regex, no incremental-search worker.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-021/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - matching: literal search, smart case (lowercase query = case-insensitive, any uppercase = case-sensitive), unicode (multibyte, combining, emoji), overlapping occurrences are non-overlapping left-to-right, empty query has no matches, max-match cap;
  - navigation: next/previous with wrap, active match selection, match index/count, no matches;
  - find bar state: open/close, query edits, focus, Escape closes and restores the pre-find selection, Enter = next, Shift+Enter = previous;
  - paint plan: hit spans per visible line match the matches (partial lines, wraps), active match distinguished;
  - viewport strip: opening the find bar shrinks the editor viewport by the strip height; closing restores it;
  - a seeded randomized test over generated documents and query sequences with a reference matcher.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-021/build/report.md` with the API, matching semantics, headless-vs-Windows-only validation split, and limitations.
