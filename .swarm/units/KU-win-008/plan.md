# KU-win-008 plan

## Approach A (chosen)
- Extend `inline.rs` internals with an arena: `InlineNode { kind, range, parent: Option<usize>, children }`; `InlineParse { spans, nodes, links: Vec<LinkInfo> }`.
- `LinkInfo { range, target: LinkTarget }`, `LinkTarget::Inline { destination, title }` or `Reference { label, destination, title, epoch: Option<u64> }`.
- `decoration.rs`: `DecorationPiece { range, kind: PieceKind }` where `PieceKind::Text { styles: StyleSet }`, `Hidden { marker_of: usize }`, `Widget { node: usize, widget: WidgetKind }`; `StyleSet` is a small bitset of inline kinds composed from the node's ancestor chain.
- `decorate(parse: &InlineParse, source_range, caret: Option<usize>) -> Vec<DecorationPiece>`: walk the tree, emit marker ranges as Hidden unless the caret is inside that node, emit content ranges with composed styles, emit widgets for image atoms.
- Tests as in the brief, with a tiling assertion helper.

## Approach B (rejected for v1)
- Full render-map model with a separate display coordinate space; more machinery than needed before there is a renderer.

## Risks
- Marker ranges are not explicitly provided by pulldown events; derive them as `node.range` minus child content ranges (a construct's delimiters are the parts of its range not covered by children).
- Nested identical constructs; code spans have no children.
- Caret inside a construct must reveal markers of that node and its ancestors.
- Tiling must hold for every block kind, including definitions (which should be fully hidden or excluded).

## Rollback
Additive module; revert the commit.
