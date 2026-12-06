# Event log

## [2026-12-07] unit | KU-win-001 Rust core accepted
- `windows/` Cargo workspace: rope `TextBuffer` on ropey's line tree, GFM parser baseline with offsets, bench binary. 29 tests, clippy/fmt clean. Structural rope edit speedup ~438x vs `Vec<char>` on the 3.8 MB fixture.

## [2026-12-07] bootstrap | OKF knowledge base initialized
- Seeded with seven pages from repo surveys, benchmark analysis, Windows stack research, swarm orchestration research, and the OKF/skills evaluation designs.
- Decisions: wiki dir `wiki/`, full profile, git hooks via `core.hooksPath=.okf/githooks`; Claude/Codex hook files installed locally but kept untracked because the repo already gitignores `.claude/` and `.codex/`.
