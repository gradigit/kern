# Kern for Windows - v1 limitations

This is the honest scope of the Windows build. Items are marked as either a
**documented limitation** (accepted for v1) or **open work** (planned, not done).
The app never claims more than this file says.

## Rendering
- **Images: local PNGs render; the rest is a documented limitation.**
  `![alt](path)` resolves relative to the document's directory (absolute
  paths and `..` are allowed; URL schemes and UNC/device paths such as
  `\\server\share` are rejected, so nothing is ever fetched over the
  network), decodes PNG with a pure-Rust decoder, reserves the image's height
  in layout, paints it through GDI and caches the decoded bitmap by file
  identity. JPEG/GIF/WebP/SVG and remote images show the `[image: alt]`
  placeholder. Images are scaled down to the readable column, never up, and
  capped at 4096 px per side; only regular files up to 64 MiB are read.
  A file replaced in place while keeping its modification time, length and
  (on Windows) creation time can stay cached until it changes again.
- **Math: an approximation, not a TeX engine.** Inline and block math render as
  normalized Unicode text (`\frac{a}{b}` → `a/b`, `\sqrt{x}` → `√x`, Greek and
  operators to their symbols, `x^2` → `x²`) through a portable normalizer; the
  source stays canonical for export and is revealed on the caret's line.
  Documented limitations: no stacked fractions or real math layout/fonts, a
  formula is one unbreakable unit in the hidden view (a formula wider than the
  line overflows rather than wrapping), scripts with no Unicode form fall back
  to `^(...)`/`_(...)`, unknown commands stay verbatim, formulas over 4 KiB are
  truncated, and an unbalanced-brace formula shows its source unchanged.
- **Mermaid: a native flowchart subset; the rest is a documented limitation.**
  A fenced `mermaid` block whose body is a `graph`/`flowchart` in TD/TB, BT, LR
  or RL direction renders natively as one tall, atomic diagram widget: node
  boxes with wrapped labels in `[]`, `()` and `{}` shapes, directed edges
  (`-->`, `---`, `-.->`, `-.-`, `==>`, `===`) with `|label|` text. The diagram
  is laid out
  deterministically by `kern-layout` (layered ranks, cycle-tolerant) and
  painted by both the GDI and DirectWrite paths. The source stays canonical:
  it is revealed as the ordinary code block while the caret is on one of its
  lines, and saving/exporting is unchanged. Everything else falls back to the
  code block: sequence/pie/gantt/class/state and other diagram kinds,
  subgraphs, styling/`classDef`/click directives, other node shapes
  (`((circle))`, `[[subroutine]]`, cylinders, ...), and edge forms such as
  `A -- text --> B`. A diagram is capped at 4096 bytes of source, 64 nodes and
  128 edges; the layout is capped at 560 x 4096 px (a pathological diagram is
  scaled down, and labels are elided when painted).
- **Syntax highlighting: not implemented** beyond monospace styling.
- **Bidi/RTL text: documented limitation.** The display map and DirectWrite
  path are LTR-oriented; an RTL cluster map is rejected rather than mis-rendered.

## Platform integration
- **Accessibility (UIA): a read-only document provider; screen-reader
  sessions are open work.** The editor window is a UI Automation fragment
  root named "Kern document" (Document control type) exposing the whole
  document through the Text and Value patterns, with one selection/caret
  range and `CompareEndpoints` (read-only: UIA cannot edit the document, set
  the selection or scroll it into view). The provider is compiled in by
  default and can be turned off (`--no-default-features` on `kern-shell`).
  Not yet done: manual Narrator/NVDA validation, a UIA tree for the overlays
  and the settings sheet (the provider describes the editor only), range
  bounding rectangles and `RangeFromPoint`/`RangeFromChild`, and an
  incremental text interface (the provider materializes the document text
  when it changes).
- **Installer and signing: open work.** A portable zip is produced; there is no
  MSIX/Inno/WinGet package and no code signing.
- **Native title-bar dark mode: documented limitation.** The editor surface
  themes; the OS-drawn title bar, menus and dialogs follow the system light/dark
  setting.
- **Multi-monitor DPI: partially validated.** `WM_DPICHANGED` is handled and the
  metrics seam is tested headlessly; it has not been exercised on real displays.
- **IME: policy tested headlessly, host arms type-checked.** A real CJK IME
  session has not been driven on the host.

## Performance
- **Benchmark packet: diagnostic, not claim-safe.** A 50-run packet with a
  500 ms batch budget is recorded under
  `benchmarks/runs/2026-12-13-windows-msvc-50runs/`. The variance gate fails
  when the desktop is busy (`edit_rope_ms` 16.5% CV in the best run), so no
  number in it is a claim. The registered claims log starts `unverified`.
- Known scale limits: steady edit latency grows with document size (~15 ms at
  3.8 MB, ~47 ms at 19 MB, ~94 ms at 38 MB), and memory is roughly 24x the
  document size in the engine. Multi-edit batches and definition edits take the
  general layout path.

## What is solid
- Markdown import/export round trip, the CommonMark/GFM conformance lane, block
  and inline structure, decoration and marker reveal, incremental parsing and
  layout, undo/redo, find/replace, outline, quick open, command palette,
  settings and themes, encoding/line-ending preservation, file lifecycle with
  prompts and atomic saves, and the GDI/DirectWrite renderer with a coherent
  fallback - all covered by 1,366 Linux tests and the native Windows suite
  (1,370 passed in the full run; two known failures are environmental or a
  pre-existing test portability bug).

If a limitation above blocks your work, open an issue with the exact command
and the expected behavior; it becomes a regression test before it is fixed.
