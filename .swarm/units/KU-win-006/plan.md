# KU-win-006 plan

## Approach A (chosen)
- `DefinitionMap`: label (normalized: trim, collapse whitespace, lowercase) -> `Definition { destination, title, block_id, epoch }`. First definition wins (CommonMark).
- Build from all `ReferenceDefinition` blocks when the index changes; bump a per-label epoch when that label's definition block content hash changes.
- Inline resolution: after pulldown-cmark spans for a block, resolve reference constructs using the map. Prefer authoring a small resolver over the raw text rather than relying on pulldown-cmark's broken-link callback (which would require feeding definitions as synthetic input). Either approach is acceptable if tested against a whole-document parse.
- `defs_fingerprint()` exposed for future caching.

## Approach B (fallback)
- Feed definitions into `Parser::new_with_broken_link_callback` by concatenating a synthetic definitions prelude before each block, adjusting offsets. Simpler but allocates and risks offset mistakes.

## Risks
- Offset mapping when using synthetic preludes (approach B).
- Duplicate/ambiguous labels; CommonMark normalization rules.
- Definitions inside blockquotes/lists are scoped per CommonMark (a definition inside a blockquote is still document-scoped).
- Incremental invalidation: changing a definition must invalidate dependent blocks' spans.

## Rollback
Additive module; revert the commit if needed.
