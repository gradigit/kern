---
type: decision
title: Windows Rewrite Stack Decision
description: The shipped Rust, Win32, DirectWrite, GDI and pulldown-cmark stack and the original Windows design proposal.
tags: [windows, rust, directwrite, architecture, decision]
timestamp: 2026-12-29
status: stable
---
# Windows Rewrite Stack Decision

## Shipped implementation

The [Windows workspace](../windows/Cargo.toml) uses Rust, Ropey and the [vendored pulldown-cmark parser](../windows/vendor/pulldown-cmark/PATCHES.md). The [Win32 host](../windows/crates/kern-shell/src/win32.rs) draws text through [DirectWrite bitmap targets](../windows/crates/kern-shell/src/dwrite_com.rs) in a [GDI frame](../windows/crates/kern-shell/src/gdi.rs). GDI can also measure and draw text on its own. Input uses [IMM composition](../windows/crates/kern-shell/src/ime.rs).

A [Win32 frame](../windows/crates/kern-shell/src/win32/frame.rs) owns a [group of editor windows](../windows/crates/kern-shell/src/desktop.rs). A tab has its own App, find fields, file watcher and history. Switching hides the old child and drops its drawing surface. Detaching re-parents the same child. Group close runs each editor's normal close and save protocol before destroying any documents. The [tab strip](../windows/crates/kern-shell/src/win32/frame/strip.rs) appears on the second tab. Use `-CheckTabs` in the [desktop test](../windows/scripts/test-ui-windows.ps1) for duplicate paths, cancellation, history and detaching. The single-document test API still has the in-place New command.

The [heading sidebar](../windows/crates/kern-shell/src/win32/frame/sidebar.rs) follows the [macOS editor](../KernApp/Sources/Editor/NativeEditorViewController.swift). The preference starts on, empty outlines take no space, and selecting a heading jumps into its visible text. [The row index](../windows/crates/kern-shell/src/outline/sidebar.rs) updates from the last changed block range and resolves labels on demand. The native list reuses the alternate Markdown index in source view when available. Run `-CheckSidebar` in the [Windows script](../windows/scripts/test-ui-windows.ps1) for focus, navigation and persistence. [Shortcut sources and decisions](raw/windows-2026-12-29-shortcuts.txt) explain the [Windows bindings](../windows/USAGE.md) and how they preserve AltGr.

The [block index](../windows/crates/kern-core/src/block_index.rs) and [layout engine](../windows/crates/kern-layout/src/engine.rs) update incrementally. [Switching views](../windows/crates/kern-view/src/state.rs) preserves the rope, revision and history. The first switch builds an alternate projection. Unchanged sparse projections with up to 300,000 blocks and 384 resident maps can be reused until an edit or a metrics change. See [editing regressions](../windows/crates/kern-shell/tests/document_layout.rs) and the [Windows evidence](windows-bring-up.md).

The [interactive layout](../windows/crates/kern-layout/src/engine/viewport.rs) switches to on-demand shaping at 1,024 blocks or 32,768 Unicode scalar values, including when a large paste crosses that threshold. The [view](../windows/crates/kern-view/src/state.rs) prepares the screen, neighboring pages and selection endpoints before querying geometry. Offscreen heights and line counts start as estimates. Exact measurements survive eviction until a reflow. [Page tests](../windows/crates/kern-shell/tests/windowed_layout.rs) compare visible lines and caret positions against a complete layout. Use the complete engine for callers that need exact geometry at arbitrary positions.

The [interactive index](../windows/crates/kern-core/src/block_index/pages.rs) splits constructs over 32,768 Unicode scalar values into layout pages. Each page records its logical Markdown kind, line and block boundaries. Pages share [inline matches](../windows/crates/kern-core/src/inline.rs) and [block marker positions](../windows/crates/kern-core/src/decoration.rs). Images and math keep their entire source span on one page. [Projection tests](../windows/crates/kern-core/tests/long_markdown.rs) compare the display, styles, widgets and reveal behavior against the unpaged parser. [Rendered editing](../windows/crates/kern-view/src/state/rendered.rs) protects both ends of a style or code fence. Source view also packs short lines into pages. The rope retains the hard lines. Edits in plain lines and ordinary code can keep adjacent pages and their hashes. A possible new or removed closing fence requires a rescan. [Index tests](../windows/crates/kern-shell/tests/oversized_blocks.rs) compare constructs, bytes and grapheme boundaries against a fresh scan. The strict parser and [differential oracle](../windows/crates/kern-core/tests/block_differential.rs) retain their original block boundaries.

[DirectWrite](../windows/crates/kern-shell/src/dwrite_com.rs) shares a bounded layout cache between shaping and paint. The [retained frame](../windows/crates/kern-shell/src/win32.rs) uses the bitmap target's own memory DC for the background and text. [Windows pixel tests](../windows/crates/kern-shell/src/win32/tests.rs) compare incremental paint against a fresh frame. A [paint plan comparison](../windows/crates/kern-shell/src/paint.rs) limits repaint to changed rows when the frame permits. The [automation provider](../windows/crates/kern-shell/src/uia.rs) publishes a shared rope snapshot and [visible text geometry](../windows/crates/kern-shell/src/a11y/visible.rs). A client asking for the whole Value can still require a contiguous document.

The [native link and image editor](../windows/crates/kern-shell/src/win32/links.rs) adds dedicated controls alongside Markdown editing. [Dialog replies](../windows/crates/kern-shell/src/app/links.rs) must still refer to the same document, revision and selection. The [parser](../windows/crates/kern-core/src/inline.rs) supplies the label's source range so an address edit keeps formatting and literal brackets. [Tests](../windows/crates/kern-shell/tests/link_editing.rs) cover Unicode, references, undo, and stale replies. The [Windows UI test](../windows/scripts/test-ui-windows.ps1) uses `-CheckLinks` to interact with actual controls and verify saved Markdown.

[Image loading](../windows/crates/kern-shell/src/image.rs) follows [Mac attachment limits](../KernApp/Sources/Editor/MarkdownRichAttachments.swift). Visible placeholders queue [background work](../windows/crates/kern-shell/src/image/background.rs) and a private receiver supplies the matching editor. [Widget remeasurement](../windows/crates/kern-layout/src/engine/viewport.rs) preserves unmodified blocks, the viewport and typing history. Web images require Settings → Attachments. Turning them off invalidates pending results and removes cached web pixels. [WinHTTP requests](../windows/crates/kern-shell/src/image/http.rs) disable automatic authentication and cookies using Microsoft's [documented flags](https://learn.microsoft.com/en-us/windows/win32/winhttp/option-flags). PNG decoding expands the channels in place. [Windows codecs](../windows/crates/kern-shell/src/image/wic.rs) accept JPEG, GIF, TIFF and BMP signatures, using the first frame and applying camera orientation. [Blit cache](../windows/crates/kern-shell/src/image/raster.rs) entries hold only weak references to source images. The [Windows script](../windows/scripts/test-ui-windows.ps1) accepts `-CheckImages` to exercise all five codecs and late or cached replies on a private loopback connection.

[Equations](../windows/crates/kern-layout/src/math.rs) use [Unicode normalization](../windows/crates/kern-core/src/math.rs). The [inline parser](../windows/crates/kern-core/src/inline.rs) leaves backslashes inside math to the normalizer. A document [projection](../windows/crates/kern-core/src/decoration/tasks.rs) keeps internal hard breaks inside a single attachment when both `$$` delimiters stand alone. Row ranges stay in normalized UTF-8 and move with the block cache. [Paint](../windows/crates/kern-shell/src/app.rs) visits only visible rows. [Font choices and Win32 references](raw/windows-2026-12-29-formula-fonts.txt) distinguish inline text from panels. [Document layout regressions](../windows/crates/kern-shell/tests/document_layout.rs) cover reflow, source editing and undo. [Windows UI tests](../windows/scripts/test-ui-windows.ps1) include `-CheckMath` in `-CheckRich`.

[Mermaid attachments](../windows/crates/kern-core/src/mermaid/editor.rs) keep the fence body for [native sequences](../windows/crates/kern-layout/src/mermaid/sequence.rs) and [monospace rendering](../windows/crates/kern-layout/src/mermaid/text.rs). The [Mac mode and score](../KernApp/Sources/Editor/MarkdownRichAttachments.swift) drive Auto. The [shared cache](../windows/crates/kern-shell/src/image/diagrams.rs) reuses geometry by source, width and font metrics. The [Windows test](../windows/scripts/test-ui-windows.ps1) accepts `-CheckDiagrams` or `-CheckRich`.

[Official External](../windows/crates/kern-shell/src/image/official.rs) shares the visible image queue with its own worker and reuses PNGs across launches. [Process lifetime](../windows/crates/kern-shell/src/image/official/process.rs) follows these [Windows references](raw/windows-2026-12-29-mermaid.txt). The [native test](../windows/scripts/test-ui-windows.ps1) checks arguments, image presentation, disk reuse and selective clearing using a local stand-in. No browser or npm is required for this test.

[Save policy](raw/windows-2026-12-29-save-policy.txt) keeps Save, Save As and autosave source-preserving. [Export Markdown](../windows/crates/kern-shell/src/app/export.rs) snapshots the rope, settings and encoding. A [Windows worker](../windows/crates/kern-shell/src/win32/export.rs) writes a separate file and finishes on exit. [The converter](../windows/crates/kern-core/src/export.rs) modifies parsed markers while copying unrelated source. [Option tests](../windows/crates/kern-core/tests/export.rs) include the [Mac task](../KernTests/NativeMarkdownCodecOptionsTests.swift) and [callout](../KernTests/NativeMarkdownCodecCalloutTests.swift) examples. The [native test](../windows/scripts/test-ui-windows.ps1) accepts `-CheckExport` or `-CheckFiles`.

[Table layout](../windows/crates/kern-layout/src/table.rs) reuses the same shaped clusters for fitting and wrapping. One row occupies one height entry. Its [wrapped cell lines](../windows/crates/kern-layout/src/table/cells.rs) carry the individual baselines and caret stops used by [paint](../windows/crates/kern-shell/src/app.rs), [hit testing](../windows/crates/kern-layout/src/hit.rs) and [UI Automation](../windows/crates/kern-shell/src/a11y/visible.rs). Large grids share equal column widths across pages. [Tab and Enter](../windows/crates/kern-view/src/state/table.rs) use the [source row separators](../windows/crates/kern-core/src/block_index.rs) even when the destination is outside the resident layout. [Interactive inline parsing](../windows/crates/kern-core/src/inline.rs) protects literal pipes in code to match the [Mac codec](../KernApp/Sources/Editor/NativeMarkdownCodec.swift). The [cache key](../windows/crates/kern-core/src/cache.rs) distinguishes that extension from [strict GFM](../windows/crates/kern-core/tests/spec_conformance.rs). [A shared-cache regression](../windows/crates/kern-core/tests/long_markdown.rs) alternates both interpretations of identical source. [Geometry tests](../windows/crates/kern-shell/tests/document_layout.rs) compare incremental and fresh layout, selection, link hits and IME placement. [Image tests](../windows/crates/kern-shell/tests/images.rs) check proportional sizing inside cells.

[Callout and checkbox projection](../windows/crates/kern-core/src/decoration/tasks.rs) runs after strict decoration for document layout. [Code coloring](../windows/crates/kern-shell/src/syntax.rs) runs on visible fences. [Regression tests](../windows/crates/kern-shell/tests/rich_blocks.rs) check geometry, editing and source preservation.

The [theme generator](../windows/scripts/gen-themes.py) reads the [Mac preset source](../KernApp/Sources/Editor/NativeEditorAppearance.swift). Run `python3 scripts/gen-themes.py --check` under `windows/` after editing it. The [native appearance host](../windows/crates/kern-shell/src/win32/appearance.rs) reads the OS foreground and high contrast mode and updates the frame when Windows broadcasts a change. [Custom JSON](../windows/crates/kern-shell/src/theme/custom.rs) persists in the settings file and applies font overrides only at import. [The desktop test](../windows/scripts/test-ui-windows.ps1) checks Graphite editor and sidebar pixels, imports a theme through the common file picker and switches tabs after relaunch.

The [desktop settings window](../windows/crates/kern-shell/src/win32/preferences.rs) is modeless. Windows handles focus and navigation through `IsDialogMessageW`. The [painted sheet](../windows/crates/kern-shell/src/settings_sheet.rs) remains available to embedded hosts. [View changes](../windows/crates/kern-shell/src/app.rs) follow the persisted syntax preference. The [Mac app](../KernApp/Sources/App/main.swift) enables heading and ordered checkboxes during normal startup and disables them only for the UI test baseline. [Task projection](../windows/crates/kern-core/src/decoration/tasks.rs) follows these settings without changing the parse or the revision. Both [resident](../windows/crates/kern-layout/src/engine.rs) and [sparse](../windows/crates/kern-layout/src/engine/viewport.rs) layouts must invalidate their maps on an option change.

The [Windows typography controls](../windows/crates/kern-shell/src/win32/typography.rs) use the native font dialog, keyboard zoom and accumulated Ctrl+wheel deltas. The host coalesces repeated zoom saves. [DirectWrite](../windows/crates/kern-shell/src/dwrite_com.rs) recreates the body family at startup, on settings changes and when the window DPI changes. Source and code retain the monospace face. [Settings tests](../windows/crates/kern-shell/tests/settings_sheet.rs) exercise mouse cancellation, keyboard changes and persisted Unicode names. [Menu tests](../windows/crates/kern-shell/src/menu.rs) reserve Exit's ID even though it has no Ctrl binding.

The [shell](../windows/crates/kern-shell/src/app.rs) starts in rendered mode. The lower-level [editor constructors](../windows/crates/kern-view/src/state.rs) also support hybrid mode. Use `state.reveal()` when comparing against a fresh layout. [Rendered edits](../windows/crates/kern-view/src/state/rendered.rs) operate on visible graphemes and protect surviving inline styles at both endpoints. [Typing shortcuts](../windows/crates/kern-view/src/state/typing.rs) wait for input before adding paired markers. Explicit source replacements still operate on exact bytes. [Tests](../windows/crates/kern-shell/tests/rendered_editing.rs) include multi-codepoint text, IME commit, split links and redo with a collapsed image.

[File monitoring](../windows/crates/kern-shell/src/app/files.rs) observes size and timestamps in a worker. Automatic reload requires a clean editor and two matching samples. An opt-in autosave stages a [synced sibling](../windows/crates/kern-shell/src/file.rs) and compares saved bytes after the flush, including when timestamps match. Only the final replacement shares a lock with input. Edits revoke a pending write or advance the save point if it committed first. See the [Windows file scenarios](../windows/scripts/test-ui-windows.ps1) and [limits](../windows/LIMITATIONS.md).

[Reference resolution](../windows/crates/kern-core/src/definitions.rs) can reuse the last parse when the [edit window](../windows/crates/kern-core/src/block_index.rs) preserves candidate blocks and complete unedited blank lines isolate the change. The editor, layout and outline share that decision. Check [full-text differential tests](../windows/crates/kern-core/tests/definition_edits.rs) for multiline labels, partial whitespace, setext promotion, a final backslash in a URL and fences. The [Windows probe](../windows/scripts/measure-windows.ps1) accepts `-ReferenceEdits` to exercise Enter, undo, brackets and colon before a distant definition. Compare [raw timings](raw/windows-2026-12-29-references-runs.csv) with the [environment and binary IDs](raw/windows-2026-12-29-references-environment.json). Three alternating runs per build during the Linux suite are exploratory.

## Review notes for the Windows editor

- For an edit that works in a command test but fails at the keyboard, trace the [native virtual keys and message routing](../windows/crates/kern-shell/src/win32.rs), [menu shortcuts](../windows/crates/kern-shell/src/menu.rs) and [native search fields](../windows/crates/kern-shell/src/win32/find.rs). A focused search field owns its selection and undo. The [host regressions](../windows/crates/kern-shell/src/win32/tests.rs) exercise that distinction.
- For a discrepancy between the corpus and editor rendering, check [document layout](../windows/crates/kern-shell/src/metrics.rs). [Task extensions](../windows/crates/kern-core/src/decoration/tasks.rs), [table fitting](../windows/crates/kern-layout/src/table.rs) and [extra paragraph rows](../windows/crates/kern-view/src/paragraphs.rs) operate on the editor presentation. The [pinned corpus](../windows/crates/kern-core/tests/spec_conformance.rs) checks the core path separately.
- For file or clipboard failures, check the [application effects](../windows/crates/kern-shell/src/app.rs) as well as the [host](../windows/crates/kern-shell/src/win32.rs). Cut waits for a successful transfer and rechecks document identity, revision and selection. Save compares the last saved bytes before [atomic replacement](../windows/crates/kern-shell/src/file.rs). Declining an overwrite cancels the pending close. See the [file lifecycle](../windows/crates/kern-shell/tests/file_lifecycle.rs) and [clipboard tests](../windows/crates/kern-shell/tests/editing.rs).

## Original proposal

The following records the initial design and its experiments. Direct2D, a DXGI swap chain, MD4C and the background worker plan remained proposals. The historical timing targets below have no bearing on current performance claims. See the [claims policy](../windows/benchmarks/CLAIMS-TEMPLATE.md).

Build the Windows Kern as a native Rust application:
- **Window/UI:** Win32 via `windows-rs` (no XAML shell).
- **Text shaping:** DirectWrite (`IDWriteTextAnalyzer`, per-block `IDWriteTextLayout`).
- **Rendering:** Direct2D/D3D with a DXGI flip-model swap chain, glyph atlas, and dirty-rect presents.
- **Buffer:** a rope with per-node line and UTF-16 summaries (`ropey` to start; a Zed-style SumTree rope if cheap snapshots are needed).
- **Markdown:** MD4C via FFI on the hot path; `pulldown-cmark` as the pure-Rust fallback.
- **Model:** Markdown source is canonical; a derived block tree holds attributed spans; only the dirty block is reparsed and only visible blocks are inline-parsed and laid out.

## Why
- **Rust vs C++:** at runtime they are peers (no GC). Rust wins on memory safety and on the availability of the text/parser crates this project needs. C++ wins on Windows UI maturity; keep the UI layer thin and call DirectWrite/Direct2D directly.
- **Not RichEdit/WinUI:** RichEdit degrades badly on large documents (a 50 MB document took about a minute in a Microsoft Q&A report), and TOM decoration is O(N^2) if done naively. It is an MVP option, not the final engine.
- **Not WebView2:** Electron/WebView WYSIWYG editors (Typora, Obsidian) already struggle on multi-MB documents; a WebView would violate Kern's native identity.
- **Not Swift on Windows:** the toolchain works, but there is no AppKit/TextKit/SwiftUI, so the entire UI and text engine would still need to be built.

## Local evidence (this machine, Kern's 3.8 MB fixture)
| Eval | Result |
|---|---:|
| MD4C (C) parse all GFM events | 10.5 ms |
| pulldown-cmark (Rust) parse all events | 13.4 ms |
| comrak (Rust) parse to GFM AST | 33.8 ms |
| Rope, 2000 random edits | 2.4 ms |
| Flat `Vec<char>`, same edits | 310 ms |
| Gap buffer, same edits | 484 ms |

The buffer choice is worth ~130x on edit-heavy workloads; MD4C is ~27% faster than pulldown-cmark. [S1]

## Architecture blueprint
- **UI thread** owns buffer, selection, caret, IME (TSF), viewport, and layout cache.
- **Parser workers** consume immutable rope snapshots and return version-tagged block/inline results; stale results are discarded.
- **Layout workers** build per-block DirectWrite layouts keyed by `(block hash, width, font, DPI, theme)`; a height summary tree maps scroll offset to block in O(log n).
- **Renderer** replays per-block command lists, uses a glyph atlas, and presents with `SetMaximumFrameLatency(1)`.
- **Budget:** app-side keystroke-to-present ≤ 8 ms P99 (one 120 Hz frame); first paint of a 10 MB file ≤ 100 ms; full parse in the background.

## What to port from the macOS Kern
- **Keep:** the product contract, codec semantics and test corpus (CommonMark/GFM JSON, golden fixtures, idempotency), settings semantics, claim-safety methodology, staged-open invariants, and the exhaustive typing-matrix concept.
- **Port:** the parser/exporter as a platform-neutral core; file lifecycle (atomic save, debounce, encoding detection); benchmark suites and schema.
- **Discard:** AppKit/TextKit views, NSDocument, NSWorkspace, AppleScript benchmark scripts, `defaults` preference plumbing, and DMG/notarization tooling.

## Implementation status
KU-win-001 (2026-12-07) created the `windows/` Cargo workspace: a rope-backed `TextBuffer` on ropey's line tree (CRLF-aware line content, UTF-16 conversions, O(1) snapshots, `Send + Sync`), a GFM `pulldown-cmark` baseline parser with source offsets, and a benchmark binary. Gates: 29 tests, clippy and fmt clean. Measured on the 3.8 MB fixture: rope build 3.0 ms, parse 30.0 ms (423K events), 2,000 random edits 0.60 ms (rope) vs 261.8 ms (`Vec<char>`) vs 2311.6 ms (flat `String`, including UTF-8 boundary resolution). The structural rope speedup is ~438x; the flat-String ratio (~3863x) is inflated by the per-edit UTF-8 scan. [S2]

KU-win-004 added a block index and incremental Markdown reparser: a line-oriented scanner with container-stack convergence, dirty-range expansion, and a proven `incremental == full` invariant (seeded fuzz, plus a pulldown-cmark block-structure differential oracle). A true mid-document paragraph edit reparses in ~0.11 ms vs ~28.3 ms for a full parse (~268x); the worst case (a 100k-item list with no blank lines) is ~1x a full rebuild until resume checkpoints land. [S3]

KU-win-005 extended the block model with a leaf kind, content hash, and container path, and added inline spans (emphasis, strong, code, links, images, autolinks, strikethrough, escapes) in document byte offsets. After the block-index refactor, incremental reparse measured ~0.051 ms, about 0.2% of a 27-31 ms full parse (~500-590x depending on the run; full-parse noise dominates). Known deferred gaps: cross-block reference links and ancestor-preserving span metadata. [S4]

KU-win-006 added document-scoped reference definitions and cross-block resolution for full, collapsed, shortcut, and image references. Label matching uses `unicase` (the same comparison as pulldown-cmark) over ASCII-whitespace-normalized labels; the definition map is cached on the block index and invalidated by edits. Adversarial review found two S2 block-boundary bugs (definition continuation lines, table continuation rows) that were fixed with regression tests; a whole-document sweep now costs ~1.1x a shared-map parse instead of 36-137x. [S5]

KU-win-007 added a bounded inline-span cache keyed by block content hash, byte start, definitions fingerprint, and parser version. Review found an S1 char-vs-byte key bug that served stale spans after multibyte edits; it was fixed with a regression test. A hit costs ~16-20x less than a cold inline parse. [S6]

KU-win-008 added the decoration model: an arena tree that preserves ancestor constructs, link/image targets with resolved definitions, and exactly-tiling `Text`/`Hidden`/`Widget` pieces with ancestry-composed styles and caret-based marker reveal. Review found an S1 escape leak inside hidden markers and an S2 span-path regression; both were fixed (span output byte-identical, timing back to baseline, semantic oracle added). Block-level hiding is deferred. [S7]

KU-win-009 added block-level decoration: `HiddenBlock` roles for heading hashes, setext underlines, quote markers, list markers, task boxes (with checked state), table delimiters, code fences, definitions, and thematic breaks, with line-scoped caret reveal. Review found over-hiding of non-definition lines, indentation/tab gaps, and two performance cliffs; fixes cut the definition scan from 3.05 s to 10.6 ms and table claim merging from 39.1 ms to 1.3 ms. [S8]

KU-win-010 added the external conformance lane: all 1,322 pinned CommonMark/GFM spec examples run through the block index and decoration with bidirectional marker assertions, document-coverage checks, and 77 reviewed golden entries; it exposed and fixed two real block-scanner bugs (setext lazy continuation; list markers more than 3 columns past content start). A scoped `cargo-mutants` gate covers inline/decoration/cache; a bounded `cache.rs` run caught 16/16 viable mutants. [S9]

KU-win-011 made the inline cache store the full `InlineParse` (tree, links, spans) and added `decorate_block_cached`. A warm decoration sweep costs ~2x less than an uncached one (1.1 ms vs 2.3 ms for the sampled blocks); a cold tree parse is ~1.35x a span-only parse. Review found a stale `def_epoch` identity gap, fixed by keying on `DefinitionMap::identity()` (which covers attribution the fingerprint ignores). [S10]

KU-win-012 added the display map: source byte offsets <-> display UTF-16 offsets with affinity, atomic widgets, surrogate-safe clamping, line segmentation, range mapping, caret normalization, and a canonical display string. All 1,322 spec examples build maps under invariant checks (8,537 maps, 39,109 entries). A CR/CRLF line bug, overflow at extreme `display_base`, and an oracle that trusted the map were found by review and fixed; `display_map_ms` is ~1.6 ms over the cached decoration path. [S11]

KU-win-013 added `kern-layout` M0: a `TextMetrics` abstraction with mock metrics, greedy wrapping into tiled line boxes, a height-summary index for exact scroll mapping, viewport computation, and bidirectional hit testing. Review found an S2 hit-test clamp bug, fractional-height inconsistencies, and empty-line geometry gaps; all were fixed. A full layout build of the 3.8 MB fixture is ~230 ms (27,096 blocks, 56,454 lines), so incremental layout and reusable display maps are the next performance unit. [S12]

KU-win-014 added `kern-view` M0: editor state, caret with affinity, selection, motion/edit/undo commands, and reveal-aware layout. Review found an S2 affinity bug in vertical motion and Home/End, non-atomic widget deletion, and test-independence gaps; all were fixed. Commands still rebuild the full layout (~290-330 ms each, ~3.9 commands/s on 3.8 MB), so incremental layout is the next blocker. [S13]

KU-win-015 added `LayoutEngine`, an incremental layout layer that reuses block slots by id, content hash, reveal key, and definitions stamp, with block-relative storage and exact height-summary updates. A one-block sync is ~4.2 ms vs a ~247 ms full build (59.5x, gate 20x); idle sync is 0.07 ms. Review found three S2s (edit-delta derivation, absolute reveal key, zero-block definition refresh) which were fixed and re-verified. Blocks carrying block-level claims still pay a definition-map rebuild until a `kern-core` seam lands. [S14]

KU-win-016 added the `kern-core` definition seam (caller-supplied map/spans, `DefinitionMap::rebase`, `BlockIndex::last_edit`) and moved `kern-view` onto `LayoutEngine::sync` with a retained rebased map. Mixed command throughput rose from 3.9 to ~124 commands/s (31.6x) and marker-block sync fell from 31-35 ms to 6.1 ms. Review found two S2s around multi-line definitions crossing block boundaries, plus a constructor revision bug; all were fixed and re-verified against fuzz harnesses. Remaining keystroke cost is dominated by `apply_edit` (~16.5 ms). [S15]

KU-win-017 added `kern-shell` M0: a headless app state machine (events -> effects -> paint plan), a pure keymap in `kern-view`, and a thin Win32/GDI host (window, message loop, double-buffered paint, keyboard, wheel, resize coalescing, open/save with a dirty guard). It type-checks for `x86_64-pc-windows-gnu` but has not been run on Windows. Review found three S2s (save-failure title drift, empty-document caret, silent discard of unsaved edits) plus resize and paint-scan costs; all were fixed. [S16]

KU-win-018 completed the file lifecycle: Open/Save As dialogs, save-point dirty tracking, close/quit save-discard-cancel prompts (including WM_QUERYENDSESSION), and atomic writes that preserve permissions and write through symlinks (ReplaceFileW on Windows). It also added a PowerShell smoke script and a windows-latest CI workflow. Review found S2 save/close/title races and metadata loss in the atomic write; all were fixed. Windows-only paths remain type-checked, not run. [S17]

KU-win-019 added shell editing M1: selection model and painting, mouse selection (click/drag/shift/double/triple/wheel with autoscroll), plain-text clipboard copy/cut/paste, focus-driven caret, and a native scrollbar, with the Win32 bindings type-checked for the GNU target. Review found a High `select_line` coordinate bug and an S2 widget-selection bug; both were fixed with regression tests. [S18]

KU-win-020 added file fidelity: detection and round-trip of UTF-8 (with/without BOM), UTF-16 LE/BE, and a Latin-1 fallback, plus LF/CRLF/CR line-ending preservation. Unedited documents save their original bytes unchanged; a lossy decode warns before the first rewritten save. Review found that repaired decodes were silently written on save and a false round-trip claim; both were fixed. [S19]

KU-win-021 added the find bar: smart-case matching, next/previous with wrap, hit painting, and a viewport-shrinking strip, with the Win32 strip type-checked. Review found the case-insensitive path allocated a folded document plus a 24-byte-per-byte origin table (256 MB peak on 10 MiB); it was replaced by a streaming KMP scan, cutting a query on the 3.8 MB fixture from ~100 ms to ~0.3-0.5 ms and memory from +92.8 MB to +384 kB. [S20]

KU-win-022 added replace and replace-all: a replacement field in the find strip, exact-range replace-one, and non-cascading replace-all as a single undoable edit. Review found replace-one could corrupt widgets/CRLF because it edited the normalized selection, and undo drifted the selection; both were fixed with an exact `ReplaceRange` edit and recorded selections. [S21]

KU-win-023 added IME composition and a DPI metrics seam: a source-anchored composition overlay (set/update/commit/cancel, underlined paint, never part of the document), a headless IME message state machine for `WM_CHAR`/`WM_IME_CHAR`, and `set_metrics` through the layout engine and editor state with caret preservation. Review found composition invisible on an empty document and possible IME double-insert; both were fixed. Real IME message order still needs a Windows host with a CJK IME. [S22]

KU-win-024 added packaging basics: a PerMonitorV2/long-path/common-controls manifest, a generated multi-size `.ico` (DIBs for small sizes, PNG for 256), a version resource single-sourced from the crate, a resource-embedding build path that degrades to a warning without `windres`, a portable-zip script with version verification, and a CI artifact step. Review found the packaging tests were mutation-blind and CI could ship a resource-less zip; both were fixed (16/16 mutations now fail). Actual resource compilation and packaging remain Windows-only. [S23]

KU-win-025 evolved `TextMetrics` for shaping: a defaulted `shape` returning cluster ranges, per-cluster advances and a run total (so cross-cluster kerning reaches line width), plus replay/golden infrastructure. Defaults reproduce the previous layout exactly (39 A/B entries identical against HEAD). Review found the run advance was consumed per cluster, replay keyed clusters by text, and the JSON loader could panic; all were fixed, with replay moved to dev-only serde fixtures. [S24]

KU-win-026 wired the renderer to the shaped model: a public caret-stop walk shared by layout, view, and shell; per-line stop caching; `CachingMetrics` in the host; a shaped paint-plan golden; and GDI host fixes (single font, baseline draw, clipping, buffer reuse, style variants) that remain type-checked only. Review found shaped-cluster hit-span errors and non-monotone stops under a legal kerning residual; both were fixed with clustered-metrics differential tests. [S25]

KU-win-027 added persistent settings and theming: a versioned JSON config (theme, font size, tab width, readable width) with platform config paths, atomic saves, per-field fallback and future-version read-only handling; light/dark/high-contrast/custom palettes; font size applied through the metrics seam; and tab width through a metrics wrapper. Review found overlay contrast as low as 1.07:1 and app/host font duplication; both were fixed (worst case now 5.05:1 text, 5.45:1 caret). [S26]

KU-win-028 added an in-window settings sheet (Ctrl+comma) with modal key routing, runtime switching of theme/font size/tab width/readable width, coalesced config saves, and GDI overlay painting (type-checked only). Review found palette-only changes were forcing a metrics rebuild and retained brushes could go stale; both were fixed, with saves now coalesced on sheet close. [S27]

KU-win-029 added link handling and a status line: enclosing-link resolution at a source offset, Ctrl+click open with a URL scheme policy, a bottom status strip (path, dirty, line:column, selection, encoding, line ending) that shrinks the viewport, and Win32 `ShellExecuteW`/hand-cursor/status painting (type-checked only). Review found status-row clicks leaking into the document, a missing repaint after save, and a loose URL policy; all were fixed, and per-block link and encoding scans are now cached. [S28]

KU-win-030 applied readable width as a centered layout column: an inset threaded through layout and the incremental engine, reduced wrap width, hit testing corrected for `line.x`, logical-pixel units scaled by DPI, and a single layout pass on open/settings changes. Inset 0 is byte-identical to HEAD (independently A/B-verified). Review found a stale `desired_x` column after inset changes; it was fixed with the exact repro. [S29]

KU-win-031 added quick open (Ctrl+P) on a reusable list overlay with a documented subsequence filter, plus persisted recent files (deduped, MRU, capped) and overlay painting (type-checked only). Review found a stale selection after reopening the overlay and a coalesced settings save that could clobber recents; both were fixed with repro tests. [S30]

KU-win-032 added the outline overlay (Ctrl+Shift+O): headings extracted from the block index with marker-stripped display text, level indentation, shared filtering, and jump-to-heading that scrolls the caret into view. Review found jumps landed before the heading markers and a pid-dependent quick-open test; both were fixed. [S31]

KU-win-033 added the command palette (Ctrl+Shift+P): a static command registry with a context predicate, a third picker page, filtering over labels/details, and an exhaustive dispatch that reuses the shortcut entry points. Review found a chord-typed query could select the wrong command and several test assertions were non-discriminating; both were fixed. [S32]

KU-win-034 added the bring-up readiness packet: an opt-in latency log (versioned CSV, static fields, no clock when disabled), a `shell-bench` binary with four rows and a variance gate, `windows/benchmarks/` claim rules and template, and a rewritten `BRING-UP.md`. Review found a Major parallel test flake and several latency-log honesty issues; all were fixed (0 failures in 25 repeated runs after). [S33]

KU-win-039 optimized the interactive path: checkpoint-resumed block reparse (`apply_edit` 16.6 -> ~0.4 ms), a definition-marker guard, widget-payload boxing, and a conservative in-place layout sync. Final A/B: mixed throughput 4.0x baseline (4.7x over the 124 reference), engine memory 133.3 -> 89.7 MB (-33%), EditorState 160.7 -> 107.6 MB, RSS 167.4 -> 112.7 MB. The one-block sync target (<= 2 ms) was not met (3.68 ms) because shifting a suffix safely needs per-block rope conversions; that is documented, not claimed. Four independent review rounds found and fixed real S2s in the aggressive fast path before the stop rule made it conservative. [S37]

KU-win-040 bounded the layout audit to the block range the scanner actually reparsed (`BlockIndex::last_reparse_range`), with a contract oracle over 93,588 edits showing no under-report. One-block sync fell to 0.091 ms (3.8 MB) and 3.0 ms at 37.9 MB (from 87.4 ms pre-039), mixed throughput reached 2,863 cmd/s, and memory stayed at the improved level. Review found the view path still widened to the whole document for a caller map (167 ms); it was fixed to 4.1-4.3 ms with a regression test. [S38]

KU-win-035 added the DirectWrite pure half: style-aware `shape_styled`, `ShapeStyle` threaded from decoration into layout/hit-test/engine, a UTF-16 cluster converter with a dedicated error taxonomy and optional bidi level, a v2 replay fixture with provenance fields, and a fallback-family table. Defaults are bitwise identical to before (1,008-pair A/B). Review found the style seam wasn't consumed end-to-end (`TabbedMetrics`, layout); it now is. [S34]

KU-win-036 made the list overlays mouse-interactive (quick open, outline, command palette): shared row hit testing from the paint geometry, click-to-select, click-again/double-click to accept, click-away to cancel, and wheel scrolling with clamping. Review reproduced a double-click wrong-target bug in long lists and click-sequence leaks into the editor; both were fixed by press-time row capture and a gesture-suppression latch. [S35]

KU-win-037 made the shipped Windows app honest and debuggable: a panic hook that logs a complete record (version, pid, thread, timestamp, captured backtrace) and shows a message box from a joined helper thread, a defined `Custom` theme fallback (Dark, labeled), rewritten `USAGE.md`/`README.windows.md`/`BRING-UP.md`, and packaging that ships the Windows docs. Review found a dead backtrace hint, a palette invariant violation and a nested-message-loop re-entrancy risk; all were fixed. [S36]

KU-win-041 replaced GDI monospace text with DirectWrite shaping and painting: `DirectWriteMetrics` (cluster metrics through `clusters_from_utf16`), a bitmap-render-target painter, a coherent GDI fallback behind a backend policy, and style-carrying paint runs. It is validated on the real Windows host (DirectWrite active, native tests) while the GDI-forced client area stays byte-identical to the pre-change baseline. Review found an S2 where paint used inline styles but layout shaped with the block base style; it was fixed with a style seam probe. [S39]

KU-win-042 added local image rendering: a defaulted `widget_size` metrics hook, layout height reservation for tall widgets, a pure-Rust PNG pipeline with a hardened path policy (regular files only, size and IHDR validation before allocation, no UNC/device/remote paths), a byte-budgeted LRU of decoded images, a layout-pinned paint snapshot, and GDI bitmap painting. It is validated on the real Windows host by pixel evidence (1,600 green pixels in a 40x40 square at the source position, 1,524 blue framing the 160x100 image; 0/0 for a missing file). Review found three S2s (unbounded read, blocking FIFO, oversized frame allocation) which were fixed and re-probed. JPEG/GIF/WebP/SVG and remote images remain limitations. [S40]

KU-win-043 added UI Automation accessibility: a pure `A11ySnapshot` model with UTF-16 range arithmetic, and a `cfg(windows)` fragment-root provider (`IRawElementProviderSimple`, `IValueProvider`, `ITextProvider`/`ITextProvider2`, `ITextRangeProvider`) returned from `WM_GETOBJECT`, with focus/selection/text events delivered only after the host borrow ends. A native Windows UIA client probe reads "Kern document" as a Document, the full text, and a caret/selection that track real key input and undo. Review found a re-entrancy S2 and several range-conformance bugs; all were fixed. Manual Narrator/NVDA testing and editable ranges remain follow-ups. [S41]

## Sources
[S1] Local: `/tmp/opencode/kbench` benchmark run (Rust 1.94, gcc 13.3, this machine); `/tmp/opencode/md4c`
[S2] Local: windows/crates/kern-core; .swarm/units/KU-win-001/reconciliation.md
[S3] Local: windows/crates/kern-core/src/block_index.rs; .swarm/units/KU-win-004/reconciliation.md
[S4] Local: windows/crates/kern-core/src/inline.rs; .swarm/units/KU-win-005/reconciliation.md
[S5] Local: windows/crates/kern-core/src/definitions.rs; .swarm/units/KU-win-006/reconciliation.md
[S6] Local: windows/crates/kern-core/src/cache.rs; .swarm/units/KU-win-007/reconciliation.md
[S7] Local: windows/crates/kern-core/src/decoration.rs; .swarm/units/KU-win-008/reconciliation.md
[S8] Local: windows/crates/kern-core/src/decoration.rs; .swarm/units/KU-win-009/reconciliation.md
[S9] Local: windows/crates/kern-core/tests/spec_conformance.rs; windows/mutants.toml; .swarm/units/KU-win-010/reconciliation.md
[S10] Local: windows/crates/kern-core/src/cache.rs; .swarm/units/KU-win-011/reconciliation.md
[S11] Local: windows/crates/kern-core/src/display.rs; .swarm/units/KU-win-012/reconciliation.md
[S12] Local: windows/crates/kern-layout; .swarm/units/KU-win-013/reconciliation.md
[S13] Local: windows/crates/kern-view; .swarm/units/KU-win-014/reconciliation.md
[S14] Local: windows/crates/kern-layout/src/engine.rs; .swarm/units/KU-win-015/reconciliation.md
[S15] Local: windows/crates/kern-core/src/definitions.rs; windows/crates/kern-view/src/state.rs; .swarm/units/KU-win-016/reconciliation.md
[S16] Local: windows/crates/kern-shell; .swarm/units/KU-win-017/reconciliation.md
[S17] Local: windows/crates/kern-shell/src/{app,file,win32}.rs; .swarm/units/KU-win-018/reconciliation.md
[S18] Local: windows/crates/kern-shell/src/{app,paint}.rs; windows/crates/kern-view/src/state.rs; .swarm/units/KU-win-019/reconciliation.md
[S19] Local: windows/crates/kern-shell/src/encoding.rs; .swarm/units/KU-win-020/reconciliation.md
[S20] Local: windows/crates/kern-view/src/find.rs; .swarm/units/KU-win-021/reconciliation.md
[S21] Local: windows/crates/kern-view/src/{find,state,command}.rs; .swarm/units/KU-win-022/reconciliation.md
[S22] Local: windows/crates/kern-view/src/state.rs; windows/crates/kern-shell/src/ime.rs; .swarm/units/KU-win-023/reconciliation.md
[S23] Local: windows/AppManifest.xml; windows/kern.rc; windows/scripts; .swarm/units/KU-win-024/reconciliation.md
[S24] Local: windows/crates/kern-layout/src/{metrics,replay,layout}.rs; .swarm/units/KU-win-025/reconciliation.md
[S25] Local: windows/crates/kern-layout/src/stops.rs; .swarm/units/KU-win-026/reconciliation.md
[S26] Local: windows/crates/kern-shell/src/{config,theme,metrics}.rs; .swarm/units/KU-win-027/reconciliation.md
[S27] Local: windows/crates/kern-shell/src/settings_sheet.rs; .swarm/units/KU-win-028/reconciliation.md
[S28] Local: windows/crates/kern-shell/src/status.rs; windows/crates/kern-view/src/state.rs; .swarm/units/KU-win-029/reconciliation.md
[S29] Local: windows/crates/kern-layout/src/{layout,engine,hit}.rs; .swarm/units/KU-win-030/reconciliation.md
[S30] Local: windows/crates/kern-shell/src/{overlay,config,app}.rs; .swarm/units/KU-win-031/reconciliation.md
[S31] Local: windows/crates/kern-shell/src/outline.rs; .swarm/units/KU-win-032/reconciliation.md
[S32] Local: windows/crates/kern-shell/src/commands.rs; .swarm/units/KU-win-033/reconciliation.md
[S33] Local: windows/crates/kern-shell/src/latency.rs; windows/benchmarks; .swarm/units/KU-win-034/reconciliation.md
[S34] Local: windows/crates/kern-layout/src/{metrics,utf16,fallback,replay}.rs; .swarm/units/KU-win-035/reconciliation.md
[S35] Local: windows/crates/kern-shell/src/{app,paint,overlay}.rs; .swarm/units/KU-win-036/reconciliation.md
[S36] Local: windows/crates/kern-shell/src/panic_hook.rs; windows/USAGE.md; .swarm/units/KU-win-037/reconciliation.md
[S37] Local: .swarm/units/KU-win-039/reconciliation.md; windows/crates/kern-layout/src/engine.rs
[S38] Local: .swarm/units/KU-win-040/reconciliation.md; windows/crates/kern-core/src/block_index.rs
[S39] Local: windows/crates/kern-shell/src/{dwrite,dwrite_com,text_backend}.rs; .swarm/units/KU-win-041/reconciliation.md
[S40] Local: windows/crates/kern-shell/src/image.rs; .swarm/units/KU-win-042/reconciliation.md
[S41] Local: windows/crates/kern-shell/src/{a11y,uia}.rs; .swarm/units/KU-win-043/reconciliation.md
