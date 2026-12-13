---
type: decision
title: Windows v1 Scope
description: Definition of done for the Windows app - feature-complete, evidence-complete, consistent contract - with the shipped, open and declared-limitation table.
tags: [windows, v1, scope, qa, claims]
timestamp: 2026-12-13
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

## Shipped, headless/type-checked only
- IME composition policy and the IME message state machine (a real CJK session was not driven).
- DPI-change path (`WM_DPICHANGED`), multi-monitor nuances.
- Win32 clipboard/cursor/scrollbar details beyond what the scripts drove.
- Accessibility events (the provider itself was probed natively).

## Declared v1 limitations
Images other than local PNG (JPEG/GIF/WebP/SVG), remote images, math, Mermaid, syntax highlighting, bidi/RTL, tabs, a persistent outline sidebar, editable UIA ranges, bounding rectangles/RangeFromPoint, installer and code signing, dark OS chrome, `Custom` palette editing.

## Evidence status
- **Tests**: 1,275+ Linux tests, 182 native Windows shell tests, the UIA probe, and the Windows E2E captures (see [Windows Bring-Up Evidence](windows-bring-up.md)).
- **Performance**: figures recorded in [Windows Bring-Up Evidence](windows-bring-up.md); the 50-run benchmark packet is **diagnostic**, not claim-safe, until a quiet desktop run or a documented variance policy exists.
- **Claims log**: `windows/benchmarks/CLAIMS-TEMPLATE.md`; no row is `verified` without a host run.

## Open blockers
1. A claim-safe benchmark packet: the strict CV gate fails on a busy desktop. A documented median-precision policy (bootstrap 95% CI of p50, opt-in `--gate-policy median`, 5% threshold) is implemented in KU-win-044; its Windows packet verdict is pending. The strict gate remains the default.
2. A real IME session and a DPI change on the host (two IME attempts produced Latin text; display scaling changes are manual).
3. Installer/signing: a product decision plus signing credentials.

## Sources
[S1] Local: windows/LIMITATIONS.md; windows/BRING-UP.md; windows/benchmarks; .swarm/units/KU-win-*/reconciliation.md
