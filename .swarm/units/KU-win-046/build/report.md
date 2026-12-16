# KU-win-046 build report

## Status

Complete: a fenced `mermaid` block that parses as a flowchart renders natively
on Windows as one tall, atomic diagram widget - layered layout by direction,
node boxes, edges, arrowheads and labels painted through both the GDI and
DirectWrite paths - and every invalid or unsupported Mermaid block keeps
today's exact code-block rendering. The source stays canonical: the code
block is revealed while the caret is on any line of the block, and export is
unchanged.

## What changed

### `kern-core/src/mermaid.rs` (new)

`parse(source: &str) -> Result<Diagram, MermaidError>`, the portable Mermaid
flowchart-subset parser.

- **Model**: `Diagram { direction, nodes, edges }` with `Direction`
  (TopDown/BottomUp/LeftRight/RightLeft), `DiagramNode { id, label, shape }`
  (`NodeShape::{Rectangle, Rounded, Diamond}`) and
  `DiagramEdge { from, to, label, style, arrow }`
  (`EdgeStyle::{Solid, Dotted, Thick}`), edges as node indices into the
  merged node list.
- **Typed errors**: `TooLarge`, `MissingHeader`, `UnsupportedDiagram`,
  `InvalidHeader`, `UnsupportedStatement`, `InvalidStatement`, `TooComplex` -
  every one means "fall back to the code block".
- **Never panics**: all scanning indexes through `get`/`find` at char
  boundaries; the seeded random-junk test feeds mixed unicode/ASCII junk and
  asserts a deterministic result.
- **Bounded**: 4 KiB of source, 64 nodes, 128 edges, 120-char labels.
- **Merging**: duplicate ids merge into one node (a later explicit label and
  shape replace the earlier ones); edges refer to the merged node.

### Decoration (`kern-core/src/decoration.rs`)

- `WidgetKind::Mermaid { diagram }` joins `WidgetKind::Image`.
- `decorate_block` turns a `mermaid` fence whose body parses into one
  `PieceKind::Widget` covering the whole block (container prefixes included).
  The display map's widget atomicity does the rest: one display entry, one
  display line, all block line breaks owned by the widget.
- **Reveal**: the caret on any line of the block (the same line-scoped rule
  math uses) returns the ordinary code-block decoration instead; the widget
  collapses again when the caret leaves. A caret at a block boundary counts as
  inside, so clicking a diagram opens its source.
- **Fallback**: a block that is not a `mermaid` fence, does not parse, has no
  nodes, or exceeds the caps runs the unchanged code path - the A/B tests
  assert byte-identical pieces to a plain fence.

### Layout (`kern-layout/src/mermaid.rs` (new), `metrics.rs`)

- `layout_diagram(diagram, metrics, max_width) -> DiagramLayout` with node
  rects and wrapped label lines, edge polylines and edge-label positions, and
  a bounded extent.
- **Sizing from text metrics**: label lines are wrapped with
  `TextMetrics::advance`; a node is the widest line plus 2x10 px padding by
  `lines * line_height` plus 2x6 px, clamped to 48..180 px wide and at least
  24 px tall.
- **Ranking**: longest path from the sources with a Kahn sweep in declaration
  order, capped at the node count. Nodes stranded in a cycle are ranked from
  an already-ranked predecessor or 0, so every graph terminates with ranks
  bounded by the node count.
- **Placement**: one rank per row (TD/BT) or column (LR/RL), nodes stacked in
  declaration order and centered across ranks; BT/RL mirror the rank axis.
- **Routing**: orthogonal forward routes leave one box border and enter the
  next; backward (cycle) edges route on the facing side; same-rank edges route
  sideways; self-loops hook off the right border. Endpoints are exactly on box
  borders in every direction.
- **Bounded output**: extent capped at 560 x 4096 px; a pathological diagram is
  uniformly scaled down (paint elides labels to their box). All values are
  finite and non-negative for any metrics value.
- The `TextMetrics::widget_size` default sizes a Mermaid widget with this
  layout, so every backend that does not override the hook gets the diagram
  geometry; `ImageMetrics` delegates Mermaid widgets to it and `TabbedMetrics`
  forwards `widget_size` to its base.

### Shell (`kern-shell`)

- **Paint model** (`paint.rs`): `LinePaint::diagrams` carries
  `DiagramPaint { rect, nodes, edges, labels }` with
  `DiagramNodePaint { rect, shape }`, `DiagramEdgePaint { points, arrow,
  dotted, thick }` and `DiagramLabelPaint { x, y, width, text, edge }`. Labels
  are text lines of their own (a diagram has many text rows inside one tall
  widget line), so a shaping backend can draw them through the normal text
  path.
- **Plan** (`app.rs`): a Mermaid widget re-runs the same deterministic layout
  with the frame metrics and translates it into window space; node/edge labels
  become diagram label runs (elided to their box) and nothing re-derives the
  reserved cell.
- **GDI** (`gdi.rs`): retained pens and a node-fill brush join the brush set;
  edges are drawn first (solid/dotted/thick pens, two-wing arrowheads), then
  node outlines (rectangle, rounded rectangle, diamond polygon), then the text
  pass draws labels under the same baseline rule as runs.
- **DirectWrite** (`dwrite_com.rs`): the text sink draws diagram labels with
  the same shaped-text path as runs (`draw_piece` generalized to a cell top
  and baseline); shapes stay GDI underneath, so on the DirectWrite path
  DirectWrite owns all text and GDI owns the geometry.
- **Theme** (`theme.rs`): five new contrast-checked roles -
  `DiagramNodeFill`, `DiagramNodeBorder`, `DiagramNodeText`, `DiagramEdge`,
  `DiagramEdgeText` - in the light, dark and high-contrast palettes (WCAG
  checks: node text on its fill and edge text on the background 4.5:1, border
  and edge 3:1).
- `ImageStore` treats a non-image widget as "no pixels"
  (`ImageError::NotAnImage`) instead of assuming every widget is an image.

### Supported grammar

```text
diagram   := header statement*
header    := ("graph" | "flowchart") direction?         first non-comment line
direction := TD | TB | BT | LR | RL                     default TD, case-insensitive
statement := chain (";" chain)*
chain     := node (edge node)*
node      := id shape?                                 shape on any occurrence
id        := [A-Za-z0-9_]+
shape     := "[" label "]" | "(" label ")" | "{" label "}"
edge      := "-->" | "---" | "-.->" | "-.-" | "==>" | "===" ("--->" and "===>" too)
label     := "|" text "|" ?                             on an edge
comment   := "%%" to end of line                        also ignores %%{...}%% directives
```

### Limitations (also in `windows/LIMITATIONS.md`)

- Flowcharts only: sequence/pie/gantt/class/state/journey/mindmap/timeline/
  sankey and the other diagram kinds fall back to the code block.
- No subgraphs, styling/`classDef`/`click`, icons, other node shapes
  (`((circle))`, `[[subroutine]]`, cylinders, ...) or `A -- text --> B`
  edge-label form.
- A diagram is one unbreakable widget: wider than the column overflows rather
  than wraps.
- A container's quote/list prefix is covered by the collapsed widget.
- Layout is layered with orthogonal routes; it is not Mermaid's own layout, so
  edge crossings differ. Parallel edges overlap, and ranks stack nodes in
  declaration order (no crossing minimization).

## Gates

Commands were run in this checkout with `CARGO_TARGET_DIR` pointed at
`.swarm/scratch/KU-win-046/target` because other sessions held the shared
workspace target lock.

| Gate | Command | Result |
|---|---|---|
| AC-1 release build | `cd windows && cargo build --release` | pass |
| AC-2 GNU check | `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| AC-3 tests | `cargo test --workspace --no-fail-fast` | 1,366 passed, 1 failed (the documented load-flaky kern-bench test, passes in isolation), 4 ignored (82 suites) |
| AC-5 clippy host | `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| AC-5 clippy GNU | `cargo clippy --workspace --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| AC-5 fmt | `cargo fmt --all -- --check` | pass |
| AC-1/AC-4 Windows build | `C:\kern-build-046> cargo build --release -p kern-shell` (MSVC) | pass (21.37 s first build, 4.93 s after the final sync) |
| AC-4 Windows capture | `capture-mermaid.ps1` + PrintWindow on the flowchart fixture and the fallback fixture | pass (see evidence) |
| Windows tests | `C:\kern-build-046> cargo test --workspace --no-fail-fast` | 1,370 passed, 2 failed (both pre-existing/environmental, below), 5 ignored |

The two Windows failures are not from this change and were already documented
by KU-win-045:

- `kern-shell --test packaging` `ci_checks_the_icon_and_uploads_the_package`
  reads `.github/workflows/windows.yml`, which is outside the copied
  `windows/` tree (`C:\kern-build-046\.github` does not exist). Environmental:
  the build tree is a copy of `windows/`, not the whole repo.
- `kern-shell --test status` `path_and_dirty_follow_open_edit_and_save`
  asserts a status path starts with `/`, i.e. a Unix absolute path; on Windows
  it starts with `C:\`. A pre-existing portability bug in the test, not in the
  editor.

The native `kern-shell` library suite is 184 passed, 1 ignored. The
`kern-bench` timing test that is flaky under load (documented in
`.swarm/program.md`) passed in this run.

This change adds 45 tests: 20 in the Mermaid parser, 10 in decoration
(widget/reveal/A-B/export/quote/unclosed/empty/random), 11 in the layout
(directions, determinism, cycles, borders, scale, bounds, empty, cap fallback,
out-of-range edges, seeded random), 1 widget-size integration and 3 paint-plan
integration tests.

One test failed in the final full Linux run:
`kern-bench --test cli_contract json_combines_with_save_and_compare_baseline`,
the timing-flaky plumbing test already documented in `.swarm/program.md`
("timing-flaky under load (pre-existing; excluded from Windows CI)"). It
passed in two earlier full runs and in isolation afterwards (23.79 s), and it
does not touch Mermaid or the editor.

## Windows capture evidence

`C:\kern-build-046` is a fresh copy of `windows/` (the existing
`C:\kern-build` and `C:\kern-build-045` trees were left untouched). MSVC
release build, then `capture-mermaid.ps1` launches `kern-shell.exe` with the
fixture, waits for the window, `PrintWindow(hwnd, hdc, 2)` into a
`System.Drawing.Bitmap`, saves a PNG and closes the window.

- `mermaid-fixture.md`: a valid `flowchart TD` (6 nodes, 8 edges, `[]`, `{}`,
  `()` shapes, a `|yes|` edge label, a dotted and a thick edge).
- `mermaid-fallback.md`: the same bytes except the fence info `mermaidx` -
  an invalid/unsupported Mermaid block.

The host's theme is High Contrast (black background), so the diagram roles
are cyan borders, yellow edges and white labels. Pixel analysis
(`analyze_diagram_png.py`, exact-color counts with a 40-level tolerance):

| Capture | node border (cyan) | edge (yellow) |
|---|---|---|
| `mermaid.png` (valid) | 1,306 px, bbox 14,9..198,365 | 482 px, bbox 37,31..152,332 |
| `mermaid-fallback.png` | 1 px (caret/title artifact) | 21 px (caret/title artifact) |

Reading: the valid capture paints a connected grid of cyan node outlines and
yellow edge strokes over ~184 x 356 px - boxes and the lines between them -
while the fallback paints none of it (its 1/21 stray pixels sit in the caret
and title-bar area, outside the diagram bbox). Both windows are 900x700 and
`PrintWindow=True`. Two captures of the same fixture produced identical
counts, so the rendering is deterministic.

Evidence files in `build/evidence/`: `mermaid.png`, `mermaid-fallback.png`,
`mermaid-fixture.md`, `mermaid-fallback.md`, `capture-mermaid.ps1`,
`analyze_diagram_png.py`.

## Validated vs type-checked

Validated by execution:
- Linux host: the full workspace test suite (one pre-existing, documented
  timing flake in `kern-bench`, passing in isolation), clippy (host and GNU
  target), the GNU target check, fmt and the release build.
- Windows host: MSVC release build, the app launched on a flowchart fixture
  and on its code-block control, PrintWindow pixel capture (diagram geometry
  present in one, absent in the other), and the workspace test suite
  (see the Windows gate).

Type-checked only:
- The GDI drawing calls (`Rectangle`, `RoundRect`, `Polygon`, pen selection)
  compile only for Windows and have no unit test of their own on Linux; the
  Windows test suite plus the capture exercise all three outlines (rectangles,
  one rounded node, one diamond) and solid/dotted/thick edges with arrowheads
  as pixels. What the pixels do not attribute is which text backend drew the
  labels.
- The DirectWrite label path is covered by the Windows test suite (the
  shaped-text sink tests) and compiles for the GNU target; the capture itself
  records pixels, not which text backend drew them, so it is not claimed as
  DirectWrite-specific evidence.

## Open questions

- Layout quality: no crossing minimization or edge bundling; parallel edges
  overlap exactly. Acceptable for the documented subset, could be a later unit.
- The diagram is laid out twice (once to reserve height, once to paint). It is
  deterministic so the two agree exactly; a cache keyed by widget + metrics
  fingerprint would remove the duplicate work if it shows up in profiles.
- Node shapes are outlines only (no per-shape label insets): a diamond's label
  may touch its slanted border for long labels.
