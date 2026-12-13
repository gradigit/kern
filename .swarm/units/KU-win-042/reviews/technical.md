# KU-win-042 technical review - local image rendering

Status: **accept with follow-ups**. The delivered feature is correct on the main path:
the widget-size seam keeps every pre-existing layout byte-identical, a tall image reserves
its height through the summary and hit testing, the PNG pipeline is platform-neutral and
cached, and the Windows capture proves the image is painted. Four findings are worth
fixing before the unit is called closed: the decode budget does not bound the allocation
it claims to (F-TR-001), a column change re-decodes every image in the document
(F-TR-002), a Save As leaves layout and paint disagreeing (F-TR-003), and UNC paths
bypass the "network stays off" policy on Windows (F-TR-004).

## Scope and method

Read: `windows/crates/kern-shell/src/image.rs`, `tests/images.rs`, `src/{paint,gdi,win32,app,lib}.rs`,
`Cargo.toml`; `windows/crates/kern-layout/src/{metrics,layout,engine,lib}.rs`,
`tests/widget_size.rs`, `tests/common/mod.rs`; `windows/LIMITATIONS.md`;
`.swarm/units/KU-win-042/{brief,plan}.md` and `build/report.md`; the build evidence
(`gates/linux-*`, `gates/windows-*`, `pixel-analysis.txt`, `analyze_capture.py`,
`pic.png`, both captures).

Ran on Linux: `cargo test -p kern-layout --test widget_size` (7 passed),
`cargo test -p kern-shell --test images` (6 passed),
`cargo test -p kern-shell --lib image::` (13 passed),
`cargo test --workspace --no-fail-fast` (no failures),
`cargo clippy --workspace --all-targets -- -D warnings` (clean),
`cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` (clean),
`cargo check --workspace --target x86_64-pc-windows-gnu` (clean, only the documented
`windres` warning), `cargo fmt --all -- --check` (clean). I re-ran `analyze_capture.py` on
the two captures and reproduced `pixel-analysis.txt` exactly.

## Findings

### F-TR-001 - The decode limit does not bound the frame allocation (decompression-bomb guard is ineffective)

- Severity: **Medium** (a document can abort the process; higher if untrusted documents are opened).
  Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:39-41` ("The most bytes the PNG decoder may
  allocate for one image: a decompression bomb is an error, not an allocation"), `:460-464`
  (`fs::read` of the whole file), `:484-490` (`set_limits(png::Limits { bytes: MAX_DECODE_BYTES })`
  followed by `vec![0u8; reader.output_buffer_size()]`); `build/report.md:67-69` repeats the claim.
  The `png` 0.17.16 source (crates.io) reserves from that budget only for decoder-internal
  buffers - one unfiltered row (`decoder/mod.rs:364`) and chunk/metadata buffers
  (`decoder/stream.rs:965`, `:1107`, `:1142`, `:1194`) - while `read_info` only rejects
  row-length-times-height overflow (`decoder/mod.rs:205-218`).
- Expected: a PNG whose decoded frame exceeds the budget is rejected before the frame buffer
  is allocated.
- Actual: a tiny PNG declaring e.g. 20000x20000 RGBA passes `read_info` (the row is 80 KB,
  well under 128 MiB), and the shell then allocates a 1.6 GB buffer before the inflate fails;
  Rust aborts the process when that allocation fails. `fs::read` has no size cap either, so a
  multi-GB file is loaded whole. Even for accepted images the peak is about twice the frame
  (decoder buffer plus the `to_rgba` copy) plus the scaled output, so the "128 MiB" number is
  not a process-memory bound.
- Fix: after `read_info`, check `reader.info().size()` / `output_buffer_size()` against a hard
  budget tied to `MAX_IMAGE_DIMENSION` (e.g. reject a side over a small multiple of 4096 or an
  area over 64 MP) before allocating, or stream rows with `Reader::next_row` and downscale
  incrementally. Reject files whose metadata length exceeds a cap before `fs::read`.

### F-TR-002 - A column change re-decodes every image in the document, including unscaled ones

- Severity: **Medium** (resize latency on image-heavy documents). Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:179-186` (the column is unconditionally in
  `CacheKey`), `:300-342` (every `widget_size`/`widget_advance` call goes through `lookup`),
  `:500-517` (`scale` is `min(..., 1.0)`: images narrower than the column are not scaled);
  `windows/crates/kern-layout/src/layout.rs:667-716` and
  `windows/crates/kern-layout/src/engine.rs:1828-1844` (a width change re-wraps *every* block,
  and every widget atom calls `widget_size`); `windows/crates/kern-shell/src/app.rs:1773-1785`
  (the store column is set from the resize). `build/report.md:287-291` says "each visible image".
- Expected: a resize re-decodes only images whose effective scale changes (or none, if the
  capped original is kept and scaled at paint).
- Actual: on every settled resize, layout re-wraps the whole document and each image widget
  misses the cache because the column bits changed - even a 160 px image in a 720 px column
  that decodes to identical pixels. Layout is document-wide, not viewport-limited, so it is
  every image in the document, not every visible one.
- Fix: keep the decode cache keyed by `(path, mtime, len)` and store scaled variants per
  column (bounded), or retain the capped original and scale at paint. At minimum, use the
  effective scale (or no column) in the key when `scale == 1.0`.

### F-TR-003 - Save As (and on-disk image changes) leave layout and paint disagreeing

- Severity: **Medium** (user-visible wrong size/placeholder after a common action).
  Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/app.rs:1852-1864` (on a successful Save As the store's
  document directory is updated and only `Effect::Repaint` is queued; no layout command),
  `windows/crates/kern-shell/src/image.rs:710-717` (the store generation is in the fingerprint),
  `windows/crates/kern-layout/src/engine.rs:711-727` (`set_metrics` is a no-op when fingerprints
  match), `windows/crates/kern-shell/src/app.rs:4904-4918` (paint re-looks up the image and
  combines the fresh height with the layout's `segment.advance`).
- Expected: when the store starts resolving a destination differently, the geometry is
  re-measured before the next paint.
- Actual: after a Save As to another directory, paint resolves relative images against the new
  directory while line heights and advances still come from the old one. An image that no
  longer resolves reserves the old image width but paints `[image: alt]`; one that now resolves
  is stretched into the placeholder advance. A file edited on disk (mtime change) is decoded
  fresh at paint but never re-measured, so the same mismatch appears until an unrelated edit.
- Fix: after the directory update, force a re-measure - `self.state.set_metrics(
  self.state.metrics().clone())` works because the generation is in the fingerprint - and
  repaint. For on-disk changes, either document the staleness or add a metadata/generation
  check (or a watcher) that triggers the same re-measure.

### F-TR-004 - UNC paths bypass the "network stays off" policy on Windows

- Severity: **Medium** (security/policy: SMB contact and possible NTLM credential exposure).
  Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:8-11` ("Only local files are ever opened:
  there is no network path in this module"), `:395-403`, `:418-438` (a scheme is rejected, but an
  absolute path is returned as written at `:433-435`); `windows/LIMITATIONS.md:9-13` ("nothing is
  ever fetched").
- Expected: a destination naming a network resource is rejected, as the brief requires
  ("No remote images (network stays off)").
- Actual: on Windows `\\server\share\a.png` satisfies `Path::is_absolute()` and is handed to
  `std::fs::read`, which contacts the SMB server (and can authenticate with the user's
  credentials); a mapped network drive does the same. The scheme check only sees `scheme:` URLs.
- Fix: reject UNC and verbatim-UNC destinations (`\\`, `\\?\UNC`, and `//` on Windows) before
  the absolute-path branch, and add a unit test that pins the policy (the path is rejected
  before any read, so the test needs no network). If the behaviour is intentional, amend the
  policy text in `image.rs` and `LIMITATIONS.md` instead.

### F-TR-005 - Straight-alpha area averaging bleeds color from transparent pixels

- Severity: **Low** (visible fringing on transparent images; the captured fixture is opaque).
  Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:579-618` (every channel, alpha included,
  is averaged with equal weight), `:50-60` (the buffer is documented straight, not
  premultiplied).
- Expected: downscaling preserves the color of the visible content: a transparent pixel
  contributes alpha, not color.
- Actual: downscaling 2x1 `[opaque red, transparent green]` to 1x1 yields `(127,127,0,127)` -
  the invisible green darkens the red. Any transparent edge gets a colored halo, and the
  painted result (GDI composites straight RGBA over the background) shows it.
- Fix: average premultiplied RGB and alpha, then unpremultiply by the averaged alpha (zero
  when the alpha is zero), or weight each RGB sample by its own alpha.

### F-TR-006 - Missing images are probed on every lookup, and paint does two lookups per widget

- Severity: **Low**. Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:300-310` (resolve, then `cache_key`; a
  canonicalize/metadata failure returns before anything is inserted), `:358-371`, `:313-321`
  (only failures after a key exists are memoized, and a cached failure is re-reported as
  `Decode("cached failure")`); `windows/crates/kern-shell/src/app.rs:4904-4905`
  (`widget_size` and then `lookup` for the same widget). `build/report.md:75` says a failed
  decode is remembered.
- Expected: a failure is memoized like a success, and one widget is looked up once per paint.
- Actual: a missing file is canonicalized and stat'ed on every lookup; the paint path performs
  two lookups, so four filesystem probes per image per frame (`widget_size` + `lookup`, each
  doing `canonicalize` + `metadata`). A cached failure also loses its original kind.
- Fix: negative-cache the resolution error per `(destination, document dir)`, invalidated by a
  directory/generation change (or a short TTL); have `line_runs` reuse one lookup result (or
  let `ImageMetrics` expose it) instead of calling both hooks; keep the error kind in the
  cache entry.

### F-TR-007 - Every repaint re-composites the whole image to BGRX

- Severity: **Low** (acknowledged in the report, but a caret blink pays it). Confidence:
  **high**.
- Evidence: `windows/crates/kern-shell/src/gdi.rs:991-1009` (a full RGBA-to-BGRX blend loop per
  paint), called from `:714-716` for every image on every frame; `build/report.md:279-280`
  acknowledges it.
- Expected: the per-pixel conversion happens once per decoded image (or once per visible band).
- Actual: a repaint of a 4096x4096 image converts 16.7 million pixels even when the image is
  unchanged or only partly visible.
- Fix: cache the BGRX (or premultiplied BGRA) buffer with the decoded image, or use
  `AlphaBlend` with premultiplied pixels; convert only the rows intersecting the clip.

### F-TR-008 - The placeholder is measured in the regular style but shaped with the block base style

- Severity: **Low**. Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/image.rs:665-673` (the placeholder width is
  `base.run_advance(...)`, regular), `windows/crates/kern-shell/src/app.rs:4921-4927`
  (`shape: base` for the placeholder run), `windows/crates/kern-shell/src/dwrite_com.rs:778`
  (the DirectWrite layout is created from `run.shape`); the GDI widget font is always regular
  (`windows/crates/kern-shell/src/gdi.rs:71-83`).
- Expected: the painted width of the placeholder equals the advance reserved for it.
- Actual: in a heading (block base `BOLD`) the placeholder is shaped bold but was measured
  regular, so it is wider than its cell and can overlap the following run (there is no
  per-run clip). Even in regular style, `run_advance` (sum of char advances) and the shaped
  run (kerning) can differ slightly.
- Fix: paint the placeholder with `ShapeStyle::REGULAR` (what was measured), or pass the
  block base into the widget-size hook and measure `shape_styled(text, base).advance`; clip
  the placeholder run to its cell as a belt.

### F-TR-009 - `WidgetSize` is too thin for the math/Mermaid widgets it is meant to carry later

- Severity: **Low** (design adequacy, not a current bug). Confidence: **high**.
- Evidence: `windows/crates/kern-layout/src/metrics.rs:113-132` (only `width`/`height`),
  `:178-191` (no available width, no style, no baseline), `windows/crates/kern-layout/src/layout.rs:846-873`
  (one call, height from the tallest widget), `windows/crates/kern-shell/src/app.rs:4909-4915`
  (the image rect is top-aligned to the line; the text baseline is not involved).
- Expected for future math/Mermaid widgets: a way to size against the available width, a
  baseline/ascent for inline alignment, and a block-level route for diagrams.
- Actual: the hook returns one fixed size with no width input (a Mermaid diagram or wrapped
  display math cannot express `height = f(width)`), no baseline (inline math would sit at the
  line top instead of on the text baseline), and the widget model is one inline `U+FFFC`
  unit, which cannot represent a block diagram. `ImageMetrics` works around the width gap by
  reading the global store column, which couples a widget's size to state outside the hook.
- Fix: extend the contract with defaulted members - e.g. `widget_size(&WidgetKind, available: f32)`
  and a `baseline` in `WidgetSize` - and keep block-level widgets (Mermaid) on a separate
  block-decoration path; document the intended routing so the next widget kinds do not
  overload this hook.

### F-TR-010 - `LineBox::height` still documents itself as uniform

- Severity: **Low**. Confidence: **high**.
- Evidence: `windows/crates/kern-layout/src/layout.rs:37-38` ("Line height (uniform in M0)"),
  while `windows/crates/kern-layout/src/layout.rs:667-716` now produces per-line heights from
  `range_height`.
- Expected: the field documents that a line's height is `max(line_height, tallest widget)`.
- Actual: the doc says heights are uniform, which was true before this unit.
- Fix: update the doc comment (no code change).

### F-TR-011 - Inset/scroll image geometry, cache eviction and alpha scaling are untested

- Severity: **Low**. Confidence: **high**.
- Evidence: `windows/crates/kern-shell/tests/images.rs:102-127` checks the rect only at
  `line.x` with no centered inset and no scroll offset; `windows/crates/kern-shell/src/image.rs:923-930`
  checks scaled dimensions but no scaled pixel values; `:346-356` (eviction) has no test;
  `windows/crates/kern-layout/tests/widget_size.rs:219-285` never changes the column or
  metrics through `LayoutEngine`; no test covers a transparent PNG or the Save As path.
- Expected: the new geometry is pinned under an inset and a scrolled viewport, scaling has a
  known-value assertion, and the eviction/column-change paths are exercised.
- Actual: dimensions only, no inset/scroll, no eviction, no alpha case.
- Fix: add those tests - they are cheap and would catch regressions in F-TR-002, F-TR-003 and
  F-TR-005.

### F-TR-012 - App and metrics share an `ImageStore` by convention only

- Severity: **Low**. Confidence: **high**.
- Evidence: `windows/crates/kern-shell/src/app.rs:1031-1048` ("The store must be the one the
  layout metrics wraps"), `:758-765`; the correct wiring is in
  `windows/crates/kern-shell/src/win32.rs:823-846` and `windows/crates/kern-shell/tests/images.rs:77-86`.
- Expected: paint and layout cannot be wired to different stores (or different columns).
- Actual: `with_image_store` accepts any store. A caller can pass a different one, or the same
  one after changing its column without re-laying out, and the app silently paints pixels that
  do not match the reserved cells. `App::from_text` with `ImageMetrics` but no store reserves
  the image height and then paints `U+FFFC`.
- Fix: derive the paint store from `state.metrics()` (e.g. a small trait implemented by
  `ImageMetrics`) instead of a separate field, or add a debug assertion/constructor that
  enforces identity and the column contract.

## Strengths

- **The widget-size seam is minimal and backward compatible.** The default is exactly the old
  model (`widget_advance` x one line), so every existing backend and golden is unchanged; the
  full workspace suite still passes. Sanitization lives once in layout
  (`windows/crates/kern-layout/src/layout.rs:846-873`), and layout is the only consumer of the
  width - `widget_advance` is no longer read by layout.
- **The tall-widget design is well reasoned.** Reserving one taller line instead of N-1 extra
  lines keeps the widget's source/display ranges, caret stops and x geometry identical to a
  normal line; the report's deviation note explains why extra lines would break
  `caret_line_among`, and the behaviour is tested for block growth, later-line shift, summary
  agreement, hit testing inside the band and caret height.
- **The delegation is complete.** `ImageMetrics` forwards all thirteen `TextMetrics` hooks plus
  `ConfigMetrics::with_config`; `with_config` keeps the store (pixels are settings-independent)
  and the fingerprint folds the store generation and column so a column change can never
  compare equal.
- **The image pipeline is platform-neutral, pure Rust, and honest about policy.** Path
  resolution is documented and unit-tested (relative/absolute/`..`/schemes/empty), decode is
  outside the `RefCell` borrow, the cache key includes file identity, failures after the key
  are memoized, and stats make the cache observable from tests.
- **Paint reuses the layout's own geometry.** `line_runs` walks the same `LineStops` as hit
  testing, so the image rect cannot drift from the caret/selection geometry by construction;
  the `U+FFFC` fallback keeps pre-image behaviour when no store is wired.
- **The GDI details are right.** Top-down BGRX with a negative `biHeight`, the fourth byte
  zeroed, a correctly rounded straight-alpha blend over the background that was actually
  filled, and a saved/restored clip around the widget rect. The capture confirms the blit is
  1:1.
- **The evidence is credible and reproducible.** I re-ran `analyze_capture.py` and got the same
  numbers: the 40x40 green square and the 160x100 blue frame exist only in the image capture,
  and the missing-image capture has zero green/blue. `pic.png` is 160x100 opaque RGBA, so the
  alpha composite was not exercised - which the report says.
- **The report is candid.** Most real gaps (per-frame BGRX, filesystem probes, 32-entry byte
  budget, column-scaled cache) are listed as open questions; the ones I found that it does not
  list are the decode-budget mismatch and the document-wide re-decode.

## Verification notes

- Targeted tests: `widget_size` 7/7, `images` 6/6, `image::tests` 13/13.
- `cargo test --workspace --no-fail-fast`: completed with no failure lines. The unit's gate log
  records 1245 passed, 0 failed, 4 ignored, consistent with the tree I ran.
- Clippy (host and GNU), `cargo check` for `x86_64-pc-windows-gnu` and `cargo fmt --check`: all
  exit 0 (only the documented `windres` warning).
- Capture analysis reproduced exactly (`magenta 12978 / green 1600 / blue 1524` in the image
  capture; `102 / 0 / 0` in the missing-image capture).
- Working-tree scope: source changes are all inside `windows/...`; `.swarm/program.md` also
  shows a two-line unit-row change, which reads as orchestrator bookkeeping rather than a build
  change. Untracked `windows/.swarm/scratch/` is pre-existing reviewer scratch, not this unit's
  deliverable.

## Verdict

**Accept with follow-ups.** The widget-size contract, the height/summary/hit-test integration,
the cache and paint plan, and the Windows pixel evidence are sound; the ACs are met. Fix
F-TR-001 (check the frame size before allocating), F-TR-003 (re-measure after the store's
directory changes) and F-TR-004 (UNC policy) before treating the unit as closed; F-TR-002 is the
next performance item, and the rest are small cleanups.
