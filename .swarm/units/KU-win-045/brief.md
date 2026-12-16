# KU-win-045 brief

## Objective
Render inline and block math as readable styled text instead of a placeholder: a portable LaTeX-to-Unicode normalizer in `kern-core`, wired into decoration so math spans/blocks paint their normalized text with a math style, with the raw source preserved for export and shown on the caret's line.

## Why
Math is the most common WYSIWYG gap after images and the macOS Kern already renders math as normalized Unicode text (an approximation, not a TeX engine). A portable normalizer is fully headless-testable.

## Non-goals
- No TeX layout engine, no fonts, no line breaking inside formulas beyond basic text wrapping.
- No Mermaid (stays a documented limitation; its source already shows in a code block).
- No editing UX beyond source reveal on the caret line.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, `.swarm/units/KU-win-045/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - `normalize_latex`: `\frac{a}{b}` -> `a/b` (or a stacked form if the renderer supports it), `\sqrt{x}` -> `√x`, Greek (`\alpha`..`\omega`), common operators (`\times`, `\cdot`, `\le`, `\ge`, `\ne`, `\to`, `\infty`, `\sum`, `\int`), superscripts/subscripts (`x^2`, `x^{10}`, `a_i`, `a_{ij}`) using Unicode super/subscripts where available with a documented fallback, `\text{...}`, escaped braces/dollar, unknown commands preserved verbatim, unbalanced braces fall back to the source without panicking;
  - idempotence on already-normal text and a documented maximum length;
  - decoration: inline math paints a Text piece with the math style and its normalized text; block math paints a styled block; the raw source is hidden unless the caret is on that line;
  - export round trip: the document markdown is unchanged by rendering (the source is canonical);
  - a seeded randomized test over generated formulas asserting tiling and no panics.
- AC-4: On the Windows host, a Markdown file with inline and block math launches and the capture shows rendered math text (pixel evidence vs the placeholder).
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-045/build/report.md` with the normalizer table, decoration wiring, Windows capture evidence, and limitations.
