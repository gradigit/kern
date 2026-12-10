# KU-win-026 refinement ideas - after R1a (stop walk, caching metrics, shaped golden, GDI polish)

Advisory brainstorm for the units after KU-win-026. Nothing here is committed scope. Tags:
**Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed in 026: the public caret-stop walk (`LineStops`, `Layout::line_stops`,
`LayoutView::line_stops`, `EditorState::line_stops`) is now the single geometry source for hit
testing, shell runs/hit spans and IME composition; `CachingMetrics` memoizes exact per-char and
shaped runs; a shaped paint-plan golden locks plan/layout agreement; and the GDI host fixes
(one `HFONT` per variant for measure and paint, baseline draw, clip rect, back-buffer and brush
reuse, DPI/height guards) are in behind `cfg(windows)`, type-checked for the GNU target only.

Since KU-win-025's ideas: §2.3 items 1 (stop walk), 2 (cache), 4 (shaped golden) and 5 (pure
geometry helpers) are done. Fixture v2 (§2.3 item 3, §1.7) is **not** done. The DWrite/painter
half is still absent. Three facts found while preparing this document change the picture:

1. **`windows-sys 0.101.0` does not expose DirectWrite at all.** Verified against the local cargo
   registry copy: there is no `Win32_Graphics_DirectWrite` feature and no `IDWriteFactory` in the
   source tree. The 025 ideas §2.5 open question ("does windows-sys expose DWrite?") is answered
   **no**: a DWrite module needs the `windows` crate or hand-written COM vtables.
2. **`KERN_LATENCY_LOG` does not exist.** `windows/BRING-UP.md` §8 points at "the
   `KERN_LATENCY_LOG` mechanism documented in the bench crate", but a repo-wide search finds it
   only in idea documents and that checklist line - never in code. A bring-up session following
   the checklist today cannot produce a latency record.
3. **`kern-bench` still has no shell workload** (it depends only on `kern-core`), and
   `windows/benchmarks/` still does not exist.

`windows/BRING-UP.md` itself is new and is the right shape: a Windows-only validation sequence
that does not pretend anything has run.

---

## 0. What must not regress

1. **One geometry walk.** `line_runs`, `hit_spans` and `composition_paint` consume `LineStops`;
   no consumer may reintroduce per-char geometry. The invariant is
   `sum(segment.advance) == LineBox::width` and `last stop x == line.width` per visible line under
   any shaped metrics; the seeded differential test is the guard.
2. **Exact cache keys.** `CachingMetrics` must stay value-identical to the metrics it wraps: keys
   are the real inputs (`char`, run text), never a digest. A hash collision must never return a
   wrong measurement.
3. **Shape contract.** Clusters tile the run at char boundaries; advances and total are finite and
   non-negative; debug asserts and release falls back to per-char clusters on a violation.
4. **Default-hook equivalence.** The A/B wrap oracle (34 digests) and both paint-plan goldens
   change only on purpose; regeneration stays behind `KERN_REGENERATE_GOLDEN=1` + an ignored test.
5. **Renderer neutrality.** `PaintPlan` carries no Win32 types, `kern-view` stays
   `#![forbid(unsafe_code)]`, and host + GNU targets stay clippy `-D warnings` clean.
6. **GDI ownership.** One font object per variant shared by measure and paint; no per-paint bitmap
   or brush churn; clip state restored; every created object released exactly once.
7. **No claim without a run.** BRING-UP.md's "known gaps" section is the honest record until a
   Windows session replaces it with observed results. Do not promote type-checked GDI code to
   "validated" in any report or wiki page.

---

## 1. The next real step: DirectWrite backend or finishing GDI R1?

### 1.1 Where R1 stands after 026

| R1 part | State |
|---|---|
| R1a: stop-walk unification, `CachingMetrics`, shaped golden, pure GDI helpers | done, Linux-tested |
| R1b: plan chrome (code background, quote bar, table rules, bullets, task boxes, strikethrough) | not started; **fully plan-testable on Linux** |
| R1c: Windows-only validation (pixel goldens, fallback probe, variant advances, baseline/clip visuals, frame time) | blocked on a Windows host |
| GDI defects #1, #2, #11 from the 025 ideas table (measure/paint style mismatch, fallback, pixel goldens) | still need a Windows probe |

"GDI R1 completion" without a Windows host therefore means exactly one thing: **R1b**. Every
remaining GDI defect that is not plan chrome is judged on a screen.

### 1.2 Why the DWrite backend should not start yet

- Its COM half cannot be executed here: no Windows display, and the GNU target only type-checks.
- Its binding choice is now a real fork: `windows-sys` has no DWrite, so the unit must either add
  the `windows` crate for the shell's Windows target (a dependency-policy decision, large compile
  surface) or hand-roll `IDWriteFactory`/`IDWriteTextAnalyzer`/`IDWriteBitmapRenderTarget` vtables
  (unsafe code that cannot be exercised until Windows). Deciding that blind invites rework.
- The metrics seam is still style-blind (025 ideas §1.4): a DWrite adapter cannot pick the right
  font per run until a Windows probe measures regular vs bold vs italic advances.
- The endgame in `wiki/windows-rewrite.md` is Direct2D/D3D, not `IDWriteBitmapRenderTarget`.
  The bitmap-render-target painter is a GDI-interop stepping stone; the metrics adapter and the
  plan are the durable parts. Invest in those, not in the throwaway glue.

### 1.3 What can be validated on Linux vs only Windows

| Component | Linux host | GNU check | Windows only |
|---|---|---|---|
| Stop walk / plan widths / caret x under shaped metrics | **Yes** (done in 026) | - | visual result |
| `CachingMetrics` value identity, counters, eviction | **Yes** (done) | - | hit rates on a real font |
| UTF-16 <-> UTF-8 cluster and offset conversion, per-scalar aggregation | **Yes** (pure) | - | - |
| Cluster/break normalization + validation (`ShapedRun::is_valid_for`) | **Yes** | - | real DWrite clusters |
| Fixture v2: vertical metrics, font identity/DPI, strict replay, multi-fixture | **Yes** | - | recording a real fixture |
| `Shaper` trait + fake shaper + fallback decision table | **Yes** | - | real fallback behavior |
| Paint mapping `PaintPlan` -> draw ops (font/weight/color/x/baseline per run) | **Yes** (golden) | - | executor only |
| `DWriteShaper` (`AnalyzeScript`/`GetGlyphs`/`GetGlyphPlacements` or `IDWriteTextLayout`) | No | types only | **Yes** |
| `IDWriteBitmapRenderTarget` creation + `DrawGlyphRun` | No | types only | **Yes** |
| Pixel output, antialiasing, baseline, fallback, performance | No | - | **Yes** |

The honest split is the same trick as 025: put the whole adapter behind a `Shaper` trait, test
the adapter (mapping, aggregation, caching, recording, fallback table) against a fake, and keep
only the COM call inside `cfg(windows)`.

### 1.4 Recommendation

- **Recommend:** finish GDI R1 with **R1b plan chrome** while no Windows host exists. It is
  backend-neutral (a future D2D painter consumes the same `PaintPlan`), fully golden-testable,
  and it is the visible WYSIWYG gap that a screenshot will judge first.
- **Option:** if the program wants DWrite progress in parallel, scope a *pure half* unit only:
  `Shaper` trait, UTF-16<->UTF-8 cluster map, per-scalar aggregation, fixture v2 + strict replay,
  fallback decision table. No COM, no new dependency decision.
- **Reject:** writing the `IDWriteFactory`/`IDWriteTextLayout` backend before a Windows session
  judges GDI R1. It cannot be tested, and the binding fork is not decided.
- **Open:** `windows` crate vs raw vtables - decide after the first Windows session, with the
  compile-time and dependency-policy cost measured.

---

## 2. Settings / theme / dark mode as a headless unit

Where it is today: `Theme` is a `COLORREF` struct in `gdi.rs` with one fixed light palette;
`GdiBrushes` are created once for the host's lifetime ("the theme is fixed for a host's lifetime"
in the source); `FONT_HEIGHT` is a `const`; nothing persists (not window placement); there is no
config file, no dark-mode Win32 call and no settings UI. The macOS app has a real preferences
window and the test-suite matrix enumerates theme mode, fonts, readable width, table overflow and
remote images - full parity is large.

What is genuinely headless:

- A renderer-neutral `Palette` (semantic role -> `Color`) in `kern-shell`, light and dark
  variants, and a total `Style -> Role` mapping in `paint.rs`. Tests: every `Style` maps to a
  role, both palettes define every role, contrast ratios stay above a threshold.
- A `Config` model (theme, font size, recent files, window placement) with defaults,
  forward-compatible unknown-key handling and a round-trip test. Parsing is the policy question:
  hand-rolled `key = value` (house style, zero deps - the JSON parser in `kern-layout` and the
  resource parser set the precedent) vs `serde`+`toml` (a new dependency under
  `docs/dependencies.md`).
- Font size -> `GdiFont` height -> `set_metrics` (the 023 DPI seam already re-lays out and keeps
  the caret); testable with `MockMetrics` at several sizes, including the find-strip height.
- Window placement serialization; applying it (`SetWindowPlacement`) is Windows-only.

What is not verifiable here: whether the window looks dark (title bar, scrollbar, find strip,
caret), whether the palette reads well, `DWMWA_USE_IMMERSIVE_DARK_MODE`/`SetWindowTheme` behavior,
`WM_SETTINGCHANGE` and high contrast. That is bring-up judgment.

One design point the unit must decide: `GdiBrushes`/`Theme` are currently fixed for the host's
lifetime. Runtime theme switching needs either brush recreation (small, `Host` owns an
`Option<GdiBrushes>` it can replace) or a documented restart-required rule. **Recommend**
recreate-and-repaint; a restart-only dark mode will feel broken.

Verdict: **Recommend** doing it model-first now - it is a v1 expectation, low risk, and the model
is honest on Linux - but do not build a settings UI or win32 dark-mode plumbing until bring-up
can judge the look. It is not a substitute for R1b if the product wants visible renderer progress.

---

## 3. Benchmark harness and the minimal claim-safe Windows run

Current state: `kern-bench` is the claim-safe harness (fixture hash, environment, percentiles,
JSON with `schema_version`, variance gate, regression detection) but it has **no shell workload**
and depends only on `kern-core`. There is no `windows/benchmarks/` packet. The
`cli_contract::json_combines_with_save_and_compare_baseline` flake is still open
(`.swarm/program.md` backlog).

### 3.1 Do this on Linux first (it is what makes the Windows run minimal)

1. Fix the flaky test with a very large `--threshold` (already the program's chosen fix).
2. Add shell rows to `kern-bench` using a headless `App` + `MockMetrics`:
   `app_open_ms` on the 3.8 MB fixture, `first_layout_ms`, `keystroke_to_plan_ms` (p50/p95 - the
   money metric), `paint_plan_ms`, `find_query_ms`, `replace_all_ms`, `composition_paint_ms`.
   `kern-bench` can depend on `kern-shell` directly: the Win32 host is `cfg(windows)`, so the
   headless app compiles everywhere. Keep the `Metric` names/order stable and bump
   `schema_version` if rows change.
3. Add a deterministic scripted input driver (a fixed event sequence) so Linux and Windows
   latency captures are comparable.
4. Implement the missing `KERN_LATENCY_LOG=<path>` in the host: one CSV row per input-driven
   paint (event, timestamp at dispatch, plan ms, paint ms). BRING-UP.md already promises it.
5. Write `windows/benchmarks/README.md` with the packet schema and the claim rules.

### 3.2 The minimal useful Windows run

One packet directory, one machine, one session:

```text
windows/benchmarks/<YYYY-MM-DD>-<machine>/
  environment.md   OS build, CPU, RAM, DPI scale, power plan, refresh rate,
                   rustc -Vv, cargo -V, VS toolchain, commit, binary SHA-256,
                   fixture SHA-256
  commands.txt     every command, verbatim
  report.json      the kern-bench JSON (core rows + shell rows)
  latency.csv      KERN_LATENCY_LOG capture of one scripted session
  screenshot.png   100% DPI, find strip open once
  claims.md        what the data supports, and explicitly what it does not
```

Scripted session: open the 3.8 MB fixture -> type 50 characters -> undo -> open find, query, next,
replace one -> replace all -> scroll one page -> close. Keep the machine on AC power, fixed refresh
rate, no other load.

What this proves: the harness runs on Windows, the shell rows exist there, and this machine's
p50/p95 for the listed operations. What it does **not** prove: cross-machine or cross-editor
comparisons, GPU paint cost (GDI only), or anything from a single run - report N repetitions and
the variance gate result, and state only what `claims.md` can defend. A cross-editor claim needs a
competitor harness and a separate packet.

---

## 4. The first Windows session

The deliverable is a bring-up report with artifacts and a triaged defect list - not a green
checklist. What one session should produce:

1. **Environment + build evidence:** `cargo build --release`, `cargo test --workspace`, console
   output, exact toolchain versions, DPI, and the commit/binary hash.
2. **Launch evidence:** a screenshot of the editor with `stress-test.md`, the title, and the caret;
   the first crash or rendering failure with an exact repro command.
3. **Triage table:** every BRING-UP.md item marked pass / fail / blocked with the observed
   behavior. Fix S1/S2 in-session where cheap; add a Linux regression test for any policy bug that
   can move into the headless layer. Everything else is filed with repro steps.
4. **Probe data (the reason a session is precious):**
   - regular vs bold vs italic advances for the corpus (feeds the style-aware metrics decision);
   - CJK/emoji fallback: measured extent vs drawn bounds;
   - baseline + clip screenshots with the find strip open;
   - DPI matrix 100/150/200% and a monitor move;
   - `KERN_REGENERATE_GOLDEN` from a Windows checkout (path + CRLF behavior);
   - the A/B wrap oracle on Windows x64 - it must match the Linux digests; a mismatch is a
     determinism finding, not a golden to bless.
5. **Latency capture:** the scripted session CSV from §3 (once `KERN_LATENCY_LOG` exists).
6. **Packaging + smoke:** `package-windows.ps1`, the zip contents, `smoke-windows.ps1`.
7. **Write-back:** update `windows/BRING-UP.md` with observed results, update the wiki, and leave
   the artifact packet committed or attached.

Non-goals for session one: DWrite, dark mode, tabs, images, or any rewrite prompted by a single
screenshot. Capture and triage first.

---

## 5. v1 parity gaps: images, math, Mermaid, outline, tabs, settings

| Feature | Windows today | macOS Kern | v1 call | Headless-testable? |
|---|---|---|---|---|
| Images | `U+FFFC` placeholder only | attachment renderers | local images minimum; remote behind a setting (macOS matrix has one) | decode/intrinsic-size/fallback model **yes**; drawing no |
| Math | none | inline + block renderer | explicit v1 limitation or plain-text fallback | model yes if added |
| Mermaid | none | fenced renderer | explicit v1 limitation (draw the code block) | no |
| Outline | none | heading anchors | **Option** for v1; cheap model + sidebar plan | **yes** |
| Tabs | one document per window | document controller | expected for desktop v1; big `App` refactor | model **yes**; strip paint Windows |
| Settings | none | preferences window | model-first now (§2) | model **yes**; look no |
| Plan chrome | text only | code chrome, quote bars, tables, bullets, tasks | **Recommend** R1b | **yes** |
| Strikethrough paint | not painted | yes | fold into R1b (cheap) | plan yes |
| Find strip | keyboard-only | native find UI | child `EDIT` control later | no |
| Installer/signing | portable zip only | DMG | Windows-only later | no |

Reading of the table: the cheapest honest v1 wins are plan chrome, settings and (if the product
wants it) outline; tabs are the most valuable expensive one; images are the big WYSIWYG gap but
their payoff needs a Windows renderer; math and Mermaid should be declared limitations unless the
product explicitly scopes them.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Bring-up readiness packet**: shell bench rows, latency log, probe scripts, artifact template, flaky fix | 4 | 2.5 | 1 | 1.14 | Multiplies the value of the first Windows session; all Linux-verifiable |
| 2 | **Settings + theme + dark mode (model-first)** | 3 | 2 | 1 | 1.00 | v1 expectation; look unverifiable here |
| 3 | **Data safety: external-change watch, autosave, crash recovery** | 4 | 3 | 2 | 0.80 | v1 blocker; mostly headless |
| 4 | **DWrite pure half**: `Shaper` seam, UTF-16 map, aggregation, fixture v2, strict replay | 4 | 3 | 2 | 0.80 | No COM; de-risks the real adapter |
| 5 | **R1b plan chrome** (+ strikethrough) | 3 | 3 | 1.5 | 0.67 | Fully plan-testable; backend-neutral |
| 6 | **Outline model + sidebar plan** | 2 | 2 | 1 | 0.67 | Cheap headless feature |
| 7 | **Tabs / multi-document** | 3 | 3.5 | 2 | 0.55 | Big `App` refactor; host strip is Windows |
| 8 | **Images (local)**: decode, intrinsic size, draw op | 3 | 3.5 | 2 | 0.55 | Payoff needs a Windows renderer |
| 9 | **Math / Mermaid** | 2 | 4 | 3 | 0.29 | Declare a limitation instead |
| - | **Bring-up session** (needs a host) | 5 | 3 | 3 | 0.83 | Outranks everything when unblocked: every judgment here is provisional until it runs |

### Recommended next 2

1. **Bring-up readiness packet** (or the bring-up session itself if a Windows host exists this
   cycle). It is the only unit that makes the scarce Windows session cheap and data-rich, it
   fixes a known flake, it implements `KERN_LATENCY_LOG` that BRING-UP.md already promises, and
   the shell bench rows are useful Linux baselines immediately.
2. **Settings + theme + dark mode, model-first.** Highest-ratio product feature that stays honest
   without a screen: palette/config/font-size are tested here, the Win32 application is thin and
   type-checked.

If the program wants the renderer line to continue instead, **R1b plan chrome** is the correct
renderer unit - and the DWrite COM backend still waits for bring-up.

---

## 7. Open questions

1. Is a Windows host available this cycle? It decides almost every item above.
2. DWrite bindings: add the `windows` crate for the shell's Windows target, or hand-roll COM
   vtables over `dwrite.dll`? (windows-sys does not expose it.)
3. Settings format and location: hand-rolled `key = value` under `%APPDATA%\Kern`, or
   `serde`+`toml`?
4. Does v1 include tabs, or is one-document-per-window enough for the first release?
5. Images in v1: local only, or remote behind a setting like macOS?
6. Math and Mermaid: explicit documented limitations, or plain-text/code fallbacks?
7. Where do the shell bench rows live: `kern-bench` depending on `kern-shell`, or a separate
   shell bench binary? (Current `kern-bench` is core-only.)
8. Is the 4096-entry shaped cache enough for the 3.8 MB fixture, or does it thrash? Measurable
   headlessly with `CachingMetrics` counters on a full layout.
9. Do regular/bold/italic Consolas advances differ enough to justify a style-aware metrics seam?
   (Windows probe only - still the blocker for the DWrite adapter.)
10. Does `LineStops` materialization per caret query show up in profiles? (026 report's open
    question; a per-line stop cache belongs beside the atom cache if it does.)
