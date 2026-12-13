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
- **Math: documented limitation.** Inline and block math are parsed and kept as
  source; no TeX layout engine is shipped. The macOS app has an approximation
  renderer; the Windows app does not.
- **Mermaid: documented limitation.** Diagram source is kept as text in a code
  block; no diagram renderer is shipped (the macOS app has a native subset
  renderer plus an optional external CLI).
- **Syntax highlighting: not implemented** beyond monospace styling.
- **Bidi/RTL text: documented limitation.** The display map and DirectWrite
  path are LTR-oriented; an RTL cluster map is rejected rather than mis-rendered.

## Platform integration
- **Accessibility (UIA): open work.** No screen-reader semantics are exposed.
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
  fallback - all covered by 1,258 Linux tests and 158 native Windows tests.

If a limitation above blocks your work, open an issue with the exact command
and the expected behavior; it becomes a regression test before it is fixed.
