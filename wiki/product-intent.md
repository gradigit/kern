---
type: concept
title: Kern Product Intent
description: Kern is a local-file, true-WYSIWYG Markdown editor that stays native and WebView-free, with deterministic round-trip and honest releases.
tags: [product, intent, wysiwyg, markdown]
timestamp: 2026-12-30
status: stable
---
# Kern Product Intent

Kern is a native WYSIWYG Markdown editor for macOS and Windows. Both apps open local Markdown files and let you edit the rendered document directly. The macOS app uses Swift, AppKit and TextKit. The Xcode project is still `KernTextKit`. The [Windows app](../windows/README.windows.md) uses Rust, Win32 and DirectWrite. See [Windows v1 scope](v1-scope.md) for the separate release criteria. [S1]

## What it is for
- Local files only, no project/workspace model. [S1]
- Both platforms default to WYSIWYG and offer hybrid syntax reveal and full source modes. [S2] The [Windows controls](../windows/USAGE.md) change the presentation of one Markdown buffer.
- GFM-first Markdown with optional Kern extensions. [S3]
- The native macOS codec handles import and export. [S1] Windows keeps Markdown in a [source buffer](../windows/crates/kern-core/src/buffer.rs) and preserves [original file bytes on a clean save](../windows/crates/kern-shell/tests/file_lifecycle.rs).

## Identity and anti-goals
- **No WebView, Electron, or Tauri.** The README, CONTRIBUTING, AGENTS.md, and dependency policy all state the native-only identity. Git history shows a deliberate pivot: commit `4f223c7` removed WebKit/CoreEditor. [S4]
- No preview-pane editing: the editing surface itself is rendered.

## What the author cares about beyond speed
- **Determinism:** "save back to deterministic markdown" is the core promise; idempotency is tested across option permutations. [S1][S5]
- **Craftsmanship:** pixel-level alignment specs, snapshot matrices, hand-drawn theme preview, reproducible icon generation, real-app screenshots. [S5]
- **Honesty and release discipline:** the unsigned/not-notarized posture is stated everywhere it matters, with an explicit "checksum is not publisher authentication" warning. [S6]
- **Image privacy.** Web previews are off by default. The [release guide](../docs/release/unsigned-dmg-security-posture.md) specifies HTTPS. The [Mac resolver](../KernApp/Sources/Editor/MarkdownRichAttachments.swift) recognizes both HTTP and HTTPS. The [Windows loader](../windows/crates/kern-shell/src/image/http.rs) follows the release guide for web previews and the Mac document-folder rule for local previews. [Decision](raw/windows-2026-12-30-preview-paths.txt).
- **Test-driven truth-seeking:** the suite is designed to fail when features are missing; exhaustive gates are treated as regression gates. [S7]

## Speed as an operational goal
"Fast" is defined by measurements, not slogans: staged open at 250K UTF-16 chars, a 4.0 ms frame budget for background promotion, in-app stage instrumentation, and claim-safe cross-editor benchmarks. See [Kern Benchmark Pipeline](benchmarks.md) and [Kern Architecture](architecture.md).

## Sources
[S1] Local: [Kern overview and platform guides](../README.md)
[S2] Local: docs/plans/native-editor-test-suite.md:18-22; KernApp/Sources/Editor/NativeEditorSyntaxVisibilityMode.swift
[S3] Local: KERN-MARKDOWN.md
[S4] Local: git log commit 4f223c7; CONTRIBUTING.md; AGENTS.md; docs/dependencies.md
[S5] Local: NATIVE-EDITOR-TEST-MATRIX.md; KernTests/NativeMarkdownCodecIdempotencyTests.swift
[S6] Local: docs/release/unsigned-dmg-security-posture.md
[S7] Local: docs/plans/native-editor-test-suite.md:7-14
