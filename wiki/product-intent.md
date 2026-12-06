---
type: concept
title: Kern Product Intent
description: Kern is a local-file, true-WYSIWYG Markdown editor that stays native and WebView-free, with deterministic round-trip and honest releases.
tags: [product, intent, wysiwyg, markdown]
timestamp: 2026-12-07
status: verified
---
# Kern Product Intent

Kern is a macOS-native WYSIWYG Markdown editor built on Swift, AppKit, and TextKit. You open a local `.md` file, edit rendered content directly, and save back to deterministic Markdown. The product and app name are `Kern`; the Xcode project/module is still `KernTextKit`. [S1]

## What it is for
- Local files only, no project/workspace model. [S1]
- True WYSIWYG as the default editing mode, with a hybrid syntax-reveal mode and a full source mode. [S2]
- GFM-first Markdown with optional Kern extensions. [S3]
- Deterministic import/export through a native codec. [S1]

## Identity and anti-goals
- **No WebView, Electron, or Tauri.** The README, CONTRIBUTING, AGENTS.md, and dependency policy all state the native-only identity. Git history shows a deliberate pivot: commit `4f223c7` removed WebKit/CoreEditor. [S4]
- No preview-pane editing: the editing surface itself is rendered.

## What the author cares about beyond speed
- **Determinism:** "save back to deterministic markdown" is the core promise; idempotency is tested across option permutations. [S1][S5]
- **Craftsmanship:** pixel-level alignment specs, snapshot matrices, hand-drawn theme preview, reproducible icon generation, real-app screenshots. [S5]
- **Honesty and release discipline:** the unsigned/not-notarized posture is stated everywhere it matters, with an explicit "checksum is not publisher authentication" warning. [S6]
- **Privacy:** remote images are off by default and HTTPS-only when enabled. [S6]
- **Test-driven truth-seeking:** the suite is designed to fail when features are missing; exhaustive gates are treated as regression gates. [S7]

## Speed as an operational goal
"Fast" is defined by measurements, not slogans: staged open at 250K UTF-16 chars, a 4.0 ms frame budget for background promotion, in-app stage instrumentation, and claim-safe cross-editor benchmarks. See [Kern Benchmark Pipeline](benchmarks.md) and [Kern Architecture](architecture.md).

## Sources
[S1] Local: README.md:7-21, 52-62
[S2] Local: docs/plans/native-editor-test-suite.md:18-22; KernApp/Sources/Editor/NativeEditorSyntaxVisibilityMode.swift
[S3] Local: KERN-MARKDOWN.md
[S4] Local: git log commit 4f223c7; CONTRIBUTING.md; AGENTS.md; docs/dependencies.md
[S5] Local: NATIVE-EDITOR-TEST-MATRIX.md; KernTests/NativeMarkdownCodecIdempotencyTests.swift
[S6] Local: docs/release/unsigned-dmg-security-posture.md
[S7] Local: docs/plans/native-editor-test-suite.md:7-14
