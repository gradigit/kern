# KU-win-006 refinement: definition map + cross-block reference links

Advisory brainstorm for the next pass on `windows/crates/kern-core/src/definitions.rs`,
`inline.rs` and the caching layer they now imply. Nothing here is a verdict on the completed
unit: the build report shows the ACs green, the map is document-scoped and the seeded
differential is real. This document is about the lifecycle the map still lacks, the oracle
blind spots left, and what to build on top.

## 0. Verdict in one paragraph

`DefinitionMap` is the right semantic answer to the cross-block problem: one document-scoped
table built by the same parser that resolves the links, keyed by normalized label, attributed
back to blocks, with content-derived epochs instead of mutable carry-over state. The weak point
is the **lifecycle**, not the table. There is no inline cache; the default entry point rebuilds
the map per block (an O(n²) trap); a definition edit rebuilds it with a whole-document parse; the
label normalization is `char::to_lowercase`, not CommonMark's Unicode case folding; and the
differential oracle checks ranges but not destinations. Recommended next two units: (1) an
`InlineContext`/`Document` that owns the map and a hash-keyed inline cache with per-label
dependency validation, (2) decoration model v1 (node arena + piece roles + payloads). Viewport
layout + UTF-16 mapping is the parallel lane.

---

## 1. Caching

### 1.1 Where the `DefinitionMap` lives

Three placements are on the table:

| Placement | Pros | Cons |
|---|---|---|
| External value (today) | `BlockIndex` stays a pure block model; workers can snapshot the map independently | Every caller must rebuild it; nothing prevents a stale map; `parse_inlines` rebuilds per call |
| Inside `BlockIndex` | Impossible to use a stale map; convenient | Couples the block index to pulldown; a rebuild on `apply_edit` lands in the typing path; clone cost; the 0.05 ms incremental reparse story gets muddied |
| `Document` / `InlineContext` (recommended) | One owner of `index + definitions + cache + revision`; block index stays pure; workers get `Arc` snapshots | One new type to introduce |

Recommendation: keep the map **external**, owned by a new `Document` (or `InlineContext`) in
`kern-core` together with the inline cache and a document revision. Give `BlockIndex` the two
small things the owner needs:

```rust
impl BlockIndex {
    pub fn revision(&self) -> u64;
    pub fn apply_edit(&mut self, range: Range<usize>, replacement: &str) -> EditSummary;
}

pub struct EditSummary {
    pub revision: u64,
    /// Char range of the reparsed region in the new document.
    pub dirty: Range<usize>,
    /// Delta applied to suffix offsets (chars).
    pub delta: isize,
    /// Whether the edit can change the document's reference definitions.
    pub may_affect_definitions: bool,
}
```

`may_affect_definitions` can be computed conservatively inside `apply_edit` from old/new dirty
text and block kinds (see 1.4). This keeps the decision where the dirty information lives without
making the map authoritative state of the index.

Why not inside `BlockIndex` as authoritative state: `apply_edit` is the ~0.05 ms hot path; a
whole-document pulldown parse is the same order as `parse_ms` (29.5 ms on the 3.8 MB fixture in
the build report), three orders of magnitude more, on every keystroke. With gating it is
affordable, but then the gating logic and the pulldown dependency live in the block index for no
semantic gain.

If zero API churn matters more than layering, the middle ground is a **memoized accessor** on
`BlockIndex`: `definitions: OnceLock<Arc<DefinitionMap>>`, filled lazily, reset by `apply_edit`
only when `may_affect_definitions`. Then `parse_inlines(index, block)` becomes correct and cheap
after the first call, and parser workers can share the `Arc`. Do not let that accessor become the
source of truth for the inline cache; the `Document` still owns invalidation.

### 1.2 Per-block inline cache

The proposed key `(content_hash, parser_version, defs_fingerprint)` is almost right, but
`defs_fingerprint` belongs in the **entry**, not the key:

- `content_hash + parser_version` identify the parse function. The block slice plus the
  definition map are all the inputs; the hash covers the slice, the deps cover the map.
- Putting the fingerprint in the key means one definition edit creates an entirely new key
  space: old entries leak and identical blocks get duplicated per fingerprint.
- `content_hash` is position-independent and includes container markers
  (`block_index.rs:96-105`), so equal-hash blocks at different positions are genuinely the same
  inline input.

Entry shape:

```rust
struct InlineCacheEntry {
    result: Arc<InlineResult>,            // block-relative offsets
    defs_fingerprint: u64,                // snapshot at build time
    deps: SmallVec<[(LabelKey, Option<u64>); 4]>, // label -> epoch at build time
}
```

Hit algorithm:

1. Look up by `content_hash` (optionally also block byte length, to make the 2^-64 collision
   argument concrete).
2. `deps.is_empty()` -> hit. Definitions cannot affect a block that never consulted them.
3. `entry.defs_fingerprint == map.fingerprint()` -> hit (O(1) fast path).
4. Otherwise validate every dep: `map.epoch(label) == stored_epoch`, where `None` means "the
   label was absent at build time". Any mismatch -> miss. This is the per-label invalidation
   the epochs were designed for.

**The unresolved-label trap.** The broken-link callback is invoked with a label even when the
map has no definition (`inline.rs:160-167` returns `None`). The cache must record that label
with `stored_epoch = None`. If only resolved labels are recorded, adding `[foo]: /url` later will
not invalidate a block that already tried `[foo]` and failed. Rule: record every callback
invocation, deduplicated. `DefinitionMap::epoch` already returns `Option<u64>`, so the entry
stores `None` naturally.

Also record labels from **fallback chains**: for `[foo][bar]` with only `foo` defined,
pulldown may try the full reference (`bar`), then fall back to shortcut (`foo`). Both callback
invocations are dependencies; adding `bar` changes the parse.

Block-local definitions are part of the block content hash, so they need no external dep - with
one known caveat: a block-local duplicate can give a different destination than document
first-wins (build report limitation). Today spans are unaffected, but once payloads carry
destinations the cache could serve a destination that disagrees with a whole-document parse.
Either document it or record local definition labels and reconcile against the map.

Other rules:

- **Block-relative values.** Content hashes survive moves; absolute byte spans do not. Store
  block-relative ranges and convert with `block_byte_start + range` at the boundary (this is
  the "caching is blocked by absolute offsets" point from the KU-win-005 ideas, §1.2g).
- **Eviction.** LRU keyed by content hash, sized to viewport + margin, or a generation sweep by
  revision. Repeated identical blocks (list items) share one entry for free.
- **Workers.** Cache values are `Arc`; map snapshots are `Arc<DefinitionMap>`; carry
  `(revision, content_hash, deps)` across the worker boundary and discard stale results. This
  is the version-tagged result flow the architecture blueprint already assumes.
- **Version.** `parser_version` is a manual `const`, bumped whenever `InlineResult` changes
  shape. Note in the comment that the pulldown-cmark version is part of the parse function too.

Tests: seeded random edits; for every block, cached result == uncached result; assert a
nonzero hit rate after an edit far from any definition; sabotage the dep check (always hit) and
confirm the test fails. Also test the trap directly: parse `[foo]` (unresolved), add
`[foo]: /url`, assert the cached entry is rejected.

### 1.3 Invalidating only dependent blocks

Lazy validation on hit needs no reverse index and costs O(deps) per hit, which is a handful of
integer comparisons. If the UI needs to re-decorate visible blocks immediately it will query
them anyway; off-screen blocks can stay stale until their next hit.

An eager sweep (`HashMap<LabelKey, Vec<CacheKey>>`, remove on epoch change) is only worth it if
profiling shows the lazy path is insufficient. The fingerprint stays useful for the O(1) "no
definitions changed" check and for diagnostics, even though it is no longer the invalidation
mechanism.

### 1.4 Incremental `DefinitionMap`

`from_index` is one whole-document pulldown parse plus a full text copy
(`definitions.rs:109-112`, `114-153`). Two levels of improvement:

**v1 - gate the rebuild.** Rebuild only when the edit can affect definitions:

- old or new dirty text contains a potential definition start (a line with `[` ... `]:`), or
- the old/new dirty block kind sequence differs (inserting a fence can swallow a definition
  block; the dirty region always includes the swallowed blocks because convergence happens
  after the fence closes), or
- the dirty block container paths differ (a quote closing can change what is a definition).

Ordinary prose edits then cost zero map rebuilds. Typing inside a definition still costs one
full parse; accept it for v1 (or debounce) and say so in the report. The `EditSummary` carries
the flag; the `Document` decides.

**v2 - segment merge.** After an edit: prefix definitions are unchanged, dirty blocks are
rescanned, suffix definitions keep their content hash but need re-attribution (block indices
shift). Merge in document order with first-wins. The correctness oracle is the v1 full rebuild:
after every random edit, `incremental_map == DefinitionMap::from_index(&index)` on entries,
epochs and fingerprint - the same `incremental == full` invariant the block index already
proves.

Re-attribution detail: `Definition::block_index` is a document position and goes stale on any
edit before it. Store the definition's source start (char offset) and derive the owner by
binary search when needed, or store `block_id` and resolve through an id->index map.
`epoch` already hashes the owner's content hash, so it stays valid while that block is
unchanged even if its index shifts.

---

## 2. Correctness

### 2.1 Unicode label matching

`normalize_label` uses `char::to_lowercase` and `split_whitespace` (`definitions.rs:34-43`);
pulldown matches labels with Unicode case folding. Known classes of divergence:

| Labels | `to_lowercase` keys | Unicode case fold | Consequence |
|---|---|---|---|
| `ẞ` vs `SS` | `ß` vs `ss` | both fold to `ss` (full fold) | map misses a match pulldown makes |
| `ß` vs `SS` | `ß` vs `ss` | both `ss` | same |
| `Σ` vs `ς` | `σ` vs `ς` | both `σ` | final sigma mismatch |
| `ﬁ` vs `FI` | `ﬁ` vs `fi` | both `fi` | ligature mismatch |
| `a\u{00A0}b` vs `a b` | NBSP collapsed by `split_whitespace` | CommonMark collapses only space/tab/line endings | map over-matches |

Whether pulldown/unicase implements full folding for each pair should be decided by a parity
test, not assumed.

Recommendation: one `LabelKey` type shared by the map, the cache deps and the tests,
implementing CommonMark normalization (trim; collapse runs of space/tab/line ending to one
space; case fold). `unicase` is already in `windows/Cargo.lock` (2.10.0, via pulldown-cmark): if
`UniCase` implements `Ord` in that version, use it directly as the `BTreeMap` key; otherwise key
by the lowercase string with a small bucket of `UniCase`-compared entries. The important thing
is one key type, not three ad-hoc normalizations.

Add a **normalization parity test** that needs no span model: for random label pairs `(a, b)`,
assert `pulldown_resolves(a_def, b_use) == (LabelKey::new(a) == LabelKey::new(b))` using
`"[{a}]: /u\n\n[{b}]\n"` and checking for a Link event. This isolates the fold from the rest of
the engine and uses the real parser as the oracle.

### 2.2 Official spec corpus

`test-fixtures/spec/commonmark-0.31.2.json` and the GFM corpus already exist. Add a
link/image lane:

- filter examples containing reference definitions or link/image syntax;
- build the map from the whole example, then run the per-block tiling oracle;
- freeze an allowlist for examples where a construct crosses a block boundary or attribution
  is known-conservative; gate on "no new failures", not all-pass;
- once payloads exist (decoration model), render the link nodes back to `<a href>` / `<img src>`
  and compare with the expected HTML - that is the only non-circular destination check.

### 2.3 Oracle blind spots

The seeded differential (`tests/reference_links.rs:358-426`) tiles ranges. It cannot see a
wrong destination: `[foo]` resolving to the wrong definition still produces the same range. It
also silently `continue`s constructs that span a block boundary (`:370-374`).

Add:

- **Resolution capture.** A test-only `parse_inlines_with_resolutions` (or an `InlineSpan`
  payload once decoration lands) recording `(range, dest, title)` from the callback, compared
  to whole-document `Tag::Link`/`Tag::Image` `dest_url`/`title` for the same range. This would
  catch a map returning the wrong definition.
- **No silent skips.** Count boundary-spanning constructs and assert zero (or an explicit
  allowlist). A link cannot normally cross a blank-line block boundary, so a nonzero count is
  a block-index signal.
- **Non-vacuity per form.** In addition to the existing `> 100` total, assert each generated
  reference form (full, collapsed, shortcut, image) resolved at least N times.

### 2.4 Containers and edge cases

Extend the generator and the regression list with:

- definition in a list item; nested quote + list; definition after use inside a container;
- multi-line definition with title in a container, including lazy continuation;
- CRLF definitions and titles;
- 0-3 space indentation, tab labels;
- `[foo]:` with no destination (not a definition);
- `[foo]: /url` on a line that continues a paragraph (must NOT be a definition; pulldown
  decides);
- duplicate labels across containers (first in document order wins);
- a label line in one block and destination/title in the next (attribution is conservative;
  assert the epoch changes when either part changes).

### 2.5 Property-based testing and fuzzing

- proptest over document generators (definitions, uses, containers, random Unicode labels)
  asserting: no span outside its block; every whole-document construct inside one block is
  tiled; no invented spans; destinations match; `incremental_map == full_map`; cached ==
  uncached.
- `cargo-fuzz` on `parse_inlines_with` + `BlockIndex::apply_edit` for panics.
- `cargo-mutants` scoped to `definitions.rs`/`inline.rs`: epoch composition and callback
  branches are exactly where a surviving mutant means an untested invalidation path.

### 2.6 Concrete regression list

| Input | Expected |
|---|---|
| `[foo]` then later `[foo]: /url` | block resolves after the definition is added (cache dep on unresolved label) |
| `[ẞ]: /u` + `[SS]` | parity with pulldown (currently likely unresolved) |
| `[Σ]: /u` + `[ς]` | parity with pulldown |
| `[a\u{00A0}b]: /u` + `[a b]` | decide and test; CommonMark does not collapse NBSP |
| `[foo]: /u` + `[bar][foo]` | full reference resolves through the map |
| `[foo][bar]` with only `foo` defined | shortcut fallback span; adding `bar` changes it |
| `para\n[foo]: /url` | not a definition (cannot interrupt a paragraph) |
| `> - [q]: /u` + `[q]` | resolves; owner block attributed |
| `[foo]:\r\n\r\n[foo]\r\n` | resolves under CRLF |
| `[a]: /1\n[a]: /2\n[a]` | first wins; removing the first changes the effective epoch |
| `[foo]: /url\n  "title"` + edit title | epoch changes even though the owner block is unchanged |
| unterminated `[foo]:` | no definition, no span |

---

## 3. Span model

### 3.1 The deferred piece

KU-win-005 deferred ancestor-preserving spans: the flat partition loses pairing, delimiter
ownership and payloads (technical review F-TR-003). KU-win-006 makes it more urgent: reference
links now exist but are indistinguishable from inline links in `InlineSpan` - no payload, no
link type, no label range, no definition identity.

### 3.2 Where definitions enter the model

- **Link/image payload.** The node arena should carry:

  ```rust
  enum LinkTarget {
      Inline { dest: String, title: Option<String> },
      Reference {
          label: String,
          label_range: Range<u32>,
          form: RefForm,          // Full, Collapsed, Shortcut
          def: Option<DefId>,
      },
  }

  struct DefId { label: LabelKey, epoch: u64 }
  ```

  `DefId` must not be a `DefinitionMap` index: the map is rebuilt and indices shift.
  `(label, epoch)` is content identity, stable across rebuilds, and lets the UI re-resolve
  through the current map at click/render time instead of caching a stale destination.

- **Reference form matters for marker allocation.** `[foo][bar]` close marker is `][bar]`,
  collapsed is `[]`, shortcut is `]`; inline is `](dest "title")`. pulldown's `LinkType` is
  available on the `Start` event, so the fold can keep it.

- **Definition blocks are block-level decoration, not inline pieces.**
  `BlockKind::ReferenceDefinition` should render as hidden/collapsed (a chip or zero width)
  with the caret still addressable. The inline parse of such a block should be empty; assert
  that as a test.

- **Store the full source range of a definition.** `LinkDef::span` is available at build time
  and then dropped. Multi-line definitions can span blocks; the decoration layer and
  "go to definition" need the whole range, not just the first byte. Add
  `Definition::source_range` and a `DefinitionMap::ranges()` view.

- **Ancestors.** Parent pointers in the node arena give "innermost link at offset" for
  click/hover even when a link is split by nested emphasis, and a style stack for rendering.

### 3.3 Shape (refined from KU-win-005 §1.3)

```rust
struct InlineResult {
    nodes: Vec<InlineNode>,   // block-relative u32 ranges, parent pointers, payload
    pieces: Vec<InlinePiece>, // Open/Close/Content/Leaf; ordered, non-overlapping
    text: Vec<Range<u32>>,     // gaps: plain text, entities, inline HTML, breaks
}
```

Invariants stay as KU-win-005 stated them (sorted, non-overlapping, inside the block; every
`Open` has one `Close`; child pieces inside the parent's content region). The changes now:
offsets are **block-relative** so the hash cache can reuse them; a per-block render map
(`rendered_start, source_start, len, Visible | Hidden | Widget`) is derived from the pieces;
UTF-16 conversion happens at the layout boundary, not inside the model. `InlineKind` should get
`#[non_exhaustive]` now, while the enum is still small.

### 3.4 Cache interaction

The node arena is the cache value. Its reference nodes carry `DefId`s, so the inline cache's
dependency set can be derived from the result itself instead of from callback side effects -
and the two must agree (test: callback-recorded deps == payload-derived deps). That closes the
unresolved-label trap structurally: an unresolved reference is still a node with a label and
`def: None`, which is a dependency.

---

## 4. Performance

### 4.1 The O(n²) trap

`parse_inlines(index, block)` builds the map per call (`inline.rs:101-104`). On the fixture
(~27K blocks) at 13-30 ms per map build, a loop over all blocks is minutes. The bench does not
see it because it uses prebuilt maps (`bench.rs:207`, `225-229`). Fix: remove the convenience or
make it context-based; if kept, document and measure the complexity.

### 4.2 Rebuild vs reuse

- Full map rebuild: one pulldown parse + full text copy, same order as `parse_ms`
  (29.5 ms on the fixture this run).
- Gated rebuild: zero for prose edits.
- Cache hit: hash lookup + a few integer compares, no parsing.
- Inline parse: 0.41 ms p50 for the 200-block stratified sample this run (~0.002 ms/block,
  ~55 ms extrapolated to the full fixture). A 100-block viewport is ~0.2 ms.

### 4.3 Metrics to add

| Metric | Sample |
|---|---|
| `definition_map_build_ms` | full fixture, cold |
| `definition_map_rebuild_gated_ms` | edit far from definitions (expected ~0) |
| `inline_parse_viewport_ms` | 100 blocks around the midpoint, cold |
| `inline_cache_hit_ms` | same viewport, warm |
| `inline_parse_defs_heavy_ms` | generated doc where every third block is a definition |
| `inline_parse_refs_ms` | the reference section repeated to N references |
| allocations/block | counting allocator in the bench |

Keep the variance gate; do not compare against pre-KU-win-006 baselines (the metric set
changed).

### 4.4 Micro-optimizations

- `normalize_label` allocates per callback invocation; with `LabelKey` this happens only on
  cache misses if labels are pre-normalized.
- The callback clones destination/title per resolved reference (`CowStr::from(String)`). It
  cannot borrow from the map because the callback's lifetime is tied to the input, not to the
  map; accept it, or move to `Arc<str>` payloads in the decoration model.
- Reuse scratch buffers across blocks (KU-win-005 §4.2) once the cache makes misses rare;
  caching is the bigger win, so do it first.

---

## 5. Next units

Scores are relative within this program (5 = highest). Value is impact per unit of effort.

| Rank | Unit | Scope | Impact | Effort | Risk | Value | Depends on |
|---:|---|---|---:|---:|---:|---|---|
| 1 | **Inline cache + InlineContext** | hash-keyed cache, per-label deps, block-relative values, gated definition rebuild, `EditSummary`/`revision`, `block_at` | 4 | 2 | 2 | high | - |
| 2 | **Decoration model v1** | node arena + piece roles + payloads (incl. `DefId`), marker allocation, render map, refdef block decoration | 5 | 3 | 3 | med-high | 1 for link payload |
| 3 | **Viewport layout cache + UTF-16 mapping** | layout cache keyed by `(hash, width, font, dpi, theme)`, height summary tree, `block_at`, byte<->UTF-16 at the boundary | 5 | 4 | 4 | med | 2 for inline runs; block-level can start now |
| 4 | Inline conformance + fuzz lane (side lane) | spec corpus projection, proptest, cargo-fuzz, mutation, Unicode label parity | 3 | 2 | 1 | high | - |
| 5 | Content segments + per-line prefix map | `content_segments(block)`, line prefix/marker ranges, document<->content source map | 4 | 2 | 2 | high | - |
| 6 | Kern inline extensions | math `$...$`, wikilinks, later | 3 | 3 | 2 | med | 2 |

### 5.1 Recommended next two

1. **Inline cache + InlineContext (rank 1).** It is small, removes the O(n²) trap, and is the
   substrate the viewport unit needs (a viewport without cache hits is just a smaller full
   parse). Fold in the gated definition rebuild, `EditSummary`, `revision` and `block_at`.
2. **Decoration model v1 (rank 2).** It defines the API that layout, decoration and selection
   consume; without it, layout can only draw plain block text and the definition payloads have
   nowhere to live. Do it after (or with) rank 1 so reference links are decorated correctly
   from day one.

If the program runs two lanes, start **rank 3 (viewport layout + UTF-16)** in the second lane
at block-level content only (headings, paragraphs, code, tables at fixed row height); it is
independent of inline details until rank 2 lands. **Rank 4** is a side lane, not a unit slot.

### 5.2 Cheap items to absorb into the next unit

In order of value:

1. Remove or context-ify `parse_inlines` (the O(n²) trap).
2. `LabelKey` + the pulldown normalization parity test.
3. Record unresolved labels as cache dependencies (or fix it structurally with node payloads).
4. `BlockIndex::{revision, block_at}` and `apply_edit -> EditSummary`.
5. `Definition::source_range` + owner re-attribution by source offset.
6. Destination-aware differential oracle (resolution capture).
7. `#[non_exhaustive]` on `InlineKind`.
8. Bench: `definition_map_build_ms`, cache hit/miss metrics, definitions-heavy sample.
