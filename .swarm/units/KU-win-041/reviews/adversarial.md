# Adversarial review - KU-win-041 (DirectWrite text rendering)

- **Unit:** KU-win-041 - DirectWrite shaping/painting on Windows with the GDI fallback preserved
- **Reviewer:** adversarial subagent (read-only; no repo source modified)
- **Date:** 2026-12-13
- **Tree:** `0ca8aed` + the unit's uncommitted changes (`windows/crates/kern-shell/src/{dwrite,dwrite_com,text_backend}.rs` new, `gdi.rs`/`win32.rs`/`lib.rs` modified)
- **Scope reviewed:** `windows/crates/kern-shell/src/{dwrite,dwrite_com,text_backend,gdi,win32,lib}.rs`, `windows/crates/kern-shell/tests/`, `windows/crates/kern-layout/src/{metrics,utf16}.rs`, `.swarm/units/KU-win-041/{brief,plan,build}/`
- **Severity scale used:** S1 blocker (crash / data loss / UB / security) · S2 major (wrong rendering on ordinary content, broken core feature) · S3 moderate (edge cases, policy controls, mixed modes) · S4 minor (sub-pixel, docs, evidence nits)
- **Verdict:** **pass-with-findings** - no S1, the DWrite path is structurally sound and the GDI fallback is genuinely unchanged, but two ordinary-content rendering inconsistencies (F-AR-001) and three mixed-engine/fallback-policy gaps (F-AR-002..004) are real.

## Method

Read every in-scope file end to end, then attacked: cluster-map semantics against `clusters_from_utf16`, the COM lifetime in `DwriteText`/`DwriteTarget`/`BitmapRenderer`, the metrics/painter style pipeline, the per-run fallback decision, the forced-GDI switch, the band-copy painting math, and the evidence. Re-ran the Linux gates (`cargo test --workspace`, clippy host + GNU, `cargo check --target x86_64-pc-windows-gnu`, fmt), decoded/inspected the Windows captures with ImageMagick, cross-checked the probe log against the fixture table, and checked the `windows` 0.61 generated wrappers for the APIs whose count parameters looked suspicious. Windows-only behavior that could not be driven from this host is marked "reasoned, not executed".

## Findings

### F-AR-001 - [S2] Block base style is missing from the paint plan: headings and code blocks are measured with one face and painted with another under DirectWrite

- **Severity:** S2
- **Confidence:** high (paint side verified by execution; the width consequence follows from the unit's own per-style design)
- **Evidence:**
  - Layout applies the block base: `windows/crates/kern-layout/src/layout.rs:895` (`base.union(ShapeStyle::from_set(*styles))`) with `base = ShapeStyle::from_block(block)` (`engine.rs:2401`); `from_block` makes headings bold and fenced/indented code monospace (`metrics.rs:94-100`). The existing test `windows/crates/kern-layout/tests/styled_seam.rs:268-275` asserts a heading is measured bold "even though its text carries no inline style".
  - The paint plan carries only inline styles: `windows/crates/kern-shell/src/app.rs:4777-4787` builds `Style::from_set(*styles)` per segment; `LinePaint` has no block kind. The DWrite painter then derives its shaping style from that inline-only value: `windows/crates/kern-shell/src/dwrite_com.rs:677-692` (`shape_style`).
  - Executed probe (`.swarm/scratch/KU-win-041/probe`, MockMetrics): for `# Heading text` the run is `strong: false`, and for a fenced code line the run is `code: false` (`Text { ..., code: false, ... } text="code line"`). So the heading is measured BOLD / painted regular and the code block is measured MONOSPACE / painted proportional.
  - The GDI path hides this because there is one family (Consolas): `gdi.rs:262-273` selects bold/italic variants that are cell-compatible with regular. DirectWrite does not hide it: `dwrite_com.rs:253-297` creates a different family/weight/slant per style, and `metrics.rs:139-152` states a backend whose bold/italic/code faces measure differently overrides `advance_styled`.
- **Repro:** the probe above (`cd .swarm/scratch/KU-win-041/probe && cargo run`) prints the paint styles; on Windows, open a document with an H1 and a fenced code block in DWrite mode and compare the glyph run end with the selection band / caret at line end (or click just right of the painted glyphs and watch the caret land left of the click).
- **Expected:** the painter shapes a run with the same style the layout measured it with (base ∪ inline), so caret, selection and painted glyphs share one advance sequence.
- **Actual:** code-block lines are measured in Consolas but painted in Segoe UI Regular (a large width difference per line, e.g. ~10-20% on typical code); headings are measured in Segoe UI Bold but painted Regular (a smaller drift). Caret stops, selection bands and hit testing come from the wider metric, glyphs from the narrower paint, so the caret at line end floats past the text and clicking on the last glyphs maps to an earlier offset.
- **Fix:** carry the block's `ShapeStyle` (or `BlockKind`) into `LinePaint`/`TextRun` and union it in `shape_style`, or have `line_runs` emit the already-unioned style. Also consider painting the base bold/mono weight, which is the long-standing visual half of the same gap.
- **Note on the evidence:** the check that produced `build/selection-vs-text.txt` only flags `content_right > selection_right` (painted text never wider than the selection); its script (`.swarm/scratch/KU-win-041/selection_check.py:1-7,43-47`) counts every other row as "inside". This bug is painted text *narrower* than the selection, so that check cannot see it (min = 0 is reported from rows where they coincide).

### F-AR-002 - [S3] Per-run shaping failure falls back to GDI metrics while the painter keeps DirectWrite: one line is laid out by one engine and drawn by another

- **Severity:** S3
- **Confidence:** high for the mechanism; effect is on complex/RTL text, a declared non-goal
- **Evidence:**
  - `FallbackMetrics::shape_styled` (`dwrite_com.rs:520-528`) calls `dwrite.text.try_shape(...)` and on `None` returns `self.gdi.shape_styled(text, style)`.
  - `try_shape` (`dwrite_com.rs:189-194`) returns `None` not only on COM failure but on any cluster-map conversion failure: `shaped_run_from_clusters` hands the map to `clusters_from_utf16`, which returns `RtlUnsupported`/`NotMonotonic` for the decreasing visual-order maps DirectWrite produces for RTL runs (`windows/crates/kern-layout/src/utf16.rs:244-256, 101-108`) and `InvalidAdvance` for negative/overflowing advances.
  - The painter makes its own decision and never consults the metrics: `draw_run` (`dwrite_com.rs:694-725`) creates a layout for the same text and draws it with DirectWrite whenever the target/layout succeeds.
- **Repro:** on Windows, open a file containing an Arabic or Hebrew line (or any run whose DWrite cluster map is non-monotonic) with `KERN_TEXT_BACKEND` unset and `KERN_RENDER_LOG` set. `text-backend=directwrite` is reported, but the atoms for that run come from Consolas cell widths while the glyphs are DWrite-shaped.
- **Expected:** the paint path and the metric path agree per run - either both DirectWrite or both GDI.
- **Actual:** the line is a hybrid: caret stops, selection and wrapping use GDI monospace advances; glyphs are shaped (and possibly reordered) by DirectWrite at those x positions, so text can overlap, sit outside its selection, and the caret does not track the glyphs. The report describes this as "falls back to per-char logical advances, so RTL lines may misalign" - in the shipped stack it does not fall back to DWrite per-char, it falls back to GDI. (An additional unverified risk: with a pure-RTL paragraph and the 1e6-wide layout, leading alignment could place the run at the far end of the layout box. Not executed.)
- **Fix:** make the fallback decision shared: have `FallbackMetrics` expose the path it took for a run (or shape through the same `TextMetrics` in the sink) and skip DirectWrite painting for a run whose metrics came from GDI. Adding bidi-level support to the converter (`clusters_from_utf16_with`) would fix the common RTL case instead of degrading it.

### F-AR-003 - [S3] `KERN_TEXT_BACKEND=gdi` is silently lost on the next font-size/tab-width change

- **Severity:** S3
- **Confidence:** high (code path is explicit)
- **Evidence:**
  - `platform_metrics` honors the switch (`dwrite_com.rs:571-586`), but `FallbackMetrics::with_config` (`dwrite_com.rs:545-554`) always does `attempt(|| DirectWriteMetrics::new(dpi, config.font_size)).into_primary()` with no environment check.
  - `with_config` is called for font-size or tab-width changes (`app.rs:1997-2010`), and the settings sheet exposes both.
  - No `report_backend` runs on that path, so `KERN_RENDER_LOG` keeps saying `gdi` after the backend has actually switched to DirectWrite.
- **Repro:** run with `KERN_TEXT_BACKEND=gdi KERN_RENDER_LOG=log.txt`, change the font size in settings; the text becomes proportional (DWrite) while `log.txt` still says `text-backend=gdi`.
- **Expected:** the escape hatch documented as "a broken driver can be escaped without a rebuild" stays in force for the process lifetime.
- **Actual:** a settings change re-enters the broken path, and the log does not reflect it.
- **Fix:** store `forced_gdi` in `FallbackMetrics` (set in `platform_metrics`) and honor it in `with_config`; call `report_backend` whenever the path may have changed.

### F-AR-004 - [S3] Painting fallback draws GDI monospace text at DirectWrite-measured coordinates; the reported path can say DirectWrite when painting is permanently GDI

- **Severity:** S3
- **Confidence:** high
- **Evidence:**
  - The sink returns `false` when the target or a layout cannot be created (`dwrite_com.rs:754-809`), and `gdi.rs:674-700` then draws every run with the GDI `HFONT` and `TextOutW` at `run.x`/`baseline_top(line...)` - positions produced by the DirectWrite metrics.
  - `gdi_interop`/`rendering_params` are optional (`dwrite_com.rs:113-114`); when either is `None` the metrics are still DirectWrite and `FallbackMetrics::path()` (`dwrite_com.rs:452-457`) still reports `DirectWrite`, so the render log claims the DWrite backend while every line is painted with GDI.
- **Repro:** reason from code; hard to force at runtime. Any `CreateBitmapRenderTarget`/`CreateTextLayout` failure (OOM, driver reset) hits it; a host whose `GetGdiInterop` fails hits it permanently.
- **Expected:** when painting cannot use DirectWrite, the fallback is visually coherent, and the reported path describes what is actually drawn.
- **Actual:** proportional-metric x positions with monospace glyphs - text overlaps or leaves gaps, selection/caret no longer bound the glyphs. No crash, so it is "safe", but not a coherent fallback.
- **Fix:** when the sink cannot draw, the painter could still be correct by using the GDI metrics for that paint; practically, decide the backend once (if painting is unavailable, build `FallbackMetrics` without `dwrite`), and include the paint path in the reported line.

### F-AR-005 - [S4] Fallback-font line metrics: the painter's baseline compensation uses the style format's "Mg" ascent, not the layout's actual line ascent

- **Severity:** S4
- **Confidence:** low-medium (reasoned from DirectWrite line-metric semantics; not executed)
- **Evidence:** `ascent_for` caches the baseline of a "Mg" layout at the style format (`dwrite_com.rs:219-233`, `305-330`); `draw_run` places the layout so that `origin_y + ascent_for(style) == line.y + line.baseline` (`dwrite_com.rs:712-724`). `IDWriteTextLayout::Draw` positions glyphs at `origin_y + <line ascent of the actual text>`, and the line ascent grows when font fallback (CJK, emoji) contributes a taller face. The band copy clips to `[floor(line.y), ceil(line.y+line.height))` (`dwrite_com.rs:756-760`), so glyphs that stick outside the line box are also cut, unlike the GDI path.
- **Repro:** reasoned only; a run with a fallback font whose ascent exceeds Segoe UI's (at 16 px, 17.27 px) would show glyphs lower than the caret and possibly clipped.
- **Expected:** the painted baseline equals `line.y + line.baseline` for every run.
- **Actual:** for runs containing taller fallback faces the glyph baseline can sit lower, and the band can clip the excess.
- **Fix:** shape the run first, read the layout's actual line metrics for the run text, and compensate with those (or draw per glyph run with an explicit baseline instead of relying on the layout origin).

### F-AR-006 - [S4] `IsPixelSnappingDisabled` returns "snapping enabled", contrary to its comment and to the report's exact-x claim

- **Severity:** S4
- **Confidence:** high (API semantics; sub-pixel effect)
- **Evidence:** `dwrite_com.rs:821-829` returns `Ok(false.into())` with the comment "Subpixel positions are the layout's: snapping would move runs off the caret geometry". `IsPixelSnappingDisabled` returns TRUE to *disable* snapping; FALSE enables it. The report also says "the run x coordinates are exactly the ones the layout measured".
- **Repro:** code inspection.
- **Expected:** return `true.into()` if the comment is the intent; glyph origins stay at the layout's fractional x.
- **Actual:** DWrite snaps glyph-run origins to whole pixels (pixels-per-dip 1.0), so painted x can differ from the measured x by up to 0.5 px. This may even be visually preferable because the caret/selection are rounded - but the code and the report say the opposite of what it does.
- **Fix:** decide which behavior is wanted, then make the return value, the comment and the report agree.

### F-AR-007 - [S4] `widget_advance` does not fall back to GDI, contradicting the "every TextMetrics method falls back" claim

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `FallbackMetrics::widget_advance` (`dwrite_com.rs:495-500`) calls `dwrite.widget_advance(widget)`, whose implementation (`dwrite_com.rs:409-414`) uses `DirectWriteMetrics::advance_styled` - not the `FallbackMetrics` one - so a COM failure yields `max(0, 0) = 0`. The GDI implementation (`gdi.rs:388-390`) returns `max(U+FFFC advance, 2 * cell)`. The report claims "every `TextMetrics` method tries DirectWrite and falls back to GDI on failure."
- **Repro:** code inspection; a COM failure for U+FFFC.
- **Expected:** a failed DWrite widget measurement returns the GDI width.
- **Actual:** 0 width; the widget atom collapses and following text overlaps the placeholder.
- **Fix:** in `FallbackMetrics::widget_advance`, try `dwrite.widget_advance` only when the underlying advance succeeds, else use `self.gdi.widget_advance(widget)`.

### F-AR-008 - [S4] Evidence: the "metrics/painter agreement" check is one-directional, and the 1215/0 test claim is not reproducible in one run

- **Severity:** S4
- **Confidence:** high
- **Evidence:**
  - `build/selection-vs-text.txt` reports only `min(selection_right - text_right) = 0`; the generating script (`.swarm/scratch/KU-win-041/selection_check.py`) explicitly only flags `content_right > selection_right`, so it cannot detect painted text narrower than the selection (F-AR-001) or left-edge/vertical misplacement.
  - The recorded `build/gates/linux-test-workspace.log` does sum to 1215 passed / 0 failed (verified by summing its `test result` lines), but my re-run on the same tree produced 1214 passed / 1 failed: `kern-bench::cli_contract::json_combines_with_save_and_compare_baseline` tripped the benchmark variance gate under machine load (`n=2 < min_runs=3`). It passes when run alone. Not caused by this unit (kern-bench is untouched), but the reported number is load-dependent.
- **Repro:** `cd windows && cargo test --workspace --no-fail-fast` (under load), then `cargo test -p kern-bench --test cli_contract json_combines_with_save_and_compare_baseline`.
- **Expected:** the report's validation claims are reproducible or qualified.
- **Actual:** the pixel evidence is reproducible exactly (see below), the test count is not always.
- **Fix:** quote the gate log as the source (it is honest), and add a two-directional alignment check (text_right - selection_right and text_left - selection_left) to the metrics/painter validation.

## What held up

- **Cluster conversion (verified by execution).** `shaped_run_from_clusters` (`dwrite.rs:51-67`) composes starts from cumulative UTF-16 lengths and delegates to `clusters_from_utf16`; the six unit tests pass (`cargo test -p kern-shell --lib dwrite` -> 6 passed). The recorded fixtures match `build/probe-cluster-maps.log` entry for entry, and the probe log shows `cluster-sum == layout-width == widthIncludingTrailingWhitespace` for all four samples. Surrogate pairs stay one cluster, equal offsets merge, a trailing zero-length entry folds into the previous cluster, overrun/surrogate-interior/NaN maps are rejected.
- **No unsafe UB found in the COM glue.** `CoInitializeEx` runs before any factory (`win32.rs:140`); all DWrite use is on the UI thread; `Host` (and with it the app metrics and `DwriteTarget`) is dropped on the UI thread in `WM_DESTROY` (`win32.rs:617-625`); the renderer and target are kept alive across `Draw` by owned COM references; the `GetCurrentTransform` out-pointer write matches the COM contract. `Rc<DwriteText>` keeps the factory/formats alive for every metrics clone.
- **COM failure paths do not panic or half-initialize state.** `DwriteText::new` collapses every required step with `?` into `Option`, `attempt` turns that into the GDI path, and there is no global singleton to leave half-built (`text_backend.rs:79-84`, `dwrite_com.rs:108-134, 571-586`). Injected-failure policy tests pass.
- **`GetLineMetrics`/`GetClusterMetrics` count handling is correct.** I checked the generated `windows` 0.61.3 wrappers: the input count is taken from the slice length, so `count = 0` before `GetLineMetrics(Some(&mut line), &mut count)` is harmless, and the `E_NOT_SUFFICIENT_BUFFER` count query in `clusters()` is handled by trusting only the count. The bug the report says the Windows run caught is fixed correctly.
- **The GDI path is genuinely unchanged (independently verified).** `ku041-gdi.png` and `ku041-gdi-baseline.png` are byte-identical (same MD5, and `compare -metric AE` reports 0 of 630,000 pixels). The `gdi.rs` diff is the sink hook and moving the composition underline out of the run loop; painting order and DC restore are preserved.
- **The DWrite capture evidence is honest (independently verified with ImageMagick).** `compare -metric AE ku041-gdi.png ku041-dwrite.png` = 82,350 differing pixels, exactly the report's number; color counts are GDI 361 / DWrite 380, exactly as reported. The `render-dwrite.log` line matches the report.
- **Linux gates reproduced.** `cargo clippy --workspace --all-targets -- -D warnings`, the GNU `cargo check`/clippy, and `cargo fmt --all -- --check` are clean on this tree; only the load-dependent `kern-bench` variance test differed in the workspace test run.
- **Reported Windows-only results could not be re-driven here** (build/launch/capture/native test count). Their logs (`windows-build.log`, `windows-test-lib.log`, `probe-cluster-maps.log`, captures) are present and internally consistent with the claims I could check.

## Notes / not findings

- The bitmap render target is a full-window bitmap kept for the process (a few MB at 900x700, more at 4K), and every line does two full-width `BitBlt`s even when it has no runs. Wasteful, not wrong.
- `DwriteTextSink` re-creates one `IDWriteTextLayout` and one COM renderer per run per paint with no cache. No latency measurement was provided for the DWrite path; not a correctness issue.
- The `KERN_TEXT_BACKEND`/`KERN_RENDER_LOG` switches are documented only in `dwrite_com.rs`, not in the repo docs. Minor usability gap.

## Verdict

**pass-with-findings.** The unit delivers what it claims at the level it validated: DWrite shaping behind a tested conversion seam, a working painter on the real host, and a GDI fallback that is byte-identical to the pre-change build. No S1 issues, no memory-safety problems found, and the cluster-map handling is sound for the recorded LTR samples. F-AR-001 is the one I would fix before calling the DWrite path a quality upgrade rather than a sidegrade: code blocks and headings are the two places where the layout and the painter disagree by construction, on ordinary documents.
