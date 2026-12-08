# Technical review - KU-win-006 (document-scoped DefinitionMap + cross-block reference links)

| | |
|---|---|
| Unit | KU-win-006 |
| Reviewer | technical subagent |
| Date | 2026-12-07 |
| Repo / commit | `~/Projects/kern` at `f89612c` (HEAD of KU-win-005; the unit's changes are uncommitted) |
| Verdict | **Accept with follow-ups** - the resolution mechanism is correct, but F-TR-001 and F-TR-002 should be fixed before a renderer consumes the API |

Reviewed files (sha256):

```
d631d0fe...  windows/crates/kern-core/src/definitions.rs
c81d3b66...  windows/crates/kern-core/src/inline.rs
ef3c8820...  windows/crates/kern-core/src/block_index.rs
c4348936...  windows/crates/kern-core/src/buffer.rs
e78a85cf...  windows/crates/kern-core/src/lib.rs
30d57e7b...  windows/crates/kern-core/tests/reference_links.rs
6c44cd39...  windows/crates/kern-bench/src/bench.rs
```

**Method.** Read the sources, tests, bench, brief/plan/build report, and the
relevant `pulldown-cmark 0.13.6` internals (`parse.rs`, `firstpass.rs`,
`linklabel.rs`) in the cargo registry. Ran `cargo test` (163 passed),
`cargo clippy -p kern-core --all-targets -- -D warnings` (clean),
`cargo fmt --check` (clean) and `kern-bench -- --runs 3 --warmup 1`
(`inline_parse_ms` p50 0.435 ms, variance gate PASS on this run). Drove the
public API from a scratch harness (`.swarm/scratch/KU-win-006/review-exp`, path
dependency on the repo crate) for the complexity measurement and the
normalization probes, and ran the seeded differential test against a scratch
copy of the crate with `DefinitionMap::get` sabotaged
(`.swarm/scratch/KU-win-006/review-sabotage`). No repo files were modified.

**Severity scale used here.** High = violates the unit's documented core
invariant on ordinary Markdown. Medium = functional gap or API limitation a
consumer will hit. Low = documentation, measurement or coverage issue, not a
correctness claim.

## Design assessment (the brief's open questions)

- **DefinitionMap location.** Keeping it outside `BlockIndex` is the right
  layering call (the index is a block structure; definitions are an inline
  concern built from a different parser), but the current contract is
  incomplete: the default per-block entry point rebuilds it on every call, which
  is quadratic (F-TR-001). A document-level owner - a `Document`/`InlineContext`
  wrapping `BlockIndex` + a cached `DefinitionMap` - is the cleanest fix. Putting
  the cache inside `BlockIndex` via `std::cell::OnceCell` (reset in
  `apply_edit`) is a cheap alternative if the layering is acceptable.
- **First-wins.** Correct rule, but it is already enforced by pulldown
  (`firstpass.rs:380`, `entry(..).or_insert(..)`); the explicit `contains_key`
  check in `DefinitionMap::build` only fires when our normalization aliases two
  pulldown labels, and then HashMap iteration order decides the winner. That is
  a nondeterministic branch, not a safety net (F-TR-002).
- **Normalization.** `normalize_label` is a reasonable approximation but not
  CommonMark normalization: `split_whitespace` treats all Unicode whitespace
  (e.g. NBSP) as collapsible, and `to_lowercase` is not Unicode case folding.
  This is observable as wrong spans, not only a matching nuance (F-TR-002).
- **Epoch / fingerprint.** Sound, content-derived design with no mutable
  carry-over: unshadowing a duplicate changes the epoch, unrelated text does
  not, and `fingerprint` deliberately excludes block attribution so it is a
  construction-independent identity. `epoch` includes the owning block hash,
  which over-invalidates when unrelated text in that block changes - safe and
  documented. Nit: the `label\0dest\0title\0` encoding cannot distinguish
  `title: None` from `title: Some("")`, so "same fingerprint exactly when the
  definitions agree" is marginally too strong; resolution output is identical
  either way.
- **Block attribution via `LinkDef::span`.** Sound and conservative. Using only
  `span.start` can attribute a multi-line definition to the paragraph block
  holding its first line (report documents this), but a false invalidation miss
  is not possible: anything on continuation lines that affects resolution
  (destination, title) is hashed into the epoch directly.
- **Broken-link callback instead of a synthetic prelude.** The right choice.
  The callback supplies only URL/title; the emitted `Link`/`Image` event range
  comes from pulldown's tree item for the original source, so there is no
  offset remapping and no synthetic text that could leak spans. The residual
  risk is exactly the normalization aliasing of F-TR-002.

## Findings

### F-TR-001 - `parse_inlines` rebuilds the whole-document map per block: quadratic in blocks (Medium, confidence high)

**Evidence.** `inline.rs:101-104` (`parse_inlines` calls `DefinitionMap::from_index` on
every invocation), `definitions.rs:109-112` (`from_index` copies the whole text and runs a
full pulldown parse), `inline.rs:126-130` (the same trap as a `BlockIndex` convenience
method). Docs acknowledge O(document) at `inline.rs:98-100`, but the default entry point
is still the quadratic one.

**Expected vs actual.** Expected for a full pass over a document: O(blocks) inline work
with one map. Actual: O(blocks x document). Measured (scratch harness, stress-test fixture
repeated k times, all blocks parsed):

```
k  blocks  parse_inlines_ms  parse_inlines_with_ms
1     151             2.951                   0.214
2     302            24.804                   0.231
4     604           106.582                   0.693
8    1208           214.561                   0.996
16   2416           790.419                   1.805
```

16x the blocks costs 268x the time (quadratic; pure k^2 would be 256x) and 440x the
shared-map path. Extrapolating to the 3.7 MB benchmark fixture (~27k blocks) gives
minutes per full pass. `parse_inlines` also builds the map before the out-of-range check
(`inline.rs:117-119`), so even an invalid block index pays a full document parse.

**Fix.** Make a cached map the primary API: (a) add `parse_all_inlines(&BlockIndex)` and a
`Document`/`InlineContext` owning `BlockIndex` + `DefinitionMap` (rebuild on edit); or
(b) store `OnceCell<DefinitionMap>` in `BlockIndex` with `definitions(&self)` and reset it
in `apply_edit`; or (c) keep the map external but rename/document `parse_inlines` as
"rebuilds the map" and add a regression test that the two paths agree. (a) preserves the
current layering best.

### F-TR-002 - Label normalization diverges from CommonMark: wrong spans in both directions plus nondeterministic precedence (Medium, confidence high)

**Evidence.** `definitions.rs:34-43` (`normalize_label`: `split_whitespace` + `to_lowercase`),
`definitions.rs:27-33` (claims to follow CommonMark), `definitions.rs:117-123` (iterate
`RefDefs`, skip colliding keys), `definitions.rs:156-158` (`get` re-normalizes).
pulldown-cmark 0.13.6: `parse.rs:2043` (`RefDefs` is a `HashMap`), `firstpass.rs:380`
(first-wins via `or_insert`), `linklabel.rs:90-118` (only ASCII whitespace is collapsed),
`linklabel.rs:34` (matching via `UniCase` case folding).

**Mechanism.** Our key aliases labels pulldown keeps distinct (Unicode whitespace such as
NBSP is collapsed by `split_whitespace` but not by pulldown) and fails to alias labels
pulldown matches (case folding: `Σ`/`ς`). Since the callback looks up with our
normalization, a use can resolve that the document parse says is undefined (invented
span) or fail to resolve one that is defined (missed span). When two raw pulldown labels
alias, insertion order comes from the HashMap's randomized iteration, so the same
document can produce different destinations, epochs and fingerprints across builds.

**Expected vs actual** (scratch harness; whole-document pulldown is the oracle):

```
[a\u{a0}b]: /url  + use [a b]      whole=[]      per_block=[18..23]  (invented Link)
[a b]: /url       + use [a\u{a0}b] whole=[]      per_block=[17..23]  (invented Link)
[Σ]: /url         + use [ς]        whole=[link]  per_block=[]       (missed Link)
[ẞ]: /url         + use [ß]        whole=[link]  per_block=[link]   (agree)

both [a b]: /space and [a\u{a0}b]: /nbsp defined:
DefinitionMap::get("a b") over 200 fresh builds = {"/space": 112, "/nbsp": 88}
```

The last line is the nondeterminism: the same document yields either definition.

**Why the tests miss it.** `reference_links.rs:231` uses ASCII labels only, and the
differential test compares span ranges, never destinations.

**Fix.** (1) Key the map by pulldown's already-normalized label (`RefDefs::iter` key) and
resolve the callback by exact match on `link.reference` (also already normalized by
pulldown) - this removes double normalization and makes precedence exactly pulldown's.
(2) For the public `get(raw_label)`, implement CommonMark normalization (trim + collapse
ASCII whitespace, Unicode case fold; `unicase` is already in the lockfile via
pulldown-cmark) or document it as approximate. (3) If re-keying remains, insert
definitions sorted by `span.start` so first-wins is document order, never HashMap order.
(4) Add NBSP and `Σ`/`ς` labels, and a both-defined duplicate, to the differential
generator; compare destinations as well as ranges.

### F-TR-003 - The normalization limitation in the report is inaccurate and incomplete (Low, confidence high)

**Evidence.** `report.md:143-145` ("They agree for ASCII and differ only for exotic
Unicode labels (ẞ/ß)"); measured behavior from F-TR-002.

**Expected vs actual.** Expected: a limitation statement matching the implementation.
Actual: `ẞ`/`ß` agree (both resolve); the real divergences are Unicode whitespace (NBSP)
and case-folding pairs (`Σ`/`ς`), and their consequence is invented/missed spans plus
nondeterministic precedence, not merely a matching difference.

**Fix.** Update after F-TR-002; if the approximation is kept, state that it can both
over- and under-resolve relative to the document parser and that precedence can be
nondeterministic for aliasing labels.

### F-TR-004 - The bench's reference section is narrower than its comment claims, and the map-build cost is unmeasured (Low, confidence high)

**Evidence.** `bench.rs:35-49` (comment says "definitions in containers"; `REFERENCE_SECTION`
defines both labels at top level and only puts *uses* inside `>`/`-`), `bench.rs:277-304`
(the metric prebuilds both maps outside the timer), `bench.rs:597-617` (the test counts
links/images but does not assert that `[missing][nowhere]` stays plain text).

**Expected vs actual.** Expected from the comment: a definition inside a container.
Actual: none. Also, because the map is cached outside the timed region, `inline_parse_ms`
measures resolution only - the O(document) rebuild that F-TR-001 is about never appears
in the bench. Adding the fixed reference section to `inline_parse_ms` also changes the
metric's meaning relative to KU-win-005 (no stored baseline: `baseline = none`), so its
absolute value is not comparable across units.

**Fix.** Move or add one definition into the quote/list section (or correct the comment);
assert no span covers `[missing][nowhere]`; either note the metric change explicitly or
add a cheap `definition_map_ms` metric for one `from_index` call so the build cost is
visible. The batch-mean methodology, warmup, `black_box` and equivalence checks are
sound - this is a representativeness note.

### F-TR-005 - The seeded differential test is effective against the implementation but not independent of pulldown, and has generator gaps (Low, confidence high)

**Evidence.** `reference_links.rs:231` (ASCII labels), `reference_links.rs:285-346`
(definitions only at top level; containers hold uses only), `reference_links.rs:371-374`
(constructs spanning a block boundary are silently skipped), `reference_links.rs:414-426`
(seeded driver).

**Assessment.** The oracle is a whole-document pulldown parse - the same library the
implementation uses to collect definitions - so it validates the cross-block composition,
offset mapping and callback wiring (which is our code), not CommonMark conformance. That
is acceptable given pulldown is the project's oracle dependency, but it should be stated.
The tiling assertion in both directions plus the non-vacuity count is well designed: I
confirmed the report's sabotage claim by copying the crate to scratch and making
`DefinitionMap::get` return `None` - 7 of 8 integration tests fail, including the seeded
test at `reference_links.rs:391` ("construct ... not fully tiled"). Skipped cross-block
constructs are never counted, so a regression that splits constructs across blocks could
hide.

**Fix.** Add non-ASCII labels (F-TR-002), emit definitions inside quote/list items, and
assert the number of skipped cross-block constructs is zero (or a small bound). A handful
of pinned CommonMark spec examples with expected link ranges would give a second,
pulldown-independent oracle.

### F-TR-006 - Module docs overstate block attribution (Low, confidence high)

**Evidence.** `definitions.rs:13-14` ("attributed back to the Block containing the
definition's source range") vs `definitions.rs:124` and `definitions.rs:194-202`
(attribution uses only `span.start`); `Definition::block_index`'s own doc
(`definitions.rs:53-59`) is accurate.

**Expected vs actual.** Expected: docs say the block containing the definition's first
byte, and that a multi-line definition may be attributed to the paragraph block holding
its first line. Actual: the module claims the whole source range. The build report
discloses this (`report.md:149-152`), but the module doc is what a consumer reads.

**Fix.** Reword the module doc; no code change needed (the attribution is conservative,
not wrong).

## Strengths

- **The right architecture for the problem.** Using pulldown's own reference table
  (`Parser::reference_definitions()`) instead of hand-rolling a CommonMark definition
  parser means multi-line definitions, titles, containers and precedence are exactly the
  parser's semantics; and the broken-link callback avoids approach B's synthetic prelude
  entirely, so there is no offset remapping to get wrong. The emitted `Link`/`Image`
  ranges come from the original tree item, which the tiling differential confirms.
- **Epoch/fingerprint are well designed.** Content-derived version tags (no mutable
  counter state), fingerprint independent of attribution, epoch sensitive to
  unshadowing a duplicate, and documented as equality-only. This is a sound basis for a
  future span cache keyed on `(block content hash, fingerprint)`.
- **Block attribution is sound and conservative.** `byte_to_char` + binary search over
  blocks is correct, and attributing by `span.start` cannot cause a false invalidation
  miss because destination/title are hashed directly.
- **Tests are meaningful despite the gaps.** The differential test checks exact tiling in
  both directions with a non-vacuity threshold, and the sabotage check is real
  (verified). The incremental test covers rename (spans disappear), re-match (spans
  return), retarget (epoch changes, span survives) and unrelated edit (nothing changes).
  Image forms, collapsed/shortcut forms, missing references and multi-line definitions
  all have direct tests.
- **Bench discipline.** Cached maps are the fair choice for a renderer that holds one per
  document; the reference section exercises all four reference forms plus a missing one;
  every metric is still present and `edit_equivalence = ok`. I reproduced
  `inline_parse_ms` p50 = 0.435 ms (report: 0.410 ms) with the variance gate passing on
  my run.
- **Honest reporting.** The report discloses O(document) map builds, conservative
  attribution, block-local duplicate precedence, the metric change and the failed bench
  variance runs. The remaining inaccuracies are F-TR-003 and the bench comment
  (F-TR-004).

## Verdict

**Accept with follow-ups.** The document-scoped definition map and the broken-link
callback approach are the correct design, and the ordinary-Markdown resolution path is
correct and well tested. Two follow-ups matter before consumers arrive: F-TR-001 (the
default per-block API is measured quadratic - fix it before any renderer loops over
blocks) and F-TR-002 (normalization aliasing can invent or miss spans and makes
first-wins nondeterministic - fix it before destinations are rendered). F-TR-003 to
F-TR-006 are documentation and coverage cleanups.
