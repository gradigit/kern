# Kern Knowledge Base

Agent-facing knowledge base for the Kern repository and the Windows rewrite program. Start here, follow the links, and grep the tree for distinctive terms.

## Pages
- [Kern Product Intent](product-intent.md) — Kern is a local-file, true-WYSIWYG Markdown editor that stays native and WebView-free, with deterministic round-trip and honest releases.
- [Kern Architecture](architecture.md) — Swift/AppKit/TextKit module map for Kern, centered on a monolithic markdown codec and an 8K-line editor controller with no platform seam.
- [Kern Benchmark Pipeline](benchmarks.md) — Benchmark suites, fixtures, claim-safety rules, and the supported and unsupported Kern-vs-Zed claims.
- [Windows Rewrite Stack Decision](windows-rewrite.md) — Rust with Win32, DirectWrite shaping, Direct2D rendering, a rope buffer, and MD4C is the recommended stack for the fastest WYSIWYG Markdown editor on Windows.
- [Windows Benchmark Roster](windows-benchmark-roster.md) — Windows benchmark brackets and rivals: Zed as the headline rival, Sublime as the speed check, VS Code as the mass baseline, and Typora plus Obsidian as WYSIWYG peers.
- [Windows Benchmark Harness](windows-benchmark-harness.md) — kern-bench v2 claim-safe harness with fixture hashing, environment capture, R-7 percentiles, a variance gate, noise-aware baseline regression, and a versioned JSON schema.
- [Windows Bring-Up Evidence](windows-bring-up.md) — First real Windows run of Kern on 2026-12-12 - MSVC build, launched window, verified typing and backspace by pixels and title, clean exit, native shell test suite.
- [Windows v1 Scope](v1-scope.md) — Definition of done for the Windows app - feature-complete, evidence-complete, consistent contract - with the shipped, open and declared-limitation table.
- [Swarm Orchestration Program](orchestration-program.md) — Per-work-unit swarm protocol with parallel research, single-writer builds, independent adversarial, technical, and regression reviews, and evidence-gated completion.
- [Evaluation Program](evaluation-program.md) — Pre-registered A/B designs for measuring whether the OKF knowledge base and agent skills actually help, with canaries, blinded judging, and kill criteria.

## Event log
See [log.md](log.md) for the chronological record of ingests, decisions, and no-impact entries.
