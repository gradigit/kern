# KU-win-008 brief

## Objective
Turn the flat inline span list into a decoration-ready model: an arena tree that preserves ancestor constructs, link/image payloads that keep their resolved targets, and a `DecorationPiece` layer that exactly tiles each block (visible text, hidden Markdown markers, widget placeholders) with ancestry-composed styles and caret-based marker reveal.

## Why
The current flat spans lose ancestry (`***x***` yields only Strong; the Emphasis disappears) and discard link targets. A WYSIWYG renderer needs, for each region: what styles apply (all ancestors), what source markers to hide, what becomes a widget (image, math, mermaid), and what to reveal when the caret is inside a construct.

## Non-goals
- No UI, no DirectWrite layout, no decoration cache.
- No table/code-block chrome yet (widget placeholders only for image/math/mermaid-ish atoms are fine as data).

## Repo state
- `windows/crates/kern-core`: BlockIndex (leaf kind, containers, content hash), inline.rs (flat InlineSpan + link resolution), definitions.rs, cache.rs.
- Fixture: `test-fixtures/native-editor-benchmark.md`.

## File scope
- OWN: `windows/crates/kern-core/**`, `.swarm/units/KU-win-008/build/**`
- DENY: everything else (including kern-bench this unit)

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - ancestry: `***x***`, `**a *b* c**`, `[**a**](u)` produce a node tree where every construct is reachable with its parent chain;
  - links: inline and reference links keep `LinkTarget::{Inline, Reference { label, def_epoch }}`; images become widget pieces;
  - tiling: for every block of the fixture and of generated documents, the decoration pieces exactly cover the block range with no gap or overlap, each piece tagged Text / Hidden / Widget;
  - caret reveal: markers are Hidden when the caret is outside the construct and Text when inside; moving the caret flips exactly the affected pieces;
  - a seeded randomized test over generated Markdown asserting tiling and that every visible text piece concatenates to the source minus hidden markers.
- AC-3: `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- AC-4: No file outside OWN scope modified.

## Output contract
`.swarm/units/KU-win-008/build/report.md` with status, the new API, results, and limitations.
