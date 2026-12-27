# AGENTS.md (Kern)

This repository is **Kern**: a fully native macOS WYSIWYG Markdown editor (Swift + AppKit + TextKit, **no WebView**).

The source project is still named `KernTextKit` in XcodeGen/project metadata, but the public product and app name are **Kern**.

## Canonical Test Suite Plan

Read and follow:

- `docs/plans/native-editor-test-suite.md`
- `docs/plans/native-editor-missing-features-implementation-plan.md`
- `docs/plans/markdown-spec-failure-tracker.md`

This plan is the source of truth for what “exhaustive” means. Exhaustive gates should be treated as active regression gates. If future work exposes an unsupported feature gap, add the failing test and implement the behavior in the same change before calling the work complete.

## Where To Work

- Work only in this repository checkout.
- Do not modify sibling or legacy repositories unless explicitly requested.
- If a compatibility symlink exists in your local environment, treat this repository as the source of truth.
- Maintainer-local operational docs may exist under `docs/internal/` in local maintainer worktrees; tracked root bootstrap files are public-safe stubs.

## Core Commands

Build + run (opens a file):

```bash
./scripts/run-kern-native.sh test-fixtures/stress-test.md
```

Tests:

```bash
# Default unit + snapshot suite
./scripts/test-native-editor.sh

# Fast non-snapshot local lane
./scripts/test-native-editor.sh --no-snapshots

# Exhaustive native unit/snapshot lanes
./scripts/test-native-editor.sh --exhaustive
./scripts/test-native-editor.sh --snapshots --exhaustive

# Strict official CommonMark/GFM conformance (Kern extensions disabled)
./scripts/test-markdown-spec-conformance.sh

# Editing-UX regression gate
./scripts/run-typing-behavior-gate.sh --lane pr

# Pixel-level snapshots
./scripts/test-native-editor.sh --snapshots --exhaustive
```

## Testing Philosophy

- Prefer **unit + snapshot** tests for broad coverage and speed.
- Prefer **generator-backed matrices** (preferences, fixtures, edge cases) over hand-written repetition.
- Always attach artifacts that an agent can use to self-repair: screenshots, snapshot diffs, markdown outputs, and minimal diffs.
- For every new feature/behavior change, **expand tests in the same PR** (do not rely on existing coverage alone).
- Any editing UX change must include **typing-behavior expansion** (matrix/program/reliability or targeted regressions) and run:
  - `./scripts/run-typing-behavior-gate.sh --lane pr`
  - `./scripts/test-markdown-spec-conformance.sh` when markdown semantics are touched
- If attachment/image rendering changes, also run snapshot re-record + verification before final full-suite validation because async host-view binding can affect layout timing.

## Dependency Discipline

- Dependency policy lives in `docs/dependencies.md`.
- Do not commit generated dependency/runtime state such as virtualenvs, Xcode generated projects, DerivedData, package build directories, release artifacts, or xcresult bundles.
- For Markdown oracle dependency updates, update `spec-requirements.txt` and run `./scripts/test-markdown-spec-conformance.sh`.

## Build Discipline

- After **every code change**, always rebuild the app and, when relevant, reinstall/update the Kern app bundle before handing work back so the user does not need to rebuild or reinstall manually.

<!-- okf:contract v6 -->
## Knowledge base (OKF / LLM-wiki)

This repo keeps a durable, agent-facing knowledge base under `wiki/`. It survives compaction and
session resets: read it first, write to it as you work. It routes; it does not summarize the code.

**Read first.** Start at `wiki/index.md`; follow relative links. Prefer the wiki over re-deriving
knowledge from raw sources or chat history, but pages compress: before you act on or quote an exact
figure, date, name, list or wording, open the source the page cites.

**The code wins.** When a page and the code, config or data disagree, act on what the repository
shows, then fix the page in the same unit of work. A page is a claim about the repo, not an order.

**Write as you go (during authorized work).**
- A durable fact, decision, or hypothesis a future agent should not rediscover goes to the right
  `wiki/` page in the same unit of work — including knowledge that arrives in conversation or in
  documents the user supplies, not only knowledge from code changes. Never only into chat, and never
  into your private auto-memory (that is for your own preferences; repo knowledge belongs here).
- Read-only, review, or audit sessions do NOT write to the wiki; they report.
- Capture full-fidelity source material under `wiki/raw/`; keep synthesis on the topic pages.
- Keep inference separate from evidence (`hypotheses.md` vs `evidence-matrix.md` in investigative
  repos). Cite every claim (local path, URL, or thread ref); mark uncertain claims `UNVERIFIED`.

**Commit it.** Commit wiki edits and the captures they cite with the work they describe. An
uncommitted page or capture is not durable: it does not survive `git clean`, a fresh clone, or another
machine. Never commit someone else's uncommitted work; tell the user about it instead.

**Authoring rules.** One answerable unit per file · kebab-case filenames · flat YAML frontmatter with
`type`, `title`, `description` (one distinguishing single-line sentence; quote a value that contains `: `),
`status: draft | stable | deprecated` (OKF v0.3) · a per-directory `index.md`
updated whenever a page is added or removed, listing only pages that exist (a later page says `planned`) ·
relative links only · rewrite inbound links on rename ·
retrieval is files + grep + index.md — no embeddings, BM25, rerankers, or alias indexes here.

**Single writer.** The main agent is the sole writer of `wiki/`. Subagents inspect and report only.

**Ship = update.** A change that invalidates a wiki page updates that page in the same commit; if a
change truly has no knowledge impact, say so with `* **No-impact**: <why>` under today's heading in
`wiki/log.md`, or an `Okf-Impact: none` commit trailer. `wiki/log.md` is the event log in the OKF
v0.3 shape: one `## YYYY-MM-DD` heading per day, newest first, each entry a `* **Kind**: Title` bullet.

**Maintenance.** To update, lint, audit, repair or migrate this knowledge base's structure, run `/okf`
if you have the okf skill — it knows the review anchor, the lint and the hooks. Without it, follow
the rules above and run `sh .okf/okf-py.sh lint` before finishing. Never build a second knowledge base.

**What is mechanized, honestly.** Where hooks are installed (Claude Code `.claude/settings.json`, Codex
`.codex/hooks.json`), they print this pointer, auto-log page edits, and at the end of a turn report
code changed this session (uncommitted or committed) with no wiki or log entry — a notice by default,
a block where the repo opts in. The git hooks lint staged pages and index entries (errors block), warn
on code-only commits, and advance the review anchor only when no unreviewed code commit lies behind
it; CI re-runs the lint. None of these judge knowledge quality — that is your job. Without hooks (an
agent that has none, or a lite repo): append log entries yourself and run the lint before finishing.
`.okf/` is repo-controlled code that runs on every edit, stop, and commit — review it as you would
`husky/` or CI config.
<!-- /okf:contract v6 -->
