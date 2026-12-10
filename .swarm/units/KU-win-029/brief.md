# KU-win-029 brief

## Objective
Add link interaction and a status line: resolve the link under a caret/click offset, open it (Ctrl+click or click, defined policy) through a shell effect, and paint a status bar showing file path, dirty state, caret line/column, selection size, encoding, and line ending.

## Why
Links are already parsed with resolved targets but nothing can open them, and the app has no status line for basic document state.

## Non-goals
- No inline link preview/tooltip, no hover window, no markdown-link editing UI.
- No URL validation beyond scheme policy.

## File scope
- OWN: `windows/crates/kern-view/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `.swarm/units/KU-win-029/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `link_at(offset)` returns the link/image target when the offset is inside a link span (inline, reference, autolink) and `None` outside; nested emphasis inside a link still resolves the link;
  - URL extraction for inline/reference links; missing reference resolves nothing;
  - click policy: a plain click places the caret; Ctrl+click (or the configured modifier) on a link emits `Effect::OpenUrl`; clicking elsewhere does nothing; a `file:` or unsupported scheme is refused with a status message;
  - status line content: path (or "Untitled"), dirty marker, 1-based line:column, selection char count, encoding, line ending; updates after edits, moves, save, theme change;
  - paint plan: the status bar occupies the bottom strip, the editor viewport shrinks by its height, and the text is projected with the active palette;
  - a seeded randomized test over edits/moves/clicks asserting link/status invariants.
- AC-4: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-029/build/report.md` with the link policy, status fields, headless-vs-Windows-only split, and limitations.
