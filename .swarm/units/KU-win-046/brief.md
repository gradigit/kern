# KU-win-046 brief

## Objective
Render Mermaid flowcharts natively in the Windows editor: parse a documented subset of Mermaid in `kern-core`, lay it out deterministically, and paint nodes, edges and labels with text in `kern-shell` (GDI and DirectWrite). Unsupported or invalid diagrams fall back to today's source-code-block rendering with no regression.

## Why
Mermaid currently paints as a code block. A native subset renderer is the product-fitting path (no WebView, no Node CLI), and the widget-size hook from KU-win-042 already supports tall block widgets.

## Non-goals
- No sequence/pie/gantt/class diagrams in v1 (flowchart only; declare the rest as limitations).
- No styling directives, themes, subgraphs, or icons.
- No interactive diagram editing.

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-layout/**`, `windows/crates/kern-shell/**`, `windows/Cargo.toml`, `windows/Cargo.lock`, `windows/LIMITATIONS.md`, `.swarm/units/KU-win-046/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo check --workspace --target x86_64-pc-windows-gnu` succeeds.
- AC-3: `cargo test` passes, including:
  - parser: `graph TD`, `graph LR`, `flowchart TD/BT/RL`, node shapes `A[text]`, `A(text)`, `A{text}` (at least `[]`, `()`, `{}`), edges `-->`, `---`, `-.->`, `==>`, edge labels `-->|label|`, chained edges `A --> B --> C`, duplicate node ids merge, comments `%%`, blank lines, unknown syntax -> typed error (no panic);
  - layout: deterministic, ranking by direction (TD/LR/BT/RL), cycle tolerance, node sizes from shaped text plus padding, edge endpoints on box borders, bounded size;
  - widget: height reservation matches the diagram bounds, atomic in the display map, source revealed on the caret's line;
  - paint: the plan carries node rects + labels and edge segments + optional labels, tiling holds, and diagram palette roles pass contrast checks;
  - fallback: invalid/unsupported Mermaid renders exactly as the current code block (A/B);
  - a seeded randomized generator asserting no panic and bounded layout.
- AC-4: On the Windows host, a flowchart fixture launches and the capture shows boxes and connecting lines (pixel evidence vs the code-block fallback), recorded with the existing PrintWindow approach.
- AC-5: clippy `-D warnings` (host and GNU target) and fmt clean.
- AC-6: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-046/build/report.md` with the supported grammar, layout algorithm, paint model, Windows capture evidence, and limitations.
