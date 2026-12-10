# KU-win-025 refinement ideas - after shaping hooks + golden replay

Advisory brainstorm for the units after KU-win-025. Nothing here is committed scope. Tags:
**Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed in KU-win-025: three defaulted `TextMetrics` hooks (`break_opportunities`,
`run_advance`, `cluster_starts`), cluster atoms in wrapping, cluster-atomic carets with affinity,
`ShapedMockMetrics`, a hand-rolled JSON `MetricsFixture` + `ReplayMetrics`, an A/B wrap oracle
captured from f4bd9fe (34 digests over the 3.8 MB fixture), and a `PaintPlan` golden in
`kern-shell`. Still absent: any DirectWrite code, any GDI change, bidi, style-aware metrics,
breaks at run boundaries, cross-cluster shaping, and any run on Windows.

Since KU-win-024's ideas: §2.7 (the metrics seam) is done, §2.6 levels 1-2 (plan goldens,
fixture replay) are started, everything else there still stands - the window icon is still not
set (`win32.rs` has no `WM_SETICON`/`hIcon`), no settings persist, `windows/README.md` and
`windows/benchmarks/` do not exist, and `kern-bench` still has no shell workload.

---

## 0. What must not regress

1. **Default-hook equivalence.** The 34 A/B digests from f4bd9fe
   (`kern-layout/tests/golden/wrap_defaults.txt`) are the oracle for every change to
   `display_line_atoms`, `wrap_atoms` or `walk_line_stops`. A new hook is acceptable only if its
   default is bit-identical to today (`0.0 + a == a`), and the oracle is never auto-rewritten
   (capture is an `#[ignore]`d test gated on `KERN_CAPTURE_AB=1`).
2. **Offset contracts.** All hook offsets are UTF-8 byte offsets into one visible text run
   (display map text entry, hidden runs and widgets excluded), sorted; clusters include 0 and
   `len`; a break at `len` is legal; an opportunity inside a cluster snaps to the cluster end.
3. **Caret atomicity.** No caret stop inside a cluster, none inside a surrogate pair, and a tab is
   always its own atom even when a metrics declares a cluster over it.
4. **Goldens change only on purpose.** Regeneration stays behind an ignored test plus an explicit
   env var (`KERN_REGENERATE_GOLDEN=1`), and the diff is reviewed. Never bless in a normal run.
5. **`kern-layout` stays JSON-dependency-free.** The fixture parser is hand-written; adding
   `serde_json` there would undo a deliberate choice.
6. The A/B oracle hashes explicit `LineBox` fields, never `Debug` output; keep it that way.
7. **Renderer neutrality.** `PaintPlan` carries no Win32 types, `kern-view` stays
   `#![forbid(unsafe_code)]`, and both host and GNU targets stay clippy `-D warnings` clean.
8. **The A/B test is a gate, not a benchmark.** It costs ~3 minutes in a debug build; keep it in
   the suite, but do not add more full-document digests without checking the CI time budget.

---

## 1. The shaping seam after 025: what DirectWrite still needs

025 made the seam *hookable*, not *shaped*. These are the gaps a real DWrite metrics adapter will
hit, roughly in the order they will bite. Each is phrased as a contract question, because that is
what the next unit has to decide.

### 1.1 `run_advance` is consumed per cluster, so cross-cluster shaping is lost

Evidence: `push_text_atoms` in `kern-layout/src/layout.rs` calls `metrics.run_advance(cluster)`
with exactly one cluster; the trait doc in `metrics.rs` says "the whole run is shaped at once, so
kerning and ligatures across clusters are exact". Those two sentences cannot both be true for a
DWrite backend that shapes whatever argument it is given: shaping `"A"` and `"V"` separately is not
shaping `"AV"` (kerning), and Arabic joining forms depend on the neighbours.

Options:

| Option | Shape | Cost | Verdict |
|---|---|---|---|
| (a) Prefix calls | `run_advance(&text[..cluster_end])` per cluster | Exact x positions, O(n^2) shaping per run unless cached | **Reject** as the default; usable as a fallback |
| (b) Vector hook | `fn run_advances(&self, text: &str) -> Vec<f32>` (one per char), default = `advance` each | One shaping call per text entry; layout distributes cluster advances to chars | **Recommend** |
| (c) One shape call | `fn shape(&self, text: &str) -> Option<ShapedText>` with `{ clusters, advances, breaks }` | Guarantees clusters/advances/breaks come from one shaping pass; largest trait churn | **Option** - the cleanest long-term contract |

Notes for (b): the default must be exactly the current per-char fold so the A/B oracle is
unchanged; `CountingMetrics` keeps counting chars; `ReplayMetrics` can answer from the existing
per-char `advances` array (which is why the fixture is per char). A shaped double with a kerned
pair (`run_advance("AV") < run_advance("A") + run_advance("V")`) should prove that a line's width
comes from the full run, not the sum of isolated clusters.

Independent of the hook shape: **`walk_line_stops` re-atomizes the line on every query.** Each
caret rect, each `offset_at_point`, each hit-span line calls `display_line_atoms` again, so with a
real shaper every walk re-shapes the line. A cache is not a nicety here; it is what makes a shaped
backend usable in hit testing (see R1a in §5).

### 1.2 Run-boundary breaks are not expressible

Evidence: `display_line_atoms` skips `offset == 0` and `offset > text_len`. A trailing-space break
works (`offset == len` marks the last atom), but a break *before* a run cannot be expressed, and
neither can a break after a widget. Real cases:

- CJK between two styled runs: `中` (plain) `文` (link) - UAX #14 allows a break between
  ideographs, but each run only sees its own text, and the break is at offset 0 of the second.
- An image widget followed by text: a break after the widget is a normal line-break point.
- Hyphenation or a soft hyphen at a style boundary.

Options:

- **Recommend (cheap):** define `offset == 0` as "a line may break *before* this run" and have
  layout mark the previous atom of the line (a no-op at the visual line start). The default never
  returns 0, so the A/B oracle is unchanged.
- **Option (proper):** a line-scoped `fn line_breaks(&self, text: &str) -> Vec<usize>` over the
  concatenation of the line's visible text entries, mapped back to atoms by source offsets. That
  is the shape UAX #14 actually has (it is line-based), and it also fixes 1.3 for breaks.
- **Open:** should a break between two runs be expressed by the *preceding* run's `len` or the
  *following* run's `0`? Pick one and document it; the fixture format then needs the same rule.

### 1.3 Clusters do not merge across style runs

Each display entry is atomized separately, so a grapheme cluster split by a style boundary (a
combining mark in a different entry than its base, part of a ZWJ emoji inside a link) becomes two
atoms: a caret can stop between them and a line can wrap between them. DWrite shapes per style
run anyway, so the *advance* is defensible, but the *caret* is not.

- **Recommend (cheap):** never allow a break between a base atom and a following text entry whose
  first cluster starts with a combining mark or a ZWJ/VS continuation. This pairs with 1.2.
- **Option (full):** merge adjacent text atoms at the line level when the next entry's first
  cluster continues the previous one; the merged advance is the sum. More code, rare payoff.
- Document the rest as a limitation (025 already documents it in the build report).

### 1.4 Style and font are invisible to the metrics

`TextMetrics` has no style parameter: one metrics instance measures the whole document. Consequences:

- GDI measures with the regular font but paints strong/emphasis bold/italic (`gdi.rs`
  `GdiMetrics::advance` vs `GdiFont::handle_for`). In monospace this is usually invisible; in a
  proportional font the plan width and the drawn width disagree.
- A DWrite adapter cannot pick the font for a run by style, so bold/italic widths are wrong unless
  it is told.
- Fallback (CJK/emoji font linking) can live *inside* one metrics instance - no seam change needed
  - but `line_height()`/`ascent()` are document-global, so a fallback font with taller metrics is
  not reflected in `LineBox.height` and can clip.

Options: add a `StyleId`/`StyleSet` argument to the measurement calls (big trait churn), pass a
`MetricsSet` keyed by style into layout (medium churn), or document monospace-only until a Windows
probe shows the difference. **Open** until a Windows bring-up measures regular vs bold vs italic
advances for the corpus; **Recommend** a probe first, not a redesign.

### 1.5 Bidi is not a hook problem

Nothing in the pipeline reorders text: `DisplayMap` is monotone source <-> display, layout atoms are
logical order, `LineBox` has one x origin, `walk_line_stops` assumes x increases with display
offset, paint runs are pushed left to right in logical order, and selection geometry assumes
contiguous ranges. Arabic/Hebrew text therefore renders in logical order - wrong for RTL users.

`TextMetrics` hooks are orthogonal to this. A bidi unit needs: embedding levels per run (UAX #9,
e.g. the pure-Rust `unicode-bidi` crate), visual reordering per line, non-monotone caret mapping
with affinity, and visual-order paint runs. That is a large, risky unit - but its *model* (levels,
reorder, caret mapping) is fully testable on Linux, which makes it a genuine headless feature
candidate, unlike dark mode.

- **Recommend:** document "no bidi" as an explicit v1 limitation rather than leaving it implicit.
- **Option (post-v1):** a headless bidi model unit before any Windows paint work.

### 1.6 Position-dependent advances

Tabs already are (AtomKind::Tab, `tab_advance(x)`), and that is the only one modelled. Kerning and
ligatures are position-dependent in the sense of 1.1. Glyph offsets/bearings (italic overhang,
negative side bearings) cannot be expressed at all: line width is a sum of advances. That is fine
for M0 monospace and acceptable for layout if the painter draws shaped runs at plan x; do not try
to model per-glyph offsets in `kern-layout` - that belongs to the renderer.

### 1.7 UTF-16 offsets and the fixture format

The contracts are UTF-8 bytes (Rust `&str`); DWrite speaks UTF-16 code units. Conversion is a
prefix scan and clusters never split surrogate pairs, so every DWrite cluster boundary maps to a
valid UTF-8 boundary. A recorder must also aggregate DWrite's per-glyph advances into one advance
per scalar (an astral char is one `char`, two UTF-16 units, one fixture entry).

Gaps in the fixture format itself:

- **No vertical metrics.** `MetricsFixture` has no `line_height`/`ascent`, so a capture from a real
  Windows font replays with `MockMetrics`' 20/15 and a plan golden would have wrong line geometry.
  **Recommend** optional `line_height`/`ascent` (and `widget_advance`) fields, defaulting to the
  mock when absent.
- **No font identity.** Add optional recorder metadata (`font`, `font_version`, `dpi`, `style`);
  unknown keys are already skipped on read - but `to_json` drops them, so a round-trip loses
  metadata. Either add a `metadata` field or document that fixtures are write-only for metadata.
- **One run per fixture.** `ReplayMetrics` replays one text run; a document needs a set. **Option:**
  `ReplayMetrics::from_fixtures(Vec<MetricsFixture>)` or a small `MetricsLibrary` keyed by run text.
- **Exact-text matching collapses duplicates.** `ReplayMetrics` keeps the first record per text
  (`if !runs.iter().any(...)`), so two occurrences of `"a"` with different advances cannot be
  replayed distinctly. Fine for test-sized fixtures; document it.
- **Silent mock fallback.** Unrecorded text falls back to `MockMetrics`, which can mask a bad
  golden. **Recommend** a strict mode (flag or constructor) that panics/errors on unrecorded text.
- **Breaks are not validated** for sortedness/dedup (clusters are normalized internally). Minor.

### 1.8 A DWrite backend's implementation checklist

For the next unit to be concrete, here is what a `DWriteMetrics` must actually provide:

1. A factory and text formats per style variant (regular/bold/italic, size from DPI).
2. Itemization + script analysis + font fallback (`IDWriteTextAnalyzer::AnalyzeScript`,
   `GetGlyphs`, `GetGlyphPlacements`), or `IDWriteTextLayout` per run.
3. Cluster map in UTF-16 -> UTF-8 byte offsets (shared, pure, tested on Linux).
4. Advances per cluster from glyph placements, aggregated per scalar.
5. Break opportunities (`AnalyzeLineBreakpoints` or a UAX #14 crate) at line scope (1.2).
6. Line height/ascent: primary font metrics today; per-line max if fallback matters (1.4).
7. A recorder that writes `MetricsFixture` + font/DPI metadata, run once on Windows, checked in.

---

## 2. Renderer R1: GDI polish and the first DWrite adapter

### 2.1 Where it is

`kern-shell/src/gdi.rs` is the whole renderer: one Consolas family at 16 px scaled by DPI,
regular/bold/italic `HFONT`s, per-char `TextMetrics` (ASCII cached cell width, everything else a
`GetTextExtentPoint32W` call), and a `GdiPainter` drawing runs/hits/selection/composition/caret
with `TextOutW`. `paint_frame` in `win32.rs` creates a memory DC + bitmap on every `WM_PAINT` and
deletes them at the end. `PaintPlan` already carries `baseline`, per-run `width` and style bits.

### 2.2 Ranked defects

| # | Item | Evidence | Impact | Fix in | Linux-verifiable? |
|---|---|---|---|---|---|
| 1 | Metrics/painter font mismatch | `GdiMetrics` measures regular; `handle_for` paints bold/italic | Low now, real later | R1 | Partly (style plumbing in plan); probe on Windows |
| 2 | No font fallback probe | Consolas has no CJK/emoji; measure vs drawn can disagree | High for CJK | R1 probe / R2 | Only the fixture/replay side |
| 3 | Per-char non-ASCII GDI call, no cache | `GdiMetrics::advance` | Med (CJK) | R1a | **Yes** (`CountingMetrics`) |
| 4 | Baseline ignored | painter draws at line top; plan has `baseline` | Low now, wrong with fallback | R1 | Arithmetic yes, visual no |
| 5 | Back buffer recreated per paint | `paint_frame` | Med | R1 | Policy yes, perf no |
| 6 | Brushes per paint; caret brush per line | `GdiPainter::paint` | Med | R1 | Policy yes, perf no |
| 7 | No clipping | no `IntersectClipRect` in the shell | Low-Med | R1 | Rect math yes, visual no |
| 8 | No plan chrome | `PaintPlan` has no code background, quote bar, table rules, bullets, task boxes | Med (WYSIWYG feel) | R1b | **Yes, fully** |
| 9 | Per-char geometry duplicated outside layout | `line_runs`/`line_stops` in `app.rs`, `composition_paint` in `kern-view` | **Med now** (disagrees with shaped metrics) | R1a | **Yes, fully** |
| 10 | `GetTextMetricsW` unchecked; DPI truncation | `gdi.rs` (`FONT_HEIGHT * dpi / 96`) | Low-Med (zero-height editor) | R1 | **Yes** (pure guard/MulDiv) |
| 11 | No pixel goldens | tests assert structure only | High (regressions invisible) | R1 | No - Windows DIB only |

Item 9 is the most important new finding: the paint plan and the hit-span table walk text with
`metrics.advance(ch)` per char while layout wraps with `cluster_starts`/`run_advance`. Today they
agree because the defaults are per-char; the moment a shaped metrics is plugged in (even
`ShapedMockMetrics` in a shell test), `TextRun.width` and hit spans disagree with the line's
width and caret stops. Invariant to add now:
`sum(run.width) == line.width` and `last stop x == line.width` per visible line under a shaped
double.

### 2.3 R1a: the Linux-verifiable half (recommend first)

1. **Public line-stop walk.** Export the atom/stop iteration from `kern-layout` (today
   `walk_line_stops` is `pub(crate)`) as a `LineStops` iterator or a `LayoutView::line_stops`
   method. `kern-shell` (`line_runs`, `line_stops`) and `kern-view` (`composition_paint`) consume
   it instead of re-deriving geometry. One implementation, one set of cluster/tab/widget rules.
2. **`CachingMetrics<M>`** in `kern-layout`: an interior-mutable memo (per text -> advances,
   clusters, breaks) like `CountingMetrics`. Test with `CountingMetrics`: a second layout and a
   full hit-test walk measure zero chars. This is the cheapest real CJK win and it is pure logic.
3. **Fixture v2:** optional vertical metrics + font metadata, strict replay, multi-fixture replay
   (1.7). Small, and it is what makes a Windows capture usable on Linux.
4. **A shaped plan golden:** one `paint_plan_golden` scenario with `ShapedMockMetrics` (a cluster
   with a combining mark, a widget, a tab) so plan/layout agreement is locked by a golden, not
   only by an invariant.
5. **Pure geometry helpers with tests:** baseline draw y (`line_y + baseline - font_ascent`),
   clip rectangles, DPI via `MulDiv`, and a zero-line-height guard.

### 2.4 R1c: Windows-only polish (do after a screen exists)

Persistent back buffer and brushes keyed by size/theme; `IntersectClipRect` for the editor
viewport and find strip; baseline-correct `TextOutW`; measure with the font that draws; fallback
probe (measure vs `GetBoundsRect`/DIB round-trip); DPI font size with `MulDiv`. All of these are
judged on Windows by screenshot and a frame-time log, not by Linux tests - the logic can be
factored pure, but the payoff cannot be verified here.

### 2.5 DWrite metrics adapter + `IDWriteBitmapRenderTarget`

Split the adapter so that only the COM call is untestable:

| Component | Linux host tests | GNU check | Windows only |
|---|---|---|---|
| UTF-16 <-> UTF-8 cluster/offset conversion, per-scalar advance aggregation | **Yes** (pure) | - | - |
| Cluster/break normalization + validation, fixture recording | **Yes** (pure) | - | - |
| Shape cache, fallback decision table, per-line ascent/descent selection | **Yes** with a fake `Shaper` | - | - |
| `DWriteShaper` (`GetGlyphs`/`GetGlyphPlacements`) | No | Types only | **Yes** |
| `IDWriteBitmapRenderTarget` creation + draw | No | Types only | **Yes** |
| Paint mapping `PaintPlan` -> draw ops (font/weight/color/x/y per run) | **Yes** (golden) | - | executor only |
| Pixel result, antialiasing, baseline, fallback, performance | No | - | **Yes** |

Design notes:

- Define a small `Shaper` trait (`shape(text, style) -> ShapedRun`) whose DWrite impl is inside
  `cfg(windows)` and whose fake impl is a test double. The whole adapter (cache, cluster mapping,
  per-scalar aggregation, fixture recording) then runs on Linux against the fake. This is the same
  trick 025 used with `ShapedMockMetrics`, one level lower.
- The painter's smallest step is `IDWriteGdiInterop::CreateBitmapRenderTarget(hdc, w, h)` over the
  existing memory DC, then draw each plan run as its own layout at `run.x`. Per-run drawing keeps
  width disagreements from accumulating; the plan width stays the layout's (shaped) width.
- **Open:** does `windows-sys 0.101` expose `IDWriteFactory`/`IDWriteTextAnalyzer`/
  `IDWriteBitmapRenderTarget`? If not, decide between raw vtables and adding the `windows` crate
  for the DWrite module only. Also note the GNU target only *checks*; mingw may lack the DWrite
  import library at link time, which is fine while the release build is MSVC.
- **Recommend:** do not start this before a Windows session judges R1. The pure half can land
  early; the COM half is unverifiable here.

---

## 3. Settings / theme / dark mode vs more renderer plumbing

Where it is today: `Theme` is a `COLORREF` struct in `gdi.rs` with a fixed light palette; nothing
persists (not even window placement); `FONT_HEIGHT` is a constant; there is no config file, no
dark-mode Win32 calls (`SetWindowTheme`, `DWMWA_USE_IMMERSIVE_DARK_MODE`, dark scrollbar/menu), and
no settings UI.

What is genuinely headless:

- A renderer-neutral `Palette` (semantic roles -> `Color`) in `kern-shell`, with light/dark
  variants; GDI converts to `COLORREF`. Tests: every `Style` maps to a role, both palettes are
  complete, contrast ratios stay above a threshold.
- A `Config` model (theme, font size, recent files, window placement) with defaults, forward
  compatibility (unknown keys), and a round-trip test. Parsing is the policy question: hand-rolled
  (house style, zero deps - `kern-layout`'s JSON and `build_support/resource.rs` set the
  precedent) vs `serde`+`toml` (new dependency under `docs/dependencies.md`).
- Font size -> `GdiFont` height -> `set_metrics` (the 023 DPI seam already exists), so a font-size
  change is an existing, tested path.
- Window placement is serializable, but applying it (`SetWindowPlacement`) is Windows-only.

What is not verifiable here: whether the window actually looks dark (title bar, scrollbar, find
strip, caret), whether the palette reads well, and whether `WM_SETTINGCHANGE`/high-contrast
handling is right. That is bring-up judgment.

Is it a better next step than renderer plumbing? **Depends which plumbing:**

| Candidate | Linux-verifiable substance | v1 value | Verdict |
|---|---|---|---|
| R1a (stop walk, cache, fixture v2, shaped golden) | High | High (correctness + CJK perf) | **Better than theme** |
| Theme/settings (model + config + palette) | Medium (model only; look is unverifiable) | High (expected at v1) | **Better than DWrite/GDI Windows plumbing** |
| R1b plan chrome | High (plan goldens) | Medium (WYSIWYG feel) | Comparable to theme |
| DWrite adapter/painter | Low here | High later | **Worse** without a Windows host |

Verdict: theme/settings is a good unit *if scoped model-first* (palette + config + font size +
thin Win32 adapter), but it is not a better use of this host than R1a, which continues exactly the
infrastructure 025 just built. If the product wants visible polish, do theme after R1a; if it
wants engineering leverage, R1b (plan chrome) is the alternative.

---

## 4. Benchmark harness and Windows bring-up

`kern-bench` still has no shell workload (verified: nothing matching `shell`/`latency`/
`paint_plan` under `crates/kern-bench`), and there is no `windows/benchmarks/` packet. The
024 §3 plan still applies; the deltas since then:

- **Shell rows that can run on Linux now** (headless `App` + `MockMetrics`): `app_open_ms`,
  `first_layout_ms`, `keystroke_to_plan_ms` (p50/p95 - the money metric), `paint_plan_ms`,
  `find_query_ms`/`replace_all_ms`, `composition_paint_ms`. These are real claims about the
  platform-neutral core and back the next Windows packet.
- **Windows-only rows:** `gdi_paint_ms`, `dwrite_paint_ms`, `set_metrics_ms` with a real font,
  and the latency log (`KERN_LATENCY_LOG=<path>`, one CSV row per input-driven paint).
- **Harness maintenance now:** fix the flaky
  `kern-bench cli_contract::json_combines_with_save_and_compare_baseline` with a huge
  `--threshold` (already in `.swarm/program.md`), and consider a report `schema_version`.
- **A/B oracle cost:** the 3.8 MB equivalence test is ~3 min in debug. If CI time becomes a
  problem, add a release-mode or sampled lane rather than deleting configurations.

Bring-up checklist: reuse KU-win-024 §4 as-is (preflight, launch/window, editing, IME matrix,
DPI, find/replace and files, packaging, scripts) and add the 025-specific rows:

- [ ] Replay a GDI-captured `MetricsFixture` on Windows and compare plan/layout widths against
      the live font (the recorder and the metrics must agree before trusting Linux replay).
- [ ] Run the A/B oracle on Windows x64 - it should match the Linux digests (IEEE f32, no x87);
      a mismatch is a real determinism finding, not a golden to bless.
- [ ] Regular vs bold vs italic advances for the corpus (feeds 1.4).
- [ ] Fallback probe: CJK/emoji measured extent vs drawn bounds (feeds 2.2 #2).
- [ ] Baseline screenshot and clip check with the find strip open (feeds R1c).
- [ ] `KERN_REGENERATE_GOLDEN` works from a Windows checkout (paths, CRLF).
- [ ] Confirm the painted plan width equals the layout width on a real document (invariant 2.2 #9).

No Windows host means bring-up stays blocked; the checklist is the deliverable until one exists.

---

## 5. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance of subtle bugs or
rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **R1a: stop-walk unification + `CachingMetrics` + fixture v2 + shaped golden** | 4 | 2 | 1 | 1.33 | Direct continuation of 025; all Linux-testable |
| 2 | **Settings + theme + dark mode (model-first)** | 3 | 2 | 1 | 1.00 | v1 expectation; look unverifiable here |
| 3 | **Shell benchmark workload + latency log + flaky fix** | 3 | 2.5 | 1 | 0.86 | Headless rows back every future claim |
| 4 | **Bring-up validation** | 5 | 3 | 3 | 0.83 | Blocked without a Windows box; jumps to #1 when one exists |
| 5 | **Data safety: external-change watch, autosave, crash recovery** | 4 | 3 | 2 | 0.80 | v1 blocker; mostly headless |
| 6 | **GDI resource/geometry polish (R1c)** | 3 | 2 | 2 | 0.75 | Cheap, but judged only on Windows |
| 7 | **DWrite bitmap render target painter** | 4 | 3 | 3 | 0.67 | Needs a Windows judgment of R1 first |
| 8 | **R1b: plan chrome (code bg, quote bar, table rules, bullets, task boxes)** | 3 | 3 | 1.5 | 0.67 | Fully plan-testable; visible payoff needs a screen |
| 9 | **DWrite metrics adapter** | 4 | 4 | 4 | 0.50 | Pure half can land early; COM half unverifiable |
| 10 | **Bidi model (headless)** | 3 | 4 | 3 | 0.43 | Real for RTL users; big; decide v1 scope |

### Recommended next 2

1. **R1a: stop-walk unification + `CachingMetrics` + fixture v2 + shaped plan golden.** It is the
   only unit that both fixes a real pending inconsistency (paint/hit geometry vs shaped layout)
   and extends the golden infrastructure 025 just paid for. Everything is provable on this host,
   and it leaves the DWrite adapter with a tested seam instead of a speculative one.
2. **Settings + theme + dark mode, model-first.** The smallest v1-visible feature that is still
   honest without a Windows host: palette/config/caret math tested here, Win32 application thin
   and type-checked for the GNU target. If the program prefers claim infrastructure instead, the
   shell benchmark workload is the substitute.

If a Windows box or VM appears this cycle, **bring-up validation outranks both** - every judgment
in this document (R1 vs R2, fallback, baseline, dark mode) is a guess until the app runs.

---

## 6. Open questions

1. Is a Windows host available this cycle? It decides almost every item above.
2. For the shaping seam: vector advances per run (1.1b) or one consolidated `shape` call (1.1c)?
3. Should a run-boundary break be expressed by the preceding run's `len` or the following run's
   `0` (1.2)?
4. Do regular/bold/italic Consolas advances actually differ enough to justify a style-aware seam
   (1.4)?
5. Is bidi in v1 scope, or an explicit documented limitation (1.5)?
6. Does `windows-sys 0.101` expose the DWrite interfaces, or is the `windows` crate needed for
   that module?
7. Settings format: hand-rolled TOML subset (zero deps) or `serde`+`toml` (policy decision)?
8. Is dark mode required for v1, or is the portable zip enough for the first release?
9. Should the fixture format carry font identity/DPI metadata now, or when the first real
   capture is recorded?
