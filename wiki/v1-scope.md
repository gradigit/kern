---
type: decision
title: Windows v1 Scope
description: Windows v1 acceptance criteria, tested capabilities, declared limits and release checks.
tags: [windows, v1, scope, qa, claims]
timestamp: 2026-12-30
status: stable
---
# Windows v1 scope

## Definition of done

1. The editor supports local files in tabs and separate native windows.
2. Every shipped capability is covered by a native observation or is explicitly labeled as tested below the window layer.
3. The [user guide](../windows/USAGE.md), [limits](../windows/LIMITATIONS.md), [validation steps](../windows/BRING-UP.md), [claims policy](../windows/benchmarks/CLAIMS-TEMPLATE.md) and actual packages agree.

## Native observations

- [Code headers](../windows/crates/kern-shell/src/win32/tests/code_headers.rs) support pointer and keyboard copy. An [external Windows client](../windows/crates/kern-shell/examples/uia_probe.rs) read the full button name, bounds and source range in a narrow window. [Private clipboard tests](raw/windows-2026-12-30-code-controls.txt) exercised Invoke on both text backends.

- [Native tabs](../windows/crates/kern-shell/src/win32/frame.rs) supersede the original single-document window scope. The [window tests](../windows/scripts/test-ui-windows.ps1) select tabs, cancel closing two dirty files, undo and redo in the first, then move and save the second in a new window.
- [Source view](../windows/USAGE.md) uses the same document as the rendered view. The [window test](../windows/scripts/test-ui-windows.ps1) inserts a literal line break, saves, switches back, undoes and compares the original text. [Generated edits](../windows/crates/kern-core/tests/block_differential.rs) compare the literal line index with independently split strings.
- The [Windows record](windows-bring-up.md) covers creation, paint, editing, dialogs, navigation, settings, save prompts and shutdown. The [repeatable window test](../windows/scripts/test-ui-windows.ps1) drives menus, a checkbox by its painted position, task continuation, Unicode text, bold formatting, undo, redo, external-save refusal and a native UI Automation probe. DirectWrite is the default and GDI the fallback.
- The document supports [local PNGs](../windows/crates/kern-shell/src/image.rs) and [JPEG, GIF, TIFF and BMP](../windows/crates/kern-shell/src/image/wic.rs), Unicode math approximations and a native Mermaid flowchart subset. The earlier image and renderer captures and current window test are described in [Windows evidence](windows-bring-up.md).
- [Native host tests](../windows/crates/kern-shell/src/win32/tests.rs) cover Korean preedit and commit through IMM, cancellation and DPI messages on an editor window. They complement the synthetic input in the UI test.
- The [portable package and Setup](../windows/packaging/README.md) derive from the same versioned binary. The [script installation test](../windows/scripts/test-install-windows.ps1) and [isolated Setup test](../windows/scripts/test-installer-windows.ps1) cover upgrade and removal while keeping a personal file.

## Tested below the window layer

- [Editor commands](../windows/crates/kern-view/tests/commands.rs) cover delimiter edits, structured Enter, indentation, selection and undo. [Document layout](../windows/crates/kern-shell/tests/document_layout.rs) checks paragraph gaps, Unicode, heading metrics, aligned tables, code copy and task hit testing against fresh layouts. [Rich blocks](../windows/crates/kern-shell/tests/rich_blocks.rs) include callouts, token colors, table alignment, row insertion and cell navigation.
- A [history entry](../windows/crates/kern-view/src/state.rs) uses source coordinates. A restored selection can begin inside a now-rendered image, formula or diagram. Both endpoints must be legal when undo or redo restores a source selection in rendered mode. Undo in source view still restores the original range. See [both selection directions](../windows/crates/kern-shell/tests/document_layout.rs) and [generated editing programs](../windows/crates/kern-shell/tests/randomized.rs).
- [Clipboard regressions](../windows/crates/kern-shell/tests/editing.rs) simulate ownership failure and reentrant changes. [File tests](../windows/crates/kern-shell/tests/file_lifecycle.rs) cover encoding, byte comparisons and canceled writes. [Worker tests](../windows/crates/kern-shell/src/app/files.rs) interrupt autosave at the install boundary, exercise conflicts and restore position on reload. The [pinned corpus](../windows/crates/kern-core/tests/spec_conformance.rs) checks Windows source and decoration invariants.
- The [UI Automation probe](../windows/crates/kern-shell/examples/uia_probe.rs) checks text, selection, visible ranges, screen coordinates, point queries, scrolling, undoable edits and provider lifetime. The [picker client](../windows/crates/kern-shell/examples/uia_probe/picker.rs) also covers control navigation, filtering, selection, scrolling, notifications and activation. A screen reader has yet to be exercised. See [platform limits](../windows/LIMITATIONS.md).

## Release boundaries

The [declared limitations](../windows/LIMITATIONS.md) include unsupported image and diagram formats, full TeX layout, direction changes across page boundaries and split views. Windows v1 is an unsigned build. Release signing needs the owner's signing identity. Manual checks remain for physical IME candidates and switching, mixed-scale monitors, assistive technology and shell registration on a clean profile. The [checklist](../windows/BRING-UP.md) records how to test them.

The [benchmark rules](../windows/benchmarks/CLAIMS-TEMPLATE.md) require reproducible provenance, a controlled host and enough measurements before publishing performance numbers. Earlier packets with missing commit identifiers cannot establish a performance claim for this build.

## Sources

- [Windows validation and commands](../windows/BRING-UP.md)
- [Dated observations](windows-bring-up.md)
- [Packaging and verification](../windows/packaging/README.md)
