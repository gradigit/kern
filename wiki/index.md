---
okf_version: "0.3"
title: "Kern Knowledge Base"
---

# Kern Knowledge Base

Agent-facing knowledge base for the Kern repository and the Windows rewrite program. Start here, follow the links, and grep the tree for distinctive terms.

## Pages
- [Kern Product Intent](product-intent.md) — Kern is a local-file, true-WYSIWYG Markdown editor that stays native and WebView-free, with deterministic round-trip and honest releases.
- [Kern Architecture](architecture.md) — Swift/AppKit/TextKit module map for Kern, centered on a monolithic markdown codec and an 8K-line editor controller with no platform seam.
- [Kern Benchmark Pipeline](benchmarks.md) — Benchmark suites, fixtures, claim-safety rules, and the supported and unsupported Kern-vs-Zed claims.
- [Windows Rewrite Stack Decision](windows-rewrite.md) — The shipped Rust, Win32, DirectWrite, GDI and pulldown-cmark stack and the original Windows design proposal.
- [Windows Benchmark Roster](windows-benchmark-roster.md) — Windows benchmark brackets and rivals: Zed as the headline rival, Sublime as the speed check, VS Code as the mass baseline, and Typora plus Obsidian as WYSIWYG peers.
- [Windows Benchmark Harness](windows-benchmark-harness.md) — Windows application startup, typing, scroll and view change measurements alongside the kern-bench library protocol.
- [Windows Bring-Up Evidence](windows-bring-up.md) — Native Windows observations, repeatable editor and packaging checks, and the limits of historical benchmark runs.
- [Windows v1 Scope](v1-scope.md) — Windows v1 acceptance criteria, tested capabilities, declared limits and release checks.
- [Swarm Orchestration Program](orchestration-program.md) — Per-work-unit swarm protocol with parallel research, single-writer builds, independent adversarial, technical, and regression reviews, and evidence-gated completion.
- [Evaluation Program](evaluation-program.md) — Pre-registered A/B designs for measuring whether the OKF knowledge base and agent skills actually help, with canaries, blinded judging, and kill criteria.

## Event log
See [log.md](log.md) for the chronological record of ingests, decisions, and no-impact entries.
