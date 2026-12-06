---
type: reference
title: Kern Architecture
description: Swift/AppKit/TextKit module map for Kern, centered on a monolithic markdown codec and an 8K-line editor controller with no platform seam.
tags: [architecture, swift, appkit, textkit]
timestamp: 2026-12-07
status: verified
---
# Kern Architecture

Kern is a single app target (`KernTextKit`, product `Kern`) plus one hosted XCTest bundle, generated from `project.yml` with XcodeGen. The app is 22 Swift source files (~24.8K LOC); the test bundle is 76 files (~26.2K LOC). [S1]

## Main components
| Area | File | LOC |
|---|---|---:|
| Editor controller and edit pipeline | `KernApp/Sources/Editor/NativeEditorViewController.swift` | ~8,099 |
| Markdown codec (block parser, inline parser, serializer) | `KernApp/Sources/Editor/NativeMarkdownCodec.swift` | ~7,892 |
| Rich attachments (image, math, Mermaid, external Mermaid CLI) | `KernApp/Sources/Editor/MarkdownRichAttachments.swift` | ~3,327 |
| Text view subclass (drawing, hit-testing, paste) | `KernApp/Sources/Editor/NativeMarkdownTextView.swift` | ~986 |
| Appearance, themes, fonts | `KernApp/Sources/Editor/NativeEditorAppearance.swift` | ~1,343 |
| Preferences window | `KernApp/Sources/App/NativeEditorPreferencesWindowController.swift` | ~967 |
| App shell, document, window | `AppDelegate.swift`, `EditorDocument.swift`, `EditorWindowController.swift` | ~1,760 total |

## Text system
TextKit 1 only: `NativeMarkdownTextView: NSTextView` with the stock `NSTextStorage`/`NSLayoutManager`/`NSTextContainer`. There is no custom layout manager and no TextKit 2. Non-contiguous layout is enabled. [S2]

## Editing model
The attributed string is the editing model. Import consumes Markdown markers and produces rendered glyphs plus semantic attributes in a custom `kern.*` namespace (50+ keys). Export reconstructs Markdown from those attributes. Edits re-import the current paragraph/line; export is a debounced full-document serialization on a background queue. [S3]

## Large documents
Staged open renders a bounded prefix above 250K UTF-16 chars, then background promotion slices parse and splice the rest under a 4.0 ms frame budget with viewport anchoring and adaptive step sizing. [S4]

## Platform coupling
17 of 22 app files import AppKit (~98% of app LOC). Only five files are Foundation-only: `NativeFindEngine`, `HeadingAnchors`, `KernTextAttributes`, `NativeEditorSyntaxVisibilityMode`, `WowInternalMetricsRecorder`. There is no `#if os(...)` conditional, no platform shim, and no core module; the markdown codec itself imports AppKit and uses `NSFont`, `NSParagraphStyle`, `NSTextTable`, and `NSTextAttachment`. [S5]

## Tests
74 `XCTestCase` classes. Lanes are gated by environment variables: exhaustive, snapshot, spec conformance, and perf. Snapshots are AppKit view bitmaps compared with Point-Free SnapshotTesting. Strict CommonMark/GFM conformance is checked against a Python `cmarkgfm` oracle. [S6]

## Why this matters for a port
There is no reusable platform-neutral core today. A Windows rewrite must extract a portable document/parse model before it can reuse any of the codec logic. See [Windows Rewrite Stack Decision](windows-rewrite.md).

## Sources
[S1] Local: project.yml; KernApp/Sources; KernTests
[S2] Local: KernApp/Sources/Editor/NativeMarkdownTextView.swift:11; NativeEditorViewController.swift:814
[S3] Local: KernApp/Sources/Editor/KernTextAttributes.swift:5-67; NativeMarkdownCodec.swift
[S4] Local: KernApp/Sources/Editor/NativeEditorViewController.swift:613-666, 1436-1631
[S5] Local: import scan over KernApp/Sources (17 AppKit, 5 Foundation-only)
[S6] Local: KernTests/TestGates.swift; scripts/test-native-editor.sh; scripts/spec_oracle_render.py
