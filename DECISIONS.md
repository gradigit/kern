# OKF bootstrap decisions (2026-12-07)

- **Wiki dir:** `wiki/` (default for a new bootstrap).
- **Profile:** `full` (knowledge-dense, investigative, long-lived multi-session repo).
- **Git hooks:** `core.hooksPath=.okf/githooks` (no existing hooksPath and no non-sample native hooks).
- **Claude/Codex hook files:** installed locally, deliberately untracked, because this repo's `.gitignore` already excludes `.claude/` and `.codex/` as agent workspace settings. The git hooks and CI lint remain the tracked enforcement layers.
- **CI backstop:** `.github/workflows/okf-lint.yml`.
- **Attended/unattended:** unattended run; routing choices self-arbitrated and recorded here.
