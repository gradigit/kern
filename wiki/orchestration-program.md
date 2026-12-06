---
type: method
title: Swarm Orchestration Program
description: Per-work-unit swarm protocol with parallel research, single-writer builds, independent adversarial, technical, and regression reviews, and evidence-gated completion.
tags: [orchestration, agents, swarm, reviews, process]
timestamp: 2026-12-07
status: verified
---
# Swarm Orchestration Program

## Five laws
1. **Parallelize reading; serialize writing.** One writer per coupled artifact, or disjoint file sets with a shared decision record.
2. **Reviews produce evidence, not opinions.** A finding without a repro, failing test, measurement, or file:line is a note.
3. **Deterministic gates outrank model judgment.** Tests, conformance, benchmarks, mutation scores, and the completion ledger decide.
4. **Every unit has a contract and a ledger.** Acceptance criteria before build; code/test/runtime evidence before completion.
5. **Measure the swarm against a matched baseline.** More agents is not a strategy without an A/B at equal budget.

## Work-unit loop
```
INTAKE -> RESEARCH (fan-out) -> PLAN -> PLAN-ATTACK (parallel) -> BUILD
 -> EVAL (parallel lanes) -> ADVERSARIAL + TECHNICAL + REGRESSION (parallel)
 -> BRAINSTORM -> REFINE -> RE-EVAL -> RECONCILE -> COMPOUND
```

## Roles
Scout/researcher (read-only), planner, plan adversary, builder (single writer per file set), independent test author for high-risk units, evaluation runner, adversarial reviewer, technical reviewer, regression reviewer, brainstormer, reconciler, scribe. The orchestrator writes briefs and state and merges; it does not do deep technical work.

## Context packet (every agent)
Identity (unit, role, run), objective (end state, not procedure), why, non-goals, repo state (root, branch, SHAs, platform, build/test commands), file scope (own/read/deny), prior decisions, prior findings (known, tried-and-failed, open questions), artifact pointers, acceptance criteria, eval contract (exact commands and thresholds), output contract (one file, schema), quality bar, boundaries (always/never/ask-first), budget, escalation, and the concrete task last.

Keep packets small: prefer file pointers over pasted content; one question per agent; state what *not* to investigate.

## Review gates
- **Adversarial:** hostile inputs, boundaries, fuzzing, huge files, rapid edits, undo/redo interleavings; every S1/S2 claim needs a repro.
- **Technical:** correctness, architecture, thread safety, memory/lifetime, complexity, spec conformance, security.
- **Regression:** full suite, conformance, typing gate, snapshots, benchmarks vs baseline, platform matrix.
- **Severity:** S1 data loss/crash/security blocks; S2 regression/perf cliff blocks unless explicitly deferred; S3 fix or defer; S4 backlog.

## Anti-patterns the protocol prevents
Parallel writers on coupled code, builder self-review, reviewers anchored on builder history, vague briefs, context dumping, prose-only review theater, open-ended agent debate, coverage-as-quality, tests written around the implementation, green by weakening, unbounded spawning, single-run verdicts, and unmatched swarm comparisons.

## Swarm effectiveness measurement
Compare against a **budget-matched single agent** (not a greedy single pass). Primary metric: first-pass gate success. Others: `pass^k`, escaped S1/S2 defects, review precision, rework rate, cost, wall-clock, human interventions. Start with the cheap experiment: replay historical diffs through a review swarm vs one reviewer and measure recall of known defects.

## Sources
[S1] Research report `swarm orchestration` (2026-12-07), citing https://antigravity.google/docs/swarm, https://www.anthropic.com/engineering/multi-agent-research-system, https://cognition.ai/blog/dont-build-multi-agents, https://arxiv.org/abs/2310.01798, https://arxiv.org/abs/2406.12045, https://www.trychroma.com/research/context-rot
