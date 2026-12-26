# Kern Windows Program

Goal: a Windows-native WYSIWYG Markdown editor that is the fastest WYSIWYG Markdown editor on Windows, without becoming dishonest about the claim.

## Working rules
- **No destructive commands.** Never run `rm`, `rm -rf`, `git clean`, `git reset --hard`, force pushes, or anything that deletes files. Deletions and cleanup are deferred until the user explicitly asks for them.
- Scratch work goes under `.swarm/scratch/<unit>/` inside the repo, not `/tmp`; leave it in place for later cleanup.
- Additive edits, normal builds/tests/commits only.

## Milestones
- **2026-12-12: first real Windows run.** MSVC build + launch + typing/backspace verified by title and pixels + clean exit + native kern-shell tests. See `wiki/windows-bring-up.md`. Remaining: the rest of the GUI matrix (mouse, find, pickers, settings, IME, DPI, dialogs) and Windows benchmarks.

## Backlog (process)
- `kern-bench` `cli_contract::json_combines_with_save_and_compare_baseline` is timing-flaky under load (pre-existing; excluded from Windows CI). Fix by using a very large `--threshold` in the plumbing test, in a small harness-maintenance unit.

## Non-negotiables
- Native Windows text surface (DirectWrite shaping, Direct2D/D3D rendering); no WebView, Electron, or Tauri.
- Markdown source is canonical; deterministic round-trip.
- Every performance claim is backed by a claim-safe benchmark archive.
- The OKF wiki in `wiki/` is the durable knowledge base.

## Current decision
- Stack: Rust + Win32 (`windows-rs`) + DirectWrite + Direct2D/D3D; rope buffer; MD4C hot path with pulldown-cmark fallback.
- Code location: `windows/` Cargo workspace in this repo (decision 2026-12-07).

## Work units
| Unit | Outcome | State |
|---|---|---|
| KU-win-001 | Rust workspace: rope buffer, line index, markdown baseline parse, benchmark harness | accepted (9703a1b) |
| KU-win-003 | Claim-safe bench harness v1: fixture hash, environment, percentiles, JSON, variance gate, regression detection | accepted (32450f7) |
| KU-win-004 | Block index + incremental Markdown reparser with an incremental == full invariant | accepted (5da14ad) |
| KU-win-005 | Block model v2 (leaf kind, content hash) + inline spans with tiling oracle | accepted (f89612c) |
| KU-win-006 | Document-scoped reference definitions + cross-block reference links | accepted (42e648b) |
| KU-win-007 | Bounded inline span cache keyed by block hash + definitions fingerprint | accepted (5fcff94) |
| KU-win-008 | Decoration model v1: ancestor-preserving inline tree, link targets, tiling pieces, caret marker reveal | accepted (ffb2449) |
| KU-win-009 | Block-level decoration v2: heading/list/quote/task/table/fence markers, hidden definitions, line-scoped reveal | accepted (5c1df3c) |
| KU-win-010 | Spec-corpus conformance lane (CommonMark + GFM) + scoped mutation-testing gate | accepted (e9d61f7) |
| KU-win-011 | Store InlineParse in the inline cache + cached decoration entry point | accepted (4b564d6) |
| KU-win-012 | Display map: source bytes <-> display UTF-16, affinity, widget atomicity, line segmentation | accepted (6069b17) |
| KU-win-013 | kern-layout M0: TextMetrics, wrapping, line boxes, height summary, viewport, hit testing | accepted (b78a6e9) |
| KU-win-014 | kern-view M0: editor state, caret/selection, motions, edits, undo/redo, reveal-aware layout | accepted (e8f0730) |
| KU-win-015 | Incremental layout M1: block-slot reuse, exact height summary, viewport anchoring | accepted (ef0a47e) |
| KU-win-016 | Definition seam + view integration: caller-supplied maps/spans, rebase, LayoutEngine in kern-view | accepted (545cc78) |
| KU-win-017 | kern-shell M0: Win32 host, GDI painter, keymap, app state machine, file open/save | accepted (f3a93de) |
| KU-win-018 | File lifecycle M1: dialogs, save-point dirty, close prompts, atomic write, Windows smoke + CI | accepted (60b08a5) |
| KU-win-019 | Shell editing M1: selection paint, mouse, clipboard, focus/blink, scrollbar | accepted (02d134e) |
| KU-win-020 | File fidelity M2: encoding detection/round-trip (UTF-8/BOM/UTF-16/Latin-1) + line endings | accepted (2694a6b) |
| KU-win-021 | Find bar: smart-case matching, next/prev with wrap, hit paint, viewport strip | accepted (11739a7) |
| KU-win-022 | Replace / replace-all: non-cascading, single undo step, cap handling | accepted (d21e627) |
| KU-win-023 | IME composition + DPI metrics seam | accepted (07c14d5) |
| KU-win-024 | Packaging basics: manifest, icon, version resource, portable zip, CI artifact | accepted (f4bd9fe) |
| KU-win-025 | TextMetrics shaping hooks + golden replay infrastructure | accepted (16bf3b7) |
| KU-win-026 | Renderer R1a: public stop walk, caching metrics, shaped paint golden, GDI polish | accepted (35d52d9) |
| KU-win-027 | Settings + theme model: Config persistence, palettes, font size via metrics seam | accepted (7568171) |
| KU-win-028 | Settings sheet + runtime switching: painted overlay, modal keys, apply/persist | accepted (ed8cdda) |
| KU-win-029 | Link handling + status line: link_at, Ctrl+click open, status fields, viewport strip | accepted (6990695) |
| KU-win-030 | Readable-width insets: centered column, wrap width, hit-test line.x fix | accepted (074e708) |
| KU-win-031 | Quick open + list overlay + recent files | accepted (6b652e2) |
| KU-win-032 | Outline overlay: heading extraction, indented list, jump-to-heading | accepted (52afe65) |
| KU-win-033 | Command palette: pure registry, exhaustive dispatch, Ctrl+Shift+P | accepted (97d3c0e) |
| KU-win-034 | Bring-up readiness packet: latency log, shell bench, claims template, BRING-UP rewrite | accepted (0002600) |
| KU-win-035 | DirectWrite pure half: shape_styled seam, clusters_from_utf16, replay v2, fallback table | accepted (c928751) |
| KU-win-036 | Overlay mouse interaction: shared row hit test, click/accept/cancel/wheel | accepted (ed24251) |
| KU-win-037 | Docs + packaging truth + panic visibility + Custom theme fallback | accepted (5bfcb62) |
| KU-win-038 | New document: Ctrl+N, palette row, dirty prompt, full reset | accepted |
| KU-win-039 | Optimize edit path + memory (checkpoints, marker guard, widget boxing, conservative sync) | accepted with partial |
| KU-win-040 | Bound the layout audit to the actual reparse range | accepted |
| KU-win-041 | DirectWrite text rendering (metrics + painter + GDI fallback) | accepted |
| KU-win-042 | Local image rendering: decode, layout height, paint, cache | accepted |
| KU-win-043 | UI Automation accessibility provider | accepted |
| KU-win-044 | Median-precision variance policy (opt-in) + documented gate policy | accepted on gates |
| KU-win-045 | Math rendering v0: LaTeX-to-Unicode normalizer + math decoration | accepted |
| KU-win-046 | Native Mermaid flowchart renderer (parser, layered layout, paint, fallback) | accepted |
| KU-win-047 | Exact rope comparison in the dirty check (no per-keystroke document copy) | accepted |
| KU-win-048 | Reveal-only sync: caret moves are O(window), not O(n) | accepted |
| KU-win-049 | Per-event attribution of the shell command mix | accepted |
| KU-win-050 | Lazy suffix range shifts + Fenwick prefix counts for O(window) edits | accepted |
| KU-win-051 | Rope-snapshot dirty check (exact, shared-chunk fast path) + bench stderr contract | accepted |
| KU-win-052 | In-place suffix splice in BlockIndex::apply_edit (no per-edit suffix drain) | accepted |
| KU-win-053 | Single-copy block source + allocation-free open path, Mermaid source-slice fix | accepted |
| KU-win-054 | Owned decode + `round_trips` flag; chunk-streaming find over rope snapshot + COW replace-one | accepted |
| KU-win-055 | Cold open/build allocation cut: chunked scanner/hash, definition prefilter, inline/decoration/display/cache pre-sizing | accepted |
| KU-win-056 | Inline parse allocation cut: public single-slot storage, in-place merge, scratch frame reuse, ordered tree build | accepted |
| KU-win-057 | Decoration/display allocation cut: compact pieces, scratch/output reuse, in-place claim ops, stack segment visit, display/math fast paths | accepted |
| KU-win-058 | Vendored pulldown-cmark capacity tuning + Windows/Rust dependency policy | accepted |
