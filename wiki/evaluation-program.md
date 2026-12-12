---
type: method
title: Evaluation Program
description: Pre-registered A/B designs for measuring whether the OKF knowledge base and agent skills actually help, with canaries, blinded judging, and kill criteria.
tags: [evaluation, okf, skills, statistics, process]
timestamp: 2026-12-07
status: verified
---
# Evaluation Program

Two evaluations share one discipline: pre-register hypotheses, blind the judges, include harm canaries, cluster by task, and decide with confidence intervals rather than point estimates.

## OKF value evaluation
Question: does the OKF wiki plus AGENTS.md contract make an agent measurably better at working in this repo than the repo without it?

- **Arms:** control (no wiki, no `.okf/`, no contract) vs treatment (frozen wiki + contract). Hooks disabled in both primary arms; ablations isolate content vs pointer vs enforcement.
- **Leakage controls:** two independent trees, one-commit snapshots with identical metadata, no wiki commit in the control object database, string scans, closed-book probes.
- **Primary endpoint:** strict task success (all required rubric items, no forbidden claims), clustered by task.
- **Secondary:** tokens, wrong files opened, wall time.
- **Harm endpoint:** confidently-wrong rate with a 5pp non-inferiority margin, planted-error canaries, and a stale-wiki arm.
- **Decision rule:** adopt if the benefit CI lower bound > 0 and the point estimate ≥ 10pp, or tokens fall ≥ 20% with non-inferior success. Reject after two consecutive full studies fail.
- **Pilot:** ~132 runs (~7M tokens, ~$35) to estimate variance and judge agreement before a 400+ run study.

## Skills evaluation
Three tiers per skill:
- **T1 triggering:** paraphrase set plus near-miss and unrelated negatives; precision/recall/F1 from transcripts, not self-report.
- **T2 functional:** fixture tasks with deterministic graders and rubrics, conditions OFF/ON/PLACEBO.
- **T3 quality:** blinded pairwise A/B, win rate, token overhead, failure modes.
- **T4 robustness:** adversarial fixtures (stale state, false claims, conflicting artifacts).

Priority skills: forge-orchestrator, forge-builder, forge-research, study, okf, handoff, pickup, wrap, syncing-docs. Verdicts: useful and well crafted (F1 ≥ 0.90, T2 ≥ 80%, T3 win rate ≥ 0.60, overhead ≤ 1.3x, no P0 failures), needs improvement, not worth keeping, or inconclusive.

Static audit findings to fix first: no priority skill mentions OpenCode; project-relative cross-skill paths are wrong here; trigger collisions across skills; EVALUATIONS.md files are prose, not executable; several skills exceed their own line limits; okf enforcement assumes hooks that this runtime lacks.

## Pilot result (2026-12-13)
A minimal 4-task x 2-condition pilot was run with a pre-registered rubric: control 32/33 required facts (96.9%), treatment 33/33 (100%), no forbidden claims. The single difference was a detail (the `kern.*` attribute model). This is a ceiling-effect pilot with n=1 per cell, not evidence of benefit; a real signal needs harder change/debug tasks, multiple seeds, blinded grading, and a control snapshot without the wiki.

## Sources
[S1] Research reports `OKF evaluation` and `skills evaluation` (2026-12-07); ~/.claude/skills/okf/EVALUATIONS.md; ~/.claude/skills/testing-skills/SKILL.md
