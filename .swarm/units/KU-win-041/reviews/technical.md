# KU-win-041 technical review - DirectWrite text rendering

Status: **accept with follow-ups**. No correctness defect was found in the delivered
metrics, cluster-mapping or fallback paths; the painter and the COM test coverage
have two worth-fixing gaps (F-TR-001, F-TR-003), the rest are minor.

## Scope and method

Read: `windows/crates/kern-shell/src/{dwrite,dwrite_com,text_backend,gdi,win32,lib}.rs`,
`windows/crates/kern-shell/Cargo.toml`, `windows/Cargo.toml`, `windows/Cargo.lock`,
`windows/crates/kern-layout/src/{metrics,utf16,layout,stops}.rs`,
`windows/crates/kern-shell/tests/golden/paint_plan_shaped.golden`,
`.swarm/units/KU-win-041/{brief,plan}.md` and `build/report.md`, and the build evidence.

Ran on Linux: `cargo test -p kern-shell --lib` (135 passed), `cargo clippy -p kern-shell
--all-targets -- -D warnings`, `cargo clippy -p kern-shell --all-targets --target
x86_64-pc-windows-gnu -- -D warnings`, `cargo check -p kern-shell --target
x86_64-pc-windows-gnu`, `cargo fmt --all -- --check` - all clean. Independently decoded
the capture PNGs to re-derive the report's pixel numbers (see Verification notes).

## Findings

### F-TR-001 - Tab-bearing paint runs are shaped as one layout, so text after a tab moves

- Severity: **Medium** - Confidence: **high** (that runs contain tabs and are drawn whole);
  the exact displacement depends on DirectWrite's default tab stop, not measured here.
- Evidence: `windows/crates/kern-shell/src/app.rs:4801-4816` (`push_text` merges adjacent
  same-style segments, tabs included), `windows/crates/kern-shell/tests/golden/paint_plan_shaped.golden:22`
  (`run x=0 width=64 style=text text="\t tab"`), `windows/crates/kern-layout/src/layout.rs:958-967`
  ("Tabs stay single atoms measured at the pen position"), `windows/crates/kern-shell/src/dwrite_com.rs:706`
  and `:724` (one `IDWriteTextLayout` per run, `Draw` at `run.x`).
- Expected: the pen position after a tab is the one layout measured: `TextMetrics::tab_advance`
  from the visual line origin (phase 0 at the line's left edge), and each paint run starts at
  its measured `run.x`.
- Actual: the paint plan can hand the sink a run like `"abc\tdef"`. DirectWrite computes the
  tab stop inside that layout, i.e. relative to the run's origin `run.x = line.x + segment.x`,
  while layout measured the tab from the line origin. Unless the run origin happens to be on
  the same tab-stop phase, glyphs after the tab are displaced inside the run, and the
  caret/selection (which use the measured stops) no longer line up with them. The GDI painter
  shares the problem (TextOutW does not expand tabs), so this is pre-existing, but the DWrite
  switch is exactly where it becomes fixable and the report does not list it.
- Fix: split paint runs at tab boundaries (`line_runs`/`push_text` should start a new run after
  a tab, keeping `segment.x` as its x) and skip drawing all-tab runs in the sink. Add a paint-plan
  regression with a tab in the middle of a line (the existing shaped golden has one, but nothing
  checks that a tab never shares a run with following text).

### F-TR-002 - Pixel snapping is enabled although the comment says it must not be

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:821-829`.
- Expected (per the comment): subpixel glyph positions, i.e. snapping disabled - `Ok(true.into())`.
- Actual: `Ok(false.into())` means snapping is *not* disabled. With the identity transform
  (`:831-848`) and `pixels_per_dip = 1.0` (`:850-855`), DirectWrite may round glyph origins to
  whole pixels, moving painted text up to 0.5 px away from the float caret/selection geometry.
- Fix: return `true` (or justify snapping in the comment and drop the claim that positions stay
  subpixel). Either way the comment and the value must agree.

### F-TR-003 - No automated Windows test covers the DirectWrite metrics

- Severity: **Medium** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:929-1030` - the only Windows-only
  tests are `paint_styles_map_to_shaping_axes`, `the_gdi_backend_line_names_the_path`, and the
  `#[ignore]`d `record_cluster_maps`; `build/report.md:198-207` reports 134 passed / 1 ignored.
- Expected: at least one test that (per test thread `CoInitializeEx`) creates
  `DirectWriteMetrics::new(96, 16)` and asserts real shaping: `shape("e\u{301}x")` is one
  2-unit cluster plus `x`, `advance('W') > 0`, `line_height() > ascent() > 0`, and a bold run
  differs from the regular one.
- Actual: the COM path is only covered by the manual probe and the E2E capture. The
  `E_NOT_SUFFICIENT_BUFFER` bug documented at `build/report.md:209-215` would still pass
  `cargo test`: the per-char fallback is a valid run, so only a cluster-grouping assertion
  catches it.
- Fix: add `#[cfg(windows)]` tests as above; they are independent of the recorded fixture table
  and of the GUI.

### F-TR-004 - Baseline correction uses the format's "Mg" ascent, not the run layout's baseline

- Severity: **Low** - Confidence: **medium**.
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:219-233` (`ascent_for` from a "Mg"
  sample), `:299-330` (`vertical_metrics`), `:712-713` (`origin_y = baseline_top(...)`), `:724`.
- Expected: every glyph run's baseline lands on `line.y + line.baseline`.
- Actual: `Draw` places the layout at `origin_y`, and the renderer receives
  `origin_y + layout_baseline`. The code assumes `layout_baseline == ascent_for(style)`, true
  only while the run uses the format's font. A run containing fallback glyphs (emoji, CJK) can
  have a taller layout baseline, shifting the whole run - ASCII included - below the line's
  baseline and out of step with the caret.
- Fix: read the run layout's own `GetLineMetrics` baseline and use
  `origin_y = line.y + line.baseline - layout_baseline` (the layout already exists in
  `draw_run`).

### F-TR-005 - Two `windows` crate features are unused

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/Cargo.toml:36-43`. The only `windows` imports are
  `Win32::System::Com`, `Win32::Graphics::DirectWrite`, `Win32::Graphics::Gdi`,
  `Win32::Foundation::COLORREF` and `windows::core`; `MessageBoxW` comes from `windows-sys`
  (`windows/crates/kern-shell/src/win32.rs:52`). `Win32_Globalization` and
  `Win32_UI_WindowsAndMessaging` are referenced nowhere.
- Expected: minimal feature set.
- Actual: six features declared, four used (the `windows` crate's feature dependencies do not
  pull these two in).
- Fix: drop `Win32_Globalization` and `Win32_UI_WindowsAndMessaging`; keep Foundation,
  Graphics_DirectWrite, Graphics_Gdi, System_Com. (The `windows-core` direct dependency is
  genuinely required by `#[implement]`'s `::windows_core` paths and is correctly documented.)

### F-TR-006 - `DirectWriteMetrics::advance_styled` silently returns 0.0 on failure

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:400-407`, with
  `:196-205` (`try_advance`) and `:207-217` (`shape_fallback`).
- Expected: a failed measurement is either reported or degraded to another backend.
- Actual: `unwrap_or(0.0)`. It is safe only because `FallbackMetrics` (`:485-493`) wraps it and
  substitutes GDI; `DirectWriteMetrics` is public and a direct user gets zero-width text.
- Fix: document the contract on the type ("a failed COM shape measures zero; use
  `FallbackMetrics`"), or keep the type internal to the fallback wrapper.

### F-TR-007 - A truncated cluster map is accepted as a valid run

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/dwrite.rs:51-67` (doc: "Returns `Err` when the map
  does not tile `text`"), `windows/crates/kern-layout/src/utf16.rs:336-353` (tiling checks only
  that the first offset is 0), `:392` (`end_byte` defaults to `text.len()`).
- Expected: a map whose lengths sum to fewer UTF-16 units than the text is rejected - a real
  DirectWrite map always covers the whole run.
- Actual: the last cluster is stretched to the end of the text and carries only its recorded
  advance, e.g. `[(1, 8.0)]` for `"ab"` converts to one `0..2` cluster of 8.0 and passes
  `is_valid_for`.
- Fix: in `shaped_run_from_clusters`, sum the lengths and require
  `sum == text.encode_utf16().count()` before calling the converter (the converter's
  single-cluster case stays intact because a real whole-text cluster has the whole length).

### F-TR-008 - The render log reports the metrics path but not the painting path

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/dwrite_com.rs:588-611` and `:618-632`;
  `gdi_interop`/`rendering_params` are optional (`:81-97`) and both disable DirectWrite painting
  (`:643-672`, `:709-711`), while `FallbackMetrics::path` only reflects `dwrite.is_some()`.
- Expected: the line distinguishes metrics from painting, since the report claims per-line
  painting fallback.
- Actual: with no GDI interop or no rendering params the log still says
  `text-backend=directwrite` although every line's text is drawn by GDI.
- Fix: append `paint=directwrite|gdi` derived from `gdi_interop.is_some() && rendering_params.is_some()`.

### F-TR-009 - `text_target`'s doc claims it is dropped on fallback, but it is not

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/win32.rs:93-95` versus `win32.rs:760-785`
  (`paint_frame` never clears `host.text_target` when `dwrite` is `None`).
- Expected: either the target is dropped when the backend falls back, or the comment says it is
  only recreated on resize.
- Actual: the target is retained (harmlessly) across a fallback.
- Fix: clear it in the `None` arm, or correct the comment.

### F-TR-010 - The injected-failure test exercises only a trivial closure

- Severity: **Low** - Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/text_backend.rs:98-107` (`attempt(|| None)`).
- Expected: a failure at one of the real creation steps (factory, format, line metrics) maps to
  `Attempt::Fallback`.
- Actual: the test would pass even if `DirectWriteMetrics::new` swallowed errors and returned a
  broken object; only the some/none plumbing is covered.
- Fix: add a small seam (e.g. `DirectWriteMetrics::new_with(creator)` or an `init` step enum) and
  test each failure step, or test `FallbackMetrics::path()` with an injected `None` backend on
  Windows.

## Strengths

- **Genuine pure/COM split.** `dwrite.rs` has no COM, no `cfg`, no I/O: it is data in, `ShapedRun`
  out (`windows/crates/kern-shell/src/dwrite.rs:1-67`), and its tests replay recorded Windows
  maps on every host (`:69-257`). The COM half is not "thin" (about 700 lines plus tests), but it
  is cohesive, documented and correctly `cfg(windows)`-gated; `text_backend.rs` is the small
  policy type the plan asked for.
- **One mapping implementation.** The adapter feeds `clusters_from_utf16` instead of
  re-implementing UTF-16 to UTF-8; surrogate pairs, equal-offset merging, monotonicity and
  advance validation stay in kern-layout (`utf16.rs`), and the recorded probe output matches the
  fixture table entry for entry (`build/probe-cluster-maps.log`).
- **The `E_NOT_SUFFICIENT_BUFFER` quirk is handled correctly and honestly.** The count query
  ignores only the HRESULT and trusts the count (`dwrite_com.rs:162-185`), and the report says
  what went wrong and why the fix matters (`build/report.md:209-215`).
- **Layered fallback without partial frames.** Whole-backend fallback at startup, per-line
  painting fallback through `LineTextSink`, and no band is copied back when any run fails
  (`dwrite_com.rs:790-806`); the GDI baseline capture is byte-identical to the pre-change build.
- **Good painter design.** Copying the line band in first lets ClearType blend against the real
  background (selection included); run x comes from the measured stops; the GDI painter keeps
  fills, highlights, composition underline and caret; per-style ascent keeps mixed faces on the
  line baseline (`dwrite_com.rs:695-725`, `754-809`).
- **Conservative failure handling.** `gdi_interop` and rendering params are optional, no
  `unwrap`/`panic!` exists outside tests, and degenerate line metrics are guarded
  (`dwrite_com.rs:299-330`).
- **Fingerprint plumbing is complete.** DPI, logical and pixel size, line height, ascent, GDI
  font identity, path and tab width all fold into the value, and `CachingMetrics` forwards it
  (`metrics.rs:962-966`).
- **Unusually strong evidence.** The capture numbers reproduce exactly; the native test log and
  gate logs exist; the limitations section is honest (bidi, break opportunities, block base
  style, cross-run kerning, widget placeholders, DPI/IME not exercised).

## Verification notes

- `cargo test -p kern-shell --lib`: **135 passed** on Linux (the Windows log's 134 passed + 1
  ignored is the same set: the recorder is not compiled on Linux).
- `cargo clippy -p kern-shell --all-targets -- -D warnings`, the same for
  `--target x86_64-pc-windows-gnu`, `cargo check -p kern-shell --target x86_64-pc-windows-gnu`
  and `cargo fmt --all -- --check`: all exit 0 (only the documented `windres` warning).
- Workspace test log: summed 78 result lines = **1215 passed, 0 failed**, matching the report.
- Capture evidence independently decoded: GDI capture is MD5-identical to the pre-change
  baseline (`2ae58c04...`), the GDI-vs-DirectWrite diff is **82,350 of 630,000 pixels (13.07%)**
  over **593 rows**, distinct colors **380** (DirectWrite) vs **361** (GDI), background
  **81.0%** - every number matches `build/report.md`.
- The selection-vs-text check is method-sensitive: counting the caret as text yields rows with
  `selection_right - text_right = -1` (the caret pixel sits one pixel right of the rounded
  selection band). That is a caret/rounding artifact, not text overrunning the metrics, so the
  report's conclusion holds - but the stated exact minimum of 0 depends on excluding the caret.

## Verdict

Accept with follow-ups. The DirectWrite metrics, the UTF-16 cluster contract and the
fallback policy are correct and well tested on Linux; the painter is sound in structure and
the Windows evidence is credible and reproducible. Worth doing next: F-TR-001 (split runs at
tabs before drawing) and F-TR-003 (a native COM metrics test). F-TR-002/004/005/006/007/008/009/010
are small cleanups.
