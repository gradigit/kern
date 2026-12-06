---
type: method
title: Windows Benchmark Roster
description: Windows benchmark brackets and rivals: Zed as the headline rival, Sublime as the speed check, VS Code as the mass baseline, and Typora plus Obsidian as WYSIWYG peers.
tags: [benchmarks, windows, rivals, zed, sublime, methodology]
timestamp: 2026-12-07
status: verified
---
# Windows Benchmark Roster

## Brackets (never merge leaderboards)
- **B1 plain-text Markdown:** Zed, Sublime Text, VS Code, Notepad++, Neovim, Helix, UltraEdit.
- **B2 WYSIWYG/rich Markdown:** Kern, Typora, Obsidian Live Preview, Craft, iA Writer, Windows Notepad formatted view.
- **B3 large-document stress:** all editors at 1/10/100 MB, DNF recorded.
- **B4 terminal floor:** Neovim/Helix inside a fixed terminal, reference only.

## Roster with roles
| Editor | Stack | Speed credibility | Windows | WYSIWYG | Role |
|---|---|---|---|---|---|
| Zed | Rust/GPUI; DX11 + DirectWrite | High (120 fps target; ~57 ms p95 typing publicly) | Yes | No | **Primary rival** |
| Sublime Text | C++ core | High (~30 ms p95 typing) | Yes | No | **Speed check** |
| VS Code | Electron | Low-medium | Yes | No | Mass baseline |
| Notepad++ | C++/Scintilla | Medium-high | Yes | No | Windows-native baseline |
| Typora | Electron on Windows | Low on large docs | Yes | Yes | **WYSIWYG peer** |
| Obsidian | Electron | Low-medium | Yes | Hybrid | Popularity peer |
| Neovim/Helix | C / Rust TUI | High engine | Yes | No | Latency floor |
| Windows Notepad | WinUI | High for small files | Yes | Partial | Ubiquity baseline |
| iA Writer, Craft | Proprietary | Unknown | Yes | Partial | Writing-app peers |

## Why Zed is the headline rival
It is the current speed brand, now stable on Windows, popular with developers, a fair same-bracket comparison in source mode, and beatable: public data shows ~57 ms p95 typing and ~165 ms p95 at 1M lines, with heavy memory use. Beating Zed is legible in one sentence. [S1]

## Methodology essentials
- **Completion definitions:** open-ready = a typed character appears and can be undone; document-complete = traversal verifies every block rendered; full-fidelity = plus correctness.
- **Typing latency:** input injection + desktop-duplication pixel capture, 200 keystrokes, randomized 50-250 ms cadence, validated once against a high-speed camera. PresentMon/ETW for open and scroll.
- **Runs:** 30 warm / 5 cold per editor per fixture, interleaved round-robin, 5 s/30 s/120 s cooldowns.
- **Statistics:** p50 and p95 with bootstrap CIs, Mann-Whitney U with Holm-Bonferroni, variance gate CV ≤ 10%, no outlier removal.
- **Claim gate:** p<0.05 and lower CI of the ratio above the practical threshold and p95 not worse and failure rate not worse.

## Claim ladder
| Claim | Earliest honest time |
|---|---|
| "Opened 3.6 MB in X ms (p50/p95, n=30, warm)" | Day one |
| "Faster to interactive than Zed on [fixture] by X%" | Day one only if true |
| "Lowest open-to-interactive latency among WYSIWYG Markdown editors tested" | ~3 months |
| "Fastest WYSIWYG Markdown editor on Windows" | 3-6 months |
| "Faster than Zed/Sublime at equal-fidelity Markdown editing" | 6-12 months |
| "Fastest editor in the world" | 12+ months and only bounded to a task |

Keep "fastest in the world" as the internal north star; externally always bracket the superlative.

## Sources
[S1] Research report `benchmark rivals` (2026-12-07), citing https://zed.dev/blog/zed-for-windows-is-here, https://peeknext.com/benchmarks, https://survey.stackoverflow.co/2025/technology; local BENCHMARKS.md
