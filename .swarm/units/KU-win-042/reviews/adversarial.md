# KU-win-042 adversarial review - local image rendering

- **Unit:** KU-win-042 (local image rendering: path policy, PNG decode, scaling, cache, widget height, paint)
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-13
- **Scope reviewed:** `windows/crates/kern-shell/src/{image,paint,gdi,win32,app}.rs`,
  `windows/crates/kern-layout/src/{metrics,layout,engine,stops}.rs`, `tests/images.rs`,
  `tests/widget_size.rs`, `.swarm/units/KU-win-042/build/report.md`
- **Method:** source audit plus a read-only probe project at
  `.swarm/scratch/KU-win-042/probe-ar/` (no repo source modified). Severities: **S1** blocks
  release, **S2** crash/hang/unbounded resource, **S3** wrong behavior or serious performance,
  **S4** minor / edge-case polish.

## Summary

| id | severity | confidence | title |
|---|---|---|---|
| F-AR-001 | S2 | high | Whole file is read into memory before any size check |
| F-AR-002 | S2 | high | No regular-file check: FIFO/device/pipe blocks or reads forever |
| F-AR-003 | S2 | high | Decode byte budget excludes the caller's output buffer (40 GB from a tiny PNG) |
| F-AR-004 | S3 | high | Layout and paint disagree after the image file changes (or Save As) |
| F-AR-005 | S3 | high | Cache of 32 entries thrash-decodes every image when a document has more |
| F-AR-006 | S3 | medium | UNC paths are treated as local but are network I/O on Windows |
| F-AR-007 | S4 | high | Failure and pixels memoized by mtime+len: a fixed file stays broken |
| F-AR-008 | S4 | high | Multi-letter colon prefix is rejected as a scheme: legal POSIX names unreachable |
| F-AR-009 | S4 | high | Percent-encoded destinations are not decoded |
| F-AR-010 | S4 | high (std semantics) | `C:foo.png` is drive-relative on Windows and escapes the document directory |
| F-AR-011 | S4 | high | Cache is bounded by entry count only (up to ~2 GiB of RGBA) |

No S1 was found: no panic, no out-of-bounds, no `RefCell` double borrow, and normal documents
render correctly. The S2s are all "a document (or a file it names) can hang or exhaust the
editor", not data corruption.

---

## F-AR-001 - Whole file is read into memory before any size check

- **Severity:** S2 · **Confidence:** high
- **Evidence:** `image.rs:460-464` (`decode_file` -> `std::fs::read(path)`), while
  `MAX_DECODE_BYTES` is only applied inside the PNG decoder (`image.rs:484-486`). The
  metadata length obtained in `cache_key` (`image.rs:360-371`) is used for the cache key
  only, never as a read bound.
- **Repro:** probe `probe_unbounded_read` (`.swarm/scratch/KU-win-042/probe-ar/`):
  a sparse 268,435,456-byte non-PNG file named `big-not-a-png.png` is looked up; the
  recording allocator reports **largest allocation = 268,435,456 bytes** and the lookup
  takes ~280 ms, then returns `UnsupportedFormat`. Nothing caps the read at
  `MAX_DECODE_BYTES` (128 MiB); a 20 GB file allocates 20 GB.
- **Expected:** a file larger than the decode budget is rejected (or streamed) before it
  is resident.
- **Actual:** the whole file is resident first; the signature check happens after.
- **Fix:** stat the file, reject `len > MAX_DECODE_BYTES` (a PNG that cannot decode
  within the budget cannot use more), and read at most `MAX_DECODE_BYTES + 1` bytes
  (`Read::take`) so pseudo-files that lie about their length (procfs files report 0) are
  bounded too.

## F-AR-002 - No regular-file check: FIFO/device/pipe blocks or reads forever

- **Severity:** S2 · **Confidence:** high
- **Evidence:** `image.rs:460-464` opens any canonicalizable path; `cache_key` only calls
  `canonicalize` + `metadata`. Nothing checks `metadata.file_type().is_file()`.
- **Repro:** a FIFO at `.swarm/scratch/KU-win-042/fifo.png`; run
  `timeout 5 env CARGO_TARGET_DIR=../probe2/target cargo run --offline -q -- --fifo ../fifo.png`
  from `probe-ar/` -> prints "opening FIFO ..." and **times out (exit 124)**: `fs::read`
  blocks in `open(2)` on the UI thread (layout calls `widget_size` -> `lookup`).
  The same class: `/dev/zero` (character device, length 0, never EOF -> unbounded read) and,
  on Windows, `\\.\pipe\...` / device paths, which the path policy accepts as absolute.
- **Expected:** non-regular files are rejected (or opened non-blocking) and can never
  hang or exhaust the editor.
- **Actual:** a Markdown file naming such a path freezes the app on open.
- **Fix:** require `metadata.is_file()` (symlinks already resolved by canonicalize) and
  combine with F-AR-001's bounded read. On Windows also reject `\\.\` device namespaces
  in the path policy.

## F-AR-003 - Decode byte budget excludes the caller's output buffer

- **Severity:** S2 · **Confidence:** high
- **Evidence:** `image.rs:490` allocates `vec![0u8; reader.output_buffer_size()]` *before*
  `next_frame`. The `png` byte budget (`Limits::bytes`, charged via
  `ReadDecoder::reserve_bytes`, png-0.17.16 `src/decoder/mod.rs:355-367`) covers the
  decoder's internal row/zlib buffers, not this caller buffer; `read_info` only checks
  `rowlen.checked_mul(height)` for `usize` overflow (`mod.rs:208-218`).
- **Repro:** probe `probe_decode_bomb`:
  - an IHDR-only PNG of **100000x100000** is accepted by `read_info` and reports
    `output_buffer_size = 40,000,000,000` bytes;
  - `decode_png` on an IHDR-only **8192x8192** PNG records a **268,435,456-byte**
    allocation while `MAX_DECODE_BYTES = 134,217,728`, then fails in the decoder.
  A tiny crafted file therefore drives `vec![0u8; 40GB]`; if the allocation fails the
  process aborts (`handle_alloc_error`), and even when it succeeds it is a 40 GB
  reservation from a few hundred input bytes.
- **Expected:** the documented "a decompression bomb is an error, not an allocation"
  holds for the app's buffers too.
- **Actual:** the largest buffer is allocated outside the budget.
- **Fix:** after `read_info`, reject `output_buffer_size() > MAX_DECODE_BYTES` (and
  `info.width/height > MAX_IMAGE_DIMENSION`) before allocating; additionally bound the
  `to_rgba` expansion (a 128 MiB grayscale frame becomes 512 MiB of RGBA) or convert into
  a pre-sized buffer.

## F-AR-004 - Layout and paint disagree after the image file changes (or Save As)

- **Severity:** S3 · **Confidence:** high
- **Evidence:** layout reserves the height measured at sync time
  (`layout.rs:850-873`, `engine.rs` slots), but `line_runs` re-measures for paint
  (`app.rs:4904`) and takes the fresh `size.height` for the rect while `segment.advance`
  and `LinePaint.height` stay from the old layout. The store generation changes only on
  document-dir/column changes (`image.rs:246-272`), not when a file's mtime/len changes,
  and `Event::Saved`'s Save As path changes the directory without re-syncing
  (`app.rs:1855-1864`).
- **Repro:** probe `probe_stale_layout`: a `4x4` PNG paints as
  `line.height=20 image.rect=(0,20,4,4)`. Replace the file with `4x100` (new mtime/len, no
  re-layout) -> `line.height=20 image.rect=(0,20,4,100)`; the next line is at `y=40`, so
  the image covers it and is stretched horizontally to the stale 4 px width.
- **Expected:** the painted cell is exactly the rectangle the layout reserved, and either
  the pixels refresh with the layout or stay the old ones.
- **Actual:** new pixels, old cell: overlap, wrong hit band, aspect distortion until the
  next edit.
- **Fix:** paint from the layout-measured size (single source; if the per-widget height is
  not available through stops, expose it) and clamp to the line box; optionally let the
  store bump `generation` when a cached file identity changes and have the app request a
  re-metrics sync after paint.

## F-AR-005 - 32-entry FIFO cache thrash-decodes every image of a larger document

- **Severity:** S3 · **Confidence:** high
- **Evidence:** `MAX_CACHE_ENTRIES = 32` with FIFO eviction (`image.rs:45,191-204,345-356`);
  layout measures **every** image in the document on a full re-wrap (width/metrics change
  re-wraps all blocks, `engine.rs`), and a hit does not refresh insertion order.
- **Repro:** probe `probe_cache_thrash`: a 40-image document, first full layout ->
  `decodes: 40, hits: 0`; a second **identical** layout -> `decodes: 80, hits: 0`. For
  >32 images the sequential scan evicts exactly the entries it is about to request, so
  the hit rate is zero and every resize re-decodes all images (up to 4096² each).
- **Expected:** a re-layout of unchanged images is served from the cache.
- **Actual:** every full re-wrap re-decodes the whole document's images.
- **Fix:** size the cache for the document or make it a byte-budgeted LRU, and/or pin
  entries for the duration of one layout pass. (Note this also matters at open: all
  images decode eagerly.)

## F-AR-006 - UNC paths are "local" to the policy but are network I/O on Windows

- **Severity:** S3 · **Confidence:** medium (Windows semantics; not reproducible on this Linux host)
- **Evidence:** `resolve_image_path` (`image.rs:418-438`) accepts anything
  `Path::is_absolute()`; on Windows `\\server\share\a.png` is absolute (UNC prefix), so
  `canonicalize`/`metadata`/`read` contact the SMB server. The module doc claims "Only
  local files are ever opened: there is no network path in this module."
- **Repro:** on Windows, `![x](\\live\\share\\a.png)` (a share that does not answer):
  `canonicalize` blocks the UI thread for the network timeout (unverified on this host).
- **Expected:** no network access, as documented.
- **Actual:** a document can trigger SMB/network I/O and a long UI stall.
- **Fix:** reject paths with a UNC/`VerbatimUNC` prefix (and `\\.\` device paths) in the
  policy, alongside the scheme rejection.

## F-AR-007 - Failure and pixels memoized by mtime+len: a fixed file stays broken

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `CacheKey { path, modified, len, column }` (`image.rs:179-186`) and the
  failure memo (`image.rs:311-321`). Nothing else invalidates an entry.
- **Repro:** probe `probe_failure_staleness`: write a broken file, look it up
  (`UnsupportedFormat`), replace it with a valid PNG of the **same length**, restore the
  original mtime -> lookup still returns `image=false, error=Decode("cached failure")`.
  Touch the mtime -> the same lookup decodes correctly. The same key limitation means
  same-size/same-mtime content replacements show stale pixels (FAT timestamps are 2 s
  granular; build tools and restores preserve timestamps).
- **Expected:** a repaired image shows on the next lookup, or the staleness is bounded.
- **Actual:** indefinitely broken until mtime or length changes.
- **Fix:** include a cheap content identity (ctime/inode on POSIX, file index on Windows,
  or a small hash of the first/last bytes) in the key, or cap failure memo lifetime.

## F-AR-008 - Multi-letter colon prefix rejected as a scheme

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `url_scheme` (`image.rs:378-393`) rejects any `scheme:` whose prefix is
  longer than one ASCII letter.
- **Repro:** probe `probe_path_policy`: a real file `notes:v2.png` in the document
  directory (legal on POSIX) -> `Err(RemoteScheme("notes"))` and the placeholder,
  while the equally legal `a:b.png` resolves (single letter treated as a drive) and
  decodes. `file.png:stream` also lands in `RemoteScheme("file.png")`.
- **Expected:** local filenames with colons are readable on POSIX (as the `a:b.png` case
  shows is intended).
- **Actual:** depends on the first component's length.
- **Fix:** only reject schemes that could fetch content (a denylist, or require `//` for
  unknown schemes), or try the local path first and report the scheme only when the path
  does not exist.

## F-AR-009 - Percent-encoded destinations are not decoded

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `resolve_image_path` treats the Markdown destination as a literal path
  (`image.rs:422-437`); CommonMark destinations are URI references, so `%20` is the
  standard spelling of a space.
- **Repro:** probe: `"my%20file.png"` resolves to `<dir>/my%20file.png` (no such file),
  never to `my file.png`.
- **Expected:** `![x](my%20file.png)` opens `my file.png`.
- **Actual:** placeholder.
- **Fix:** percent-decode the local path (after the scheme check, only for non-absolute
  destinations), or document the literal-path policy in LIMITATIONS.md.

## F-AR-010 - `C:foo.png` is drive-relative and escapes the document directory on Windows

- **Severity:** S4 · **Confidence:** high (std `Path::push` semantics), Windows-only
- **Evidence:** `is_windows_drive_path` requires a following slash (`image.rs:395-403`), so
  `C:foo.png` falls to `dir.join(path)` (`image.rs:436-437`); on Windows `Path::push`
  documents that a path with a prefix but no root **replaces** the receiver.
- **Repro:** on Windows, `resolve_image_path(Some("D:\\docs"), "C:foo.png")` returns
  `C:foo.png` (resolved against the process cwd on drive C), not `D:\docs\C:foo.png`.
- **Expected:** stays relative to the document, or is rejected.
- **Actual:** silently reads from an unrelated directory.
- **Fix:** treat any `X:` prefix (with or without a slash) explicitly: drive-absolute is
  used as written, drive-relative is rejected or anchored deliberately.

## F-AR-011 - Cache bounded by entry count only

- **Severity:** S4 · **Confidence:** high
- **Evidence:** `MAX_CACHE_ENTRIES = 32` (`image.rs:45`); one entry can be a 4096x4096
  RGBA bitmap = 64 MiB (`MAX_IMAGE_DIMENSION`), so the cache alone can hold ~2 GiB, plus
  paint-held `Rc`s. The build report already lists this as open work.
- **Repro:** decode 32 distinct 4096x4096 images (or reason from the constants:
  32 * 4096 * 4096 * 4 bytes = 2,147,483,648).
- **Expected:** a byte budget proportional to a document.
- **Actual:** worst case 2 GiB before eviction.
- **Fix:** evict by retained bytes (and account the scaled size, which is what is kept).

---

## What held up

- **Normal rendering path is correct.** A local PNG paints into its cell with the exact
  rect/source/alt and no `U+FFFC` run; missing files paint `[image: alt]` at their own
  measured width; a 2x60 image reserves 60 px and shifts the next line; layout and paint
  share one decode (`tests/images.rs`, re-checked by reading `line_runs`).
- **Widget height in layout.** `range_height` grows only the lines that hold the widget,
  sanitizes non-finite/negative hook values (`layout.rs:846-873`), and the block/summary
  bookkeeping follows the same f64 prefix model as text (randomized incremental-vs-full
  comparison passes). Two widgets on one line: `line.height=100` with cells
  `[(0,4,100),(12,4,4)]` - tallest wins and cells do not overlap (probe).
- **Hit testing and caret.** A click inside the tall band maps to the widget line and the
  caret is as tall as the line (`widget_size.rs`); the randomized test keeps offsets
  in-document for random points.
- **`..` policy.** It is genuinely unbounded (no sandbox), but it is documented, read-only,
  and no content can leave the machine: a non-PNG decodes to a placeholder and the only
  text shown is the document's own path. Schemes (`http`, `https`, `data`, `file`, `ftp`,
  `javascript`-style multi-letter) are rejected before any filesystem access; NUL and empty
  destinations are handled.
- **Decode robustness.** Signature check, zero-size check, `to_rgba` length checks and
  `scale_rgba`'s integer bounds are all safe: I found no panic path in the decode/scale
  code, and malformed/truncated PNGs return `Decode` errors (probe and unit tests).
- **Scale math.** Never upscales, caps both axes at 4096, preserves aspect via one scale
  factor, and the area-average loops are bounded by source dimensions (no divide by zero:
  `dst >= 1`, `count.max(1)`).
- **GDI paint.** Top-down BGRX DIB matches `StretchDIBits` (`BI_RGB` ignores alpha, so the
  explicit composite is the right call), the destination is clipped with
  `SaveDC`/`IntersectClipRect`/`RestoreDC`, degenerate rects return early, and `biSizeImage`
  cannot overflow given the 4096 cap. The build report's Windows capture covers the opaque
  case only - alpha-heavy and very large images stay unexercised, as the report itself
  states.
- **Store hygiene.** Decode runs outside the `RefCell` borrow; no re-entrancy or panic-on-
  double-borrow path exists; `Rc<DecodedImage>` sharing between layout and paint is sound.

## Verdict

**pass-with-findings** - the feature works for well-formed documents and the layout/paint
plumbing is solid, but the input boundary is not hardened: any file a document names is fully read (F-AR-001),
non-regular files can hang the editor (F-AR-002), and a tiny crafted PNG drives a 40 GB allocation (F-AR-003).
Those three should be fixed before calling the decode pipeline "safe against malformed input";
F-AR-004/F-AR-005 are the next most user-visible.
