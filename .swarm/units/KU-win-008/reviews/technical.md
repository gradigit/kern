# Technical review - KU-win-008 (decoration model v1)

Reviewer role: technical reviewer (read-only on source; scratch work under
`.swarm/scratch/KU-win-008/`). I did not read any concurrent review of this unit, so this
one stays independent. I did not modify tracked repository files; the scratch probe lives
under `.swarm/scratch/KU-win-008/` and this review is the only deliverable I write.

Scope reviewed:

- `windows/crates/kern-core/src/{inline.rs,decoration.rs,definitions.rs,block_index.rs,lib.rs}`
- `windows/crates/kern-core/tests/decoration.rs`
- `.swarm/units/KU-win-008/{brief.md,plan.md,build/report.md}`
- `.swarm/units/KU-win-007/refinement/ideas.md` (the proposal being implemented)

Severity scale used here (matching the repo's earlier reviews): **S1** = must fix before the
unit is accepted (incorrectness, crash, broken acceptance criterion); **S2** = should fix
before a consumer trusts the output; **S3** = should fix before the renderer is built;
**S4** = nit / follow-up idea.

## Verdict

**FAIL** - the architecture is right and every stated gate passes, but the decoration output
is incorrect for a common Markdown shape: a backslash escape *inside a hidden marker*
(a link/image destination, title or reference label) is emitted as visible text and is also
folded into `LinkInfo::text`, so `[wiki](https://en.wikipedia.org/wiki/Foo_\(bar\))` displays
as `wiki()` and `![alt](a\*b)` gets `alt: "alt*"`. This is F-TR-001 (S1), reproduced below.
The second real issue is F-TR-002: the span-only entry points now build the full tree and
discard it, which I measured as a **+47% to +63%** regression of `inline_parse_ms` in a
back-to-back A/B against HEAD. Both fixes are small. The rest (API sufficiency, tests,
allocations) is follow-up quality work on an otherwise strong base.

## Findings

### F-TR-001 - Escape content inside a hidden marker leaks into the display and into link text/alt

- Severity: **S1** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/inline.rs:426-435` - every detected escape becomes a node
    whose `content` is `(escape.start + 1)..escape.end`, i.e. the escaped character is
    declared renderable text unconditionally.
  - `windows/crates/kern-core/src/inline.rs:539-546` - `content` of ordinary nodes comes only
    from text events. `pulldown-cmark` emits no text event for a link/image destination,
    title or reference label, so those regions are pure marker.
  - `windows/crates/kern-core/src/decoration.rs:227-244` - every child is emitted through
    `emit_node` with no notion of "inside a hidden marker"; `decoration.rs:236` turns the
    escape's content into a `Text` piece.
  - `windows/crates/kern-core/src/inline.rs:802-815` - `subtree_text` merges the content of
    the node *and all descendants* (including escape nodes) into `LinkInfo::text`.
  - `windows/crates/kern-core/src/inline.rs:161-164` - the `LinkInfo::text` contract says
    "the link label or image alt text ... The destination is not included."
  - The repo already exercises this exact input for spans:
    `windows/crates/kern-core/src/inline.rs:1077-1083` (`escape_inside_a_construct_splits_it`
    uses `[x](a\*b)`), but only the span view is asserted, not decoration or link text.
- Reproduced with the scratch probe (`.swarm/scratch/KU-win-008/probe/src/main.rs`):
  ```
  [x](a\*b)              -> Hidden 0..1, Text 1..2 "x", Hidden 2..5, Hidden 5..6,
                            Text 6..7 "*" (StyleSet::LINK), Hidden 7..9
                            LinkInfo.text = "x*"
  ![alt](a\*b)           -> Widget Image { destination: "a*b", title: None, alt: "alt*" }
  [wiki](https://en.wikipedia.org/wiki/Foo_\(bar\))
                         -> Text "(" and Text ")" leak out of the hidden destination;
                            LinkInfo.text = "wiki()"
  [x](u "a\*b")          -> Text "*" leaks out of the hidden title; text = "x*"
  [x][a\*b] (resolved)    -> Text "*" leaks out of the hidden reference label; text = "x*"
  ```
  The correct behaviour still holds where the escape is real text: `\*` gives
  `Hidden "\" + Text "*"`, and `*a\*b*` gives `a*b` with emphasis.
- Expected: an escaped character is visible only where the surrounding source is visible text.
  When its enclosing construct's marker is hidden, the whole marker - escape included - is
  hidden, and it contributes nothing to `LinkInfo::text`. `[wiki](...Foo_\(bar\))` should
  display `wiki`; `![alt](a\*b)` should carry `alt: "alt"`.
- Actual: the escaped character is emitted as a `Text` piece (inheriting the parent's style,
  e.g. `LINK`) even though the bytes around it are hidden, and it is concatenated into the
  link/alt text. The decoration therefore displays destination syntax that the same model
  hides one byte earlier.
- Fix: decide escape visibility while the enclosing frames are known. Keep
  `content = escaped_char..` only when the escape overlaps the content of an enclosing frame
  (or has no enclosing frame); otherwise leave `content` empty so the escape's whole range is
  a marker. This keeps `\*`, `*a\*b*`, images/links whose escapes are in the label/alt text
  unchanged, and fixes destinations, titles and reference labels in one place. A
  decoration-level alternative is to carry a visible/hidden context into `emit_node` and emit
  the child as hidden when it sits in a hidden marker. Add regressions for the five cases
  above plus the existing two text cases.

### F-TR-002 - Span-only callers now pay for the full tree, link payloads and text extraction

- Severity: **S2** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/inline.rs:274-320` - `parse_inlines*` are now
    `parse_inline_tree*(...).spans`: the tree, `content` vectors, `LinkTarget`s and
    `LinkInfo::text` are built and immediately dropped.
  - `windows/crates/kern-core/src/inline.rs:416-425` - `fold_inlines` clones every frame's
    `content` and `link` into `RawNode` instead of moving the frames.
  - `windows/crates/kern-core/src/inline.rs:729,757` - each `LinkTarget` (owned `String`s) is
    cloned into `targets` and cloned again into `LinkInfo`; `inline.rs:802-815` allocates a
    `Vec` and a `String` per link for `subtree_text`.
  - `windows/crates/kern-core/src/inline.rs:739-743` - one `Vec<Range<usize>>` per node just to
    call `own_regions`.
  - `windows/crates/kern-core/src/cache.rs:112-113` - every `InlineCache` miss calls
    `parse_inlines_with`, so the cache pays the same overhead.
  - `windows/crates/kern-bench/src/bench.rs:297-315` - `inline_parse_ms` measures exactly this
    span-only sweep, so the regression is in a tracked metric.
- Measured A/B, same machine, same fixture, release builds of HEAD and of the working tree
  (`.swarm/scratch/KU-win-008/ab/{old,new}`, `--warmup 1`):
  ```
  run 1 (--runs 3): old p50 0.395 ms  -> new p50 0.581 ms   (+47%)
  run 2 (--runs 5): old p50 0.369 ms  -> new p50 0.583 ms   (+58%)
  run 3 (--runs 5): old p50 0.365 ms  -> new p50 0.594 ms   (+63%)
  inline_cache_hit_ms: ~0.022-0.023 ms old vs ~0.025-0.027 ms new (hit path does no parsing)
  ```
  The old/new binaries are back-to-back, so load affects both; the p50 direction and
  magnitude are consistent across three pairs even though individual runs occasionally
  exceed the 10% CV gate (both trees did at different times).
- Expected: a span-only entry point should do span-only work, or the tree cost should be an
  explicitly accepted, documented and benchmarked trade-off.
- Actual: every span consumer (including the span cache on misses) pays for nodes, link
  targets and flattened text, and the report does not mention any performance impact.
- Fix: keep a span-only folding mode (skip content collection, link targets, `RawNode`
  cloning, `subtree_text` and `InlineNode` materialization - spans only need frame ranges and
  child ranges), or move `InlineCache` to `Arc<InlineParse>` with a span accessor. In either
  case, consume `frames` instead of cloning it, and avoid the per-node children `Vec`. Re-run
  the A/B above and record the result in the report.

### F-TR-003 - A renderer cannot consume `Text` pieces directly: raw source instead of rendered text, no break kinds, no payload on pieces, no display map

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/decoration.rs:123-133` - `PieceKind::Text` carries only a
    `StyleSet`; a renderer that wants to draw `&` from `&amp;`, the CommonMark-normalized
    code span text, or a line break has nothing to render from.
  - `windows/crates/kern-core/src/inline.rs:399-401` - `SoftBreak`/`HardBreak` are folded into
    ordinary content; there is no node or piece kind for them.
  - `windows/crates/kern-core/src/inline.rs:392-397` - code content is the raw interior
    (backticks stripped but CommonMark's one-space stripping is not applied).
  - Probe: `a &amp; b` -> one `Text "a &amp; b"`; `` x ` a ` y `` -> `Text(CODE) " a "` (the
    spec renders `a`); `a  \nb` -> one `Text "a  \nb"` with no hard-break information.
  - `windows/crates/kern-core/src/decoration.rs:110-120` - `WidgetKind` has only `Image`.
  - `windows/crates/kern-core/src/decoration.rs:145-162` - `decorate` returns pieces only;
    there is no source->display offset map (a renderer can accumulate one, but nothing states
    the convention), no link payload on a piece, and no block-level decoration (heading `#`,
    `> `, bullets, task boxes, table alignment are plain text - confirmed by the probe).
- Expected: a renderer maps a piece to "what to draw" without re-implementing Markdown
  semantics, and can attach a link target to a text run.
- Actual: pieces are source ranges plus style bits. The renderer must re-derive rendered text
  (entities, code normalization, breaks), and must range-search `parse.links` to find hrefs.
  Block-level chrome and non-image widgets are explicitly deferred, which is acceptable for
  v1 but leaves the API short of the brief's "what becomes a widget (image, math, mermaid)".
- Fix (follow-ups, not all v1): add a rendered-text field (or `TextContent::{Source, Rendered}`),
  explicit break pieces or node kinds, `link: Option<usize>` (or a `LinkTarget` copy) on text
  pieces, a documented display-offset convention, `WidgetKind` variants for math/mermaid once
  the parser emits them, and a block-level decoration entry point that consumes
  `Block`/containers. The ideas doc already ranks block-level decoration as a later unit.

### F-TR-004 - The decoration tests have no semantic oracle; the "displayed text" property is tautological and misses the escape leak

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/tests/decoration.rs:70-110` - `assert_displayed_text` computes
    the expected string *from the pieces themselves* (source minus hidden pieces), so given
    tiling it can never fail: it restates the tiling invariant instead of checking that hidden
    pieces are syntax and visible pieces are content. The same holds for the text-only variant.
  - The escape leak (F-TR-001) passes all six integration tests and all decoration unit
    tests, including the seeded randomized runs.
  - `windows/crates/kern-core/tests/decoration.rs:189-224` - the fixture caret test only puts
    the caret at the first node's start and only asserts that no remaining `Hidden` piece's
    node contains it.
  - `windows/crates/kern-core/src/decoration.rs:543-557` - caret boundaries are pinned for
    emphasis only; images, links and escapes have no boundary test.
  - No decoration test covers escapes in destinations/titles/labels, widget alt text,
    `Some("")` vs `None` titles, `def_epoch: None`, block kinds as unit cases, or a caret
    outside the block range.
- Expected: an independent property that would fail if the decoration hid content or leaked
  syntax, plus golden cases for every construct.
- Actual: the suite proves tiling, determinism and style composition on chosen shapes, but it
  cannot distinguish a correct decoration from one that misclassifies a byte.
- Fix: add a pulldown-derived oracle (I prototyped one at
  `.swarm/scratch/KU-win-008/probe/src/bin/fuzz.rs`): with no caret, every visible `Text`
  byte inside an inline construct must be covered by a `Text`/`Code`-interior/`InlineHtml`/
  break event range. (The `Hidden` direction - no hidden byte may overlap a visible range -
  needs the code-span interior defined first, since the backticks are hidden but the `Code`
  event range includes them.) Over 4 seeds x 20k random documents it found exactly the
  F-TR-001 class (1 failure in 80k) and no tiling violation; add the golden cases and the
  oracle to the integration suite.

### F-TR-005 - Per-node heap allocation and cloning make `InlineParse` several times the span footprint

- Severity: **S4** - Confidence: **high**
- Evidence:
  - Measured with the probe: `size_of::<InlineNode>() == 88` vs `size_of::<InlineSpan>() == 24`,
    `size_of::<DecorationPiece>() == 96`, `size_of::<PieceKind>() == 80` (the image payload's
    three `String`s are inlined into every piece).
  - `Option<usize>` is 16 bytes here (no niche), so `parent` alone costs 16 bytes per node;
    the ideas doc suggested `u32`.
  - `windows/crates/kern-core/src/inline.rs:416-425` clones `content: Vec<Range>` and
    `LinkTarget` per frame; `inline.rs:729,757` clone targets twice more;
    `inline.rs:739-743` allocates a `Vec` per node for span derivation;
    `inline.rs:802-815` allocates a `Vec` and a `String` per link.
  - Each node also owns `children: Vec<usize>` and `content: Vec<Range<usize>>` - two more
    allocations when non-empty.
- Expected: an arena that is cheap relative to the spans it replaces, since it will be the
  cached value in the next unit.
- Actual: 88 bytes/node plus heaps, and repeated deep clones of content/targets.
- Fix: consume `frames` (`std::mem::take`) instead of cloning; store link targets once (node
  side table) and reference them; use `u32` indices; consider `SmallVec`/`Box<[T]>` for
  children/content; derive spans by walking children indices without a per-node range `Vec`.
  None of this blocks v1, but it should land before the cache value becomes `InlineParse`.

### F-TR-006 - `LinkTarget::Reference` can pair a destination from one definition with the epoch of another (or `None` while resolved)

- Severity: **S4** - Confidence: **medium**
- Evidence:
  - `windows/crates/kern-core/src/inline.rs:684-697` - for reference links the destination and
    title come from the pulldown event, but `def_epoch` comes from
    `definitions.get(label)`.
  - When the parsed source contains its own definition, pulldown resolves it internally; if a
    `DefinitionMap` is also supplied and its first-wins definition for the same label is a
    different one, `destination` describes the local definition while `def_epoch` versions
    the map's. A cache keyed on the epoch would then track the wrong target.
  - `parse_inline_tree_in_block` passes no map, so a reference the source resolves itself gets
    `def_epoch: None` even though it is resolved (`inline.rs:142-150` documents the map
    condition, but `None` is easy for a consumer to read as "unresolved").
- Expected: one consistent story per link: either the map resolved it (destination + epoch
  from the map) or the parser did (no epoch, and the field is documented as such).
- Actual: the enum can mix sources, and `None` is overloaded.
- Fix: document `def_epoch: None` as "resolved without a map, or unresolved", and when the
  event's destination differs from the map's definition, prefer the map's destination+title
  (or drop the epoch). Low impact while no cache stores `InlineParse`.

### F-TR-007 - `decorate` trusts its inputs; image widgets are matched by exact range with a linear scan

- Severity: **S4** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/decoration.rs:179-203` - `block_range` is used as given; no
    debug assertion that it covers the parse. Passing a wider range yields plain `Text`
    outside the parsed source while tiling still "passes" (probe).
  - `windows/crates/kern-core/src/decoration.rs:305-321` - `image_widget` scans all
    `parse.links` for an exact range match on every image node: O(images x links) per block,
    and it relies on ranges being unique.
- Expected: preconditions are checked in debug builds, and a widget lookup is O(1).
- Actual: silent nonsense on misuse; quadratic worst case.
- Fix: add a `debug_assert!` that `block_range` covers every node and content range; store
  the link index on the node (or build a `HashMap<Range, usize>` once per parse).

### F-TR-008 - Public API details that will be hard to change later

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-core/src/inline.rs:154-165` (`LinkInfo` has no node index or
  kind, so consumers range-match nodes - decoration does exactly that), `decoration.rs:123-133`
  (`Hidden { marker_of }` does not say what kind of marker), `decoration.rs:44-99`
  (`StyleSet` exposes `bits()` but no `from_bits`), and `PieceKind`/`WidgetKind`/`LinkTarget`
  are exhaustive public enums without `#[non_exhaustive]`. The canonical piece-merging rule
  (equal text styles / equal `marker_of`) is in the report but not in the public docs.
- Expected: the first renderer can extend the model without a breaking change.
- Actual: adding a widget or marker kind breaks every downstream `match`; piece merging is an
  undocumented implementation detail consumers may depend on either way.
- Fix: add `node`/`kind` to `LinkInfo`, a marker role to `Hidden` (or document that the range
  plus node kind is enough), `StyleSet::from_bits`, `#[non_exhaustive]` on the enums, and
  document merging (or drop merging and let renderers coalesce).

## Strengths

- **Span compatibility is proven, not assumed.** The builder's A/B harness
  (`.swarm/scratch/KU-win-008/ab/`) dumps the span-only API for every fixture block and a set
  of edge inputs against HEAD and the working tree: 336,325 lines each, `diff` identical. All
  pre-existing span tests (`tests/inline_spans.rs`, `reference_links.rs`, unit tests) pass
  unchanged.
- **The tree is the right fix for the ancestor gap.** `***x***` keeps Emphasis -> Strong and
  `x` gets `EMPHASIS | STRONG`; `**a *b* c**` and `[**a**](u)` keep their chains; arena
  invariants (parent before child, parent/child agreement, child inside parent) are asserted
  over several documents.
- **One source of truth.** Spans are derived from nodes (`inline.rs:167-179,737-751`), so the
  flat and tree views cannot disagree, and the module documents that.
- **Caret semantics are explicit and pinned.** The closed interval `[start, end]` is stated
  in the docs, tested at both emphasis edges, and the "pieces don't move, only markers flip"
  independence property is tested on a nested case.
- **Reference resolution is reused, not re-derived.** `DefinitionMap` provides destination,
  title and epoch; inline, full, collapsed, shortcut and image references all carry
  `LinkTarget::Reference`, and undefined references produce nothing.
- **Tiling is tested broadly.** Fixture blocks, seeded generated documents, random strings,
  CRLF/multibyte, with `None`, both edges and random char-boundary carets - pieces are ordered,
  non-empty, on char boundaries and exactly cover each block range. My 80k-document fuzz
  (random sub-ranges and carets) found no tiling violation or panic.
- **Gates verified independently:** `cargo build --release`, `cargo test` (114 `kern-core`
  lib tests, 6 decoration integration tests, all other suites), `cargo clippy --all-targets --
  -D warnings` clean, `cargo fmt --check` clean.
- **Honest report.** The limitations (no block-level chrome, no decoration cache, only image
  widgets, inline title ambiguity) and open questions match what I observed. The `kern-bench`
  and cache scope notes are accurate.
- **No unsafe**: the crate is `#![forbid(unsafe_code)]`, and the new code stays within safe
  Rust.

## Docs, report honesty and open questions

Accurate: the gate results, the file scope (`.swarm/program.md` predates the unit - its mtime
is before the source changes), the block-level/cache/widget limitations, and the closed-interval
choice being an open question.

Overstated: `LinkInfo::text` ("as the parser renders it") is actually flattened *source*
content - entities stay encoded, code spans keep their raw padding, and destination escapes are
included (F-TR-001); the decoration module's "Text - source that renders as text" is false for
that case; the report's "moving the caret flips exactly the marker pieces and nothing else" is
only true for non-image constructs - an image flips between `Widget` and revealed source;
and the integration "text property" is presented as meaningful although it is implied by
tiling (F-TR-004).

Missing from the report: the span-only performance regression (F-TR-002) and the escape-in-
marker interaction (F-TR-001).

Open questions I would add to the report's list:

- Should `InlineNode.content` for an escape be context-dependent (visible only in text
  regions), or should the node always claim the character and the decoration layer decide?
- Is raw source the right `Text` payload, or should pieces carry both source and rendered
  text so a renderer never re-implements CommonMark?
- Should `InlineParse.spans` stay a materialized `Vec` (duplicated memory) or become an
  accessor over `nodes`?
- Should the span cache cache `InlineParse` (making the S2 regression a one-time miss cost)
  and bump `INLINE_PARSER_VERSION` when its shape changes?
- Should the caret rule be half-open at shared construct boundaries, as the report asks?
  A test with two adjacent constructs would settle the observable behaviour either way.
