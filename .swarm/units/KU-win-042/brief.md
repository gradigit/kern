# KU-win-042 brief

## Objective
Render local images in the editor instead of a placeholder: resolve `![alt](path)` relative to the document, decode PNG (and JPEG if cheap), reserve the image's height in layout, paint it in the editor, cache decoded bitmaps, and show a clean placeholder for missing/unsupported files.

## Why
Images are the largest remaining WYSIWYG gap and the one I can validate on the real Windows host. The inline model already produces `WidgetKind::Image { destination, title, alt }`; layout and paint are the missing pieces.

## Non-goals
- No remote images (network stays off).
- No math or Mermaid (stay documented limitations).
- No image editing/resizing UI.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, `.swarm/units/KU-win-042/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - PNG decode of a generated test image (width/height/pixels), plus a malformed-file error path and a missing-file placeholder;
  - path resolution: relative to the document's directory, absolute paths, `..` traversal documented policy, remote URLs rejected;
  - layout: a widget's reserved size comes from a `TextMetrics`/`WidgetMetrics` hook (default one line), and a tall image grows its block's height and shifts later lines;
  - paint plan: an `ImagePaint { rect, source }` entry with the correct rect, and placeholder text for failures;
  - cache: decoding the same path twice hits the cache; a changed mtime misses;
  - a seeded randomized test of image widgets across edits.
- AC-4: On the real Windows host, a Markdown file containing a local image launches and the captured window shows the image painted (pixel evidence vs the placeholder), with the render log or paint evidence recorded.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-042/build/report.md` with the decode pipeline, widget-size contract, paint path, Windows capture evidence, and limitations.
