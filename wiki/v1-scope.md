---
type: decision
title: Windows v1 Scope
description: Definition of done for the Windows app - feature-complete, evidence-complete, consistent contract - with the shipped, open and declared-limitation table.
tags: [windows, v1, scope, qa, claims]
timestamp: 2026-12-17
status: verified
---
# Windows v1 Scope

## Definition of done
The Windows app is **v1-complete** when all three hold:
1. **Feature-complete** for the agreed v1 surface (below).
2. **Evidence-complete**: every shipped capability has either a native Windows observation or an explicit "headless/type-checked only" label; no claim without evidence.
3. **Consistent contract**: `windows/LIMITATIONS.md`, `windows/BRING-UP.md`, `windows/USAGE.md`, the claims log and the actual build agree.

## Shipped and observed on Windows
- Window, paint, typing, backspace, dirty title, clean exit; find, quick open, outline, palette, settings sheet, theme change (persisted), replace-all, New-document prompt, close prompt; mouse click, wheel; Save, Save As dialog; Open dialog; DirectWrite text with a byte-identical GDI fallback; UIA document provider (native client probe: text, caret, selection, undo); local PNG image rendering (pixel evidence).
- Math rendering approximation: inline/block LaTeX normalized to Unicode and revealed per line; Windows capture shows 556 math-hue pixels vs 0 in the escaped control (KU-win-045).
- Native Mermaid flowchart subset: parser + deterministic layered layout + GDI/DirectWrite painting; Windows capture shows 1,306 node-border and 482 edge pixels for a valid flowchart vs 1/21 artifact pixels for the code-block fallback (KU-win-046).
- Per-user install/uninstall PowerShell scripts verified on the Windows host; Inno Setup installer definition committed (compilation needs Inno Setup installed).

## Shipped, headless/type-checked only
- IME composition policy and the IME message state machine (a real CJK session was not driven).
- DPI-change path (`WM_DPICHANGED`), multi-monitor nuances.
- Win32 clipboard/cursor/scrollbar details beyond what the scripts drove.
- Accessibility events (the provider itself was probed natively).
- Math typography/TeX layout and Mermaid shape/edge drawing beyond what the pixel captures attribute (GDI geometry is pixels; DirectWrite label drawing rests on the Windows test suite).

## Declared v1 limitations
Images other than local PNG (JPEG/GIF/WebP/SVG), remote images, Mermaid diagram kinds beyond the flowchart subset (sequence/pie/gantt/class/state/etc.) and unsupported Mermaid features (subgraphs, styling, other shapes, `A -- text --> B`), full TeX math layout (stacked fractions/math fonts), syntax highlighting, bidi/RTL, tabs, a persistent outline sidebar, editable UIA ranges, bounding rectangles/RangeFromPoint, compiled installer and code signing, dark OS chrome, `Custom` palette editing.

## Evidence status
- **Tests**: 1,366 Linux tests (KU-win-046 builder run), 184 native Windows shell tests, the UIA probe, and the Windows E2E captures (see [Windows Bring-Up Evidence](windows-bring-up.md)).
- **Performance**: figures recorded in [Windows Bring-Up Evidence](windows-bring-up.md); the strict-policy 50-run packet is claim-safe (PASS, worst CV 5.76%, median CIs <= 0.97%) with a provenance caveat: its snapshot had no commit id (`git_commit: null`), so re-pin to a clean commit before external publication. The opt-in median-policy run failed only on `edit_rope_ms` (CI +/-19.7%) because the machine got noisier between sequential runs.
- **Claims log**: `windows/benchmarks/CLAIMS-TEMPLATE.md`; no row is `verified` without a host run.

## Open blockers
1. Real IME session and a DPI change on the host (two IME attempts produced Latin text; display scaling changes are manual).
2. Compiled installer and code signing: Inno Setup is not installed and an Authenticode certificate is a credential only the release owner has.
3. Re-pin the claim-safe benchmark packet's provenance to a clean commit before publishing numbers externally.

## Sources
[S1] Local: windows/LIMITATIONS.md; windows/BRING-UP.md; windows/benchmarks; windows/packaging; .swarm/units/KU-win-*/reconciliation.md
