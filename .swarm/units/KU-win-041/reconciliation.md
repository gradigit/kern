# KU-win-041 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds on Linux | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | On the real Windows host the DirectWrite renderer is active | MSVC build succeeds; render log `text-backend=directwrite paint=directwrite ... family=Segoe UI mono=Consolas line-height=21.28 ascent=17.27` | complete |
| AC-4 | Headless tests: UTF-16 cluster conversion from recorded maps, shaped-run invariants, injected-failure fallback | recorded DWrite cluster maps replay on Linux with cluster sums == layout widths; `fallback_metrics_selects_one_backend`, `runs_split_at_tabs`, truncated-map rejection; 1,218 Linux tests pass | complete |
| AC-5 | Windows capture shows real text; diff vs GDI recorded | DWrite capture 900x700 with substantial text; DWrite vs GDI = 84,884 / 630,000 px (13.47%) over 593 rows, expected for proportional Segoe UI; GDI-forced client area vs pre-change baseline = **0 differing pixels** (MD5 identical; independently reproduced; only the OS-drawn title caption differed by 514 px in a fresh run) | complete |
| AC-6 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-7 | No file outside OWN scope | kern-shell, kern-layout (accessors), Cargo.toml/lock, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (no S1; 1 S2). The S2 (paint plan carried only inline styles while layout shaped with the block base style) was fixed by carrying `ShapeStyle` and line origin in the paint plan, with a `style_seam` probe test. Coherent fallback, forced-GDI survival, target release, widget fallback, tabs, native metrics test and evidence items were also fixed.
- Technical: accept with follow-ups (10). All accepted items fixed: tab-bearing runs split, native Windows DirectWrite metrics test, baseline compensation, pixel-snapping wording, unused features dropped, truncated maps rejected, render log names both paths, provenance/numbers corrected.
- Regression: pass-with-findings (no S1/S2). GDI path byte-identical (independently re-verified); lockfile +12 packages, 0 removed; Windows lib suite 136 passed.
- Brainstorm: not run for this unit; open questions are in the report.

## Notes
- Deferred/documented: bidi/RTL, `IDWriteTextAnalyzer1` break opportunities, per-style vertical metrics, IME under DWrite, DPI rebuild, images/math/Mermaid placeholders, accessibility.
- The `kern-bench` timing flake remains pre-existing.

Verdict: ACCEPTED (validated on the real Windows host for the renderer, plus Linux gates).
