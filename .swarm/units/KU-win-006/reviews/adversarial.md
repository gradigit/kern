# KU-win-006 adversarial review - definition map + cross-block reference links

| | |
|---|---|
| Unit | KU-win-006 (document-scoped `DefinitionMap` + cross-block reference links) |
| Review type | adversarial |
| Repo | `~/Projects/kern` (working tree, KU-win-006 changes uncommitted) |
| Sources read | `windows/crates/kern-core/src/{definitions.rs,inline.rs,block_index.rs,buffer.rs}`, `windows/crates/kern-core/tests/reference_links.rs`, `windows/crates/kern-bench/src/{bench.rs,main.rs,env.rs}`, `.swarm/units/KU-win-006/{brief.md,plan.md,build/report.md}`, and `pulldown-cmark 0.13.6` `parse.rs`/`linklabel.rs` from the cargo registry |
| Probe | `.swarm/scratch/KU-win-006/adversarial-probe` (own cargo project, path dependency on the repo crate; bins `main` = differential, `analyze` = per-document dump, `invariants` = span/attribution/epoch/perf, `dup` = normalization precedence, `epoch` = invalidation edges, `pathological` = panic sweep) |
| Baseline suite | `cd windows && cargo test -p kern-core --test reference_links` - 8/8 pass |
| Rule for the verdict | S1/S2 finding open -> **fail**; only S3/S4 -> pass-with-findings |
| Verdict | **fail** - driven by F-AR-001 |

## Summary

The resolution machinery itself is sound: across 128 hand-picked documents and 2,000 seeded
fuzz documents the differential found no offset, ordering or overlap failures, and an
invariant sweep over 513 documents kept every span inside its block, on char boundaries,
ordered and non-overlapping; all four reference forms resolve; missing references produce no
span; definitions in blockquotes/lists are document-scoped; no panic on 100k-deep nesting,
100k-char titles or 200k-char labels.

What breaks reference resolution is the **seam between `BlockIndex` block boundaries and
pulldown-cmark's own block structure**. The block index splits paragraphs where pulldown does
not (a one-line `ReferenceDefinition` block followed by its title continuation; a heuristic
`[x] [y]: ...` classification; a table closed on a pipe-less line). A fragment parsed alone
can then reinterpret text that the whole-document parse treats as a definition as a
*reference use* (inventing `Link` spans inside definition text - F-AR-001), or hide a use the
whole document resolves (F-AR-002). The unit's own differential test would be the right gate,
but its generator never produces these arrangements.

The remaining findings are the normalization mismatches already hinted at in the report
(F-AR-003), their nondeterministic first-wins consequence (F-AR-004), the quadratic default
entry point (F-AR-005), and two epoch/fingerprint edge cases (F-AR-006).

Counts from the probe:

```
corpus:  128 docs,   9 failing   (5 Unicode-whitespace, 2 case-folding, 2 boundary split)
fuzz:   2000 docs, 204 failing   (every inspected failure is normalization or the boundary split)
invariants: 513 docs, 0 violations
panic sweep: 13 targeted + 7 pathological inputs, 0 panics
reference_links suite: 8/8 pass
```

## Findings

### F-AR-001 - Definition continuation lines are parsed as independent blocks, inventing `Link` spans inside definition text

- **Severity:** S2 (wrong span on valid input vs the unit's whole-document oracle; no crash or data loss)
- **Confidence:** high (two deterministic repros through the public API, root cause visible in the block dump)
- **Location:** `block_index.rs:780-787` (a definition line starts and immediately closes its own block), `block_index.rs:1064-1075` (`is_reference_definition`), `inline.rs:112-124` + `155-173` (fragment parse with the document-wide callback)

**What.** A reference definition may continue past its first line (title on the next line,
`[foo]: /url\n  "title"`). The block scanner closes the `ReferenceDefinition` block at the
first line, so the continuation line becomes a separate `Paragraph` block. Parsed alone, that
fragment no longer starts inside a definition, so any `[label]` token in the continuation is
parsed as a shortcut reference and resolved against the document map - while the
whole-document parse consumes the same text as definition title and emits no link at all.

**Repro 1** (bracket token inside a multi-line title):

```
[foo]: /url
  "see [bar]"

[bar]: /b
```

**Repro 2** (a definition directly after a multi-line title - a common reference-list shape):

```
[foo]: /url
  "title"
[bar]: /b
```

**Evidence** (`analyze` bin; whole-document pulldown is the oracle):

```
DOC "[foo]: /url\n  \"see [bar]\"\n\n[bar]: /b\n"
  #0 kind=ReferenceDefinition chars=0..12  "[foo]: /url\n"
  #1 kind=Paragraph           chars=12..26 "  \"see [bar]\"\n"
  #2 kind=ReferenceDefinition chars=27..37 "[bar]: /b\n"
  whole-document link/image constructs:
     (none)
  per-block link/image spans:
     block #1: "[bar]" InlineSpan { kind: Link, range: 19..24 }

DOC "[foo]: /url\n  \"title\"\n[bar]: /b\n"
  #0 kind=ReferenceDefinition chars=0..12  "[foo]: /url\n"
  #1 kind=Paragraph           chars=12..32 "  \"title\"\n[bar]: /b\n"
  whole-document link/image constructs:
     (none)
  per-block link/image spans:
     block #1: "[bar]" InlineSpan { kind: Link, range: 22..27 }
```

**Expected vs actual.**

- Expected: no `Link`/`Image` span covers any part of a reference definition's source text - the whole-document parse emits none, and the definition is not rendered content.
- Actual: `Link` spans over the definition's own label (`[bar]` in `[bar]: /b`) and over a bracketed token inside its title (`[bar]` in `"see [bar]"`).

**Why the seeded differential test misses it.** `reference_links.rs:285-346`
(`generate_document`) emits multi-line titles only as the fixed string
`"\n  \"multi-line title\""` (no bracket token) and always terminates a definition with a
blank line, so the continuation fragment never contains a reference-like token or a second
definition. `assert_matches_whole_document` would flag it immediately if it did.

**Fix.** Make block boundaries respect pulldown's definition extent, then add regressions:

- Preferred: do not classify `[label]: ...` as a block separate from an open paragraph - keep definitions inside the paragraph block, as pulldown does (the scanner currently closes the paragraph and opens a one-line block at `block_index.rs:780-787`).
- Or extend the `ReferenceDefinition` block through title/destination continuation lines while pulldown still considers them part of the definition.
- Defense in depth: when folding a fragment's spans, drop a resolved `Link`/`Image` span that lies inside any whole-document definition span (the map already knows the spans; `Definition` does not carry them today, so this needs a span field).
- Add both repros to `reference_links.rs` (a bracketed multi-line title, and `[a]: /url\n  "t"\n[b]: /b`).

### F-AR-002 - Block/pulldown boundary disagreement hides links in two more arrangements

- **Severity:** S2 (missing span vs the whole-document oracle on valid input)
- **Confidence:** high (deterministic repros)
- **Location:** `block_index.rs:647-655` (table continues only while the line contains `|`), `block_index.rs:1064-1075` (`is_reference_definition` accepts `[b] [c]: /x`)

**What.** Two boundary cases produce a fragment that starts with `[label]: ...` and is parsed
standalone as a definition, while the whole document treats the same `[label]` as a shortcut
use:

1. **Table continuation.** pulldown keeps a table open over a pipe-less line (the line becomes row content); `BlockIndex` closes the table because the line has no `|`. The line becomes a standalone `ReferenceDefinition` block -> no span, while the document parse has a link in that table row.
2. **Heuristic definition split.** `[b] [c]: /x` is classified as a `ReferenceDefinition` block even though pulldown does not treat it as a definition. The next line `[a]: /second` starts a new fragment that standalone parses as a definition, hiding the `[a]` shortcut use the whole document sees.

**Repro 1:**

```
[a]: /url

| x |
|---|
[a]: /url
```

**Repro 2:**

```
[a]: /url

[b] [c]: /x
[a]: /second
```

**Evidence** (`analyze` bin):

```
DOC "[a]: /url\n\n| x |\n|---|\n[a]: /url\n"
  #1 kind=Table               chars=11..23 "| x |\n|---|\n"
  #2 kind=ReferenceDefinition chars=23..33 "[a]: /url\n"
  whole-document link/image constructs:
     "[a]" InlineSpan { kind: Link, range: 23..26 }
  per-block link/image spans:
     (none)

DOC "[a]: /url\n\n[b] [c]: /x\n[a]: /second\n"
  #1 kind=ReferenceDefinition chars=11..23 "[b] [c]: /x\n"
  #2 kind=ReferenceDefinition chars=23..36 "[a]: /second\n"
  whole-document link/image constructs:
     "[a]" InlineSpan { kind: Link, range: 23..26 }
  per-block link/image spans:
     (none)
```

**Expected vs actual.** Expected: the block pass resolves the same reference constructs the whole-document pass resolves (this is exactly the differential test's own criterion). Actual: the `[a]` link is silently absent; a renderer would show plain text.

**Fix.** Align the block model with pulldown: end a table only at a blank line or a real block start (not at a missing `|`), and make `is_reference_definition` at least as strict as pulldown's definition grammar (or stop using it to split paragraphs). Add both patterns to the differential generator and assert the number of skipped cross-block constructs is zero (`reference_links.rs:371-374` currently skips silently).

### F-AR-003 - Label normalization is not CommonMark/pulldown normalization: wrong spans in both directions

- **Severity:** S3 (exotic labels; wrong span either way)
- **Confidence:** high (matrix of reproducible pairs)
- **Location:** `definitions.rs:34-43` (`normalize_label`), `definitions.rs:27-33` (doc claim), `definitions.rs:117-123`, `definitions.rs:156-158`

**What.** `split_whitespace` collapses every Unicode whitespace character, but pulldown-cmark (like CommonMark) collapses only ASCII spaces/tabs/line endings. `char::to_lowercase` is not Unicode full case folding, which is what pulldown's `UniCase` does. The map and the callback lookup both use the approximate normalization, so equivalence classes differ from the document parser.

**Evidence** (whole-document pulldown is the oracle; `[def]: /url` + use):

```
[a\u{A0}b]: /url   + [a b]        whole=[]      per-block=[Link]   (invented)
[a b]: /url        + [a\u{A0}b]   whole=[]      per-block=[Link]   (invented)
[a\u{2003}b]: /url + [a b]        whole=[]      per-block=[Link]   (invented)
[Σ]: /url          + [ς]          whole=[Link]  per-block=[]       (missed)
[Σ]: /url          + [σ]          whole=[Link]  per-block=[Link]   (ok)
[ß]: /url          + [SS]         whole=[Link]  per-block=[]       (missed)
[ẞ]: /url          + [ß]          whole=[]      per-block=[Link]   (invented)
```

The NBSP cases also reproduce with CRLF (`[a\u{A0}b]: /url\r\n\r\n[a b]\r\n`).

**Expected vs actual.** Expected (CommonMark): trim and collapse ASCII whitespace, then Unicode case fold - matching the document parser. Actual: Unicode-whitespace collapse (over-matching) and simple lowercasing (under-matching). The doc at `definitions.rs:27-33` says the implementation "follows CommonMark's label normalization" and that it differs from pulldown "only for a few Unicode special cases (for example `ẞ` vs `ß`)"; the measured divergences are whitespace-class (NBSP/U+2003) and full-folding (`ß`/`SS`, `Σ`/`ς`), and they produce wrong spans, not just a matching nuance.

**Fix.** Key the map by pulldown's already-normalized `RefDefs` label and resolve the callback by exact match on `link.reference` (also already normalized by pulldown's scanner); for the public `get(raw_label)`, implement CommonMark normalization with ASCII-whitespace collapse + `unicase` folding (already in the lockfile), or document it as approximate. Add NBSP, `Σ`/`ς` and `ß`/`SS` labels to the differential generator.

### F-AR-004 - `DefinitionMap` is nondeterministic when raw labels collide after normalization

- **Severity:** S3 (same document yields different destination/epoch/fingerprint)
- **Confidence:** high
- **Location:** `definitions.rs:117-123` (first-wins check while iterating `RefDefs`, a `HashMap` with randomized order)

**What.** When two pulldown-distinct labels normalize to the same key (F-AR-003: NBSP vs space, `ẞ` vs `ß`), the `contains_key` guard keeps whichever the `HashMap` iteration yields first. `std::collections::HashMap` iteration order is randomized per map, so the surviving definition varies.

**Evidence** (`dup` bin, 50 fresh `DefinitionMap::from_text` builds per process, 4 process runs):

```
doc="[a b]: /first\n[a\u{a0}b]: /second\n"
  distinct results: { "a b" -> "/first",  "a b" -> "/second" }
doc="[a\u{2003}b]: /first\n[a b]: /second\n"
  distinct results: { "a b" -> "/first",  "a b" -> "/second" }
doc="[ẞ]: /sharp\n[ß]: /eszett\n"
  distinct results: { "ß" -> "/sharp" }
```

**Expected vs actual.** Expected: one deterministic map for a given document (the `fingerprint` is meant to be a cache key). Actual: two different destinations, epochs and fingerprints for the same input, depending on hash order.

**Fix.** Insert in document order (`span.start`) instead of `HashMap` order, or re-key by pulldown's own label so the collision disappears (preferred, same fix as F-AR-003).

### F-AR-005 - `parse_inlines` rebuilds the whole-document map per block: quadratic in blocks

- **Severity:** S3 (performance; documented, no correctness impact)
- **Confidence:** high (measured)
- **Location:** `inline.rs:101-104` (`parse_inlines` calls `DefinitionMap::from_index` every call), `inline.rs:126-130` (same trap as a `BlockIndex` method), `definitions.rs:109-112` (full text copy + full pulldown parse)

**What.** The default public entry point pays a whole-document parse and a full text copy per block. Over a document that is O(blocks x document) instead of O(document). The bench and tests use `parse_inlines_with`, so the bench never measures the rebuild; `parse_inlines` also builds the map before the out-of-range block check.

**Evidence** (`invariants` bin, whole-document sweeps through both APIs; fixture sizes from `test-fixtures/`):

```
stress-test.md          8,714 bytes    151 blocks   sweep rebuild=36.8ms  shared=1.0ms    ratio=36x
ultimate-stress-test.md 112,908 bytes  593 blocks   sweep rebuild=1.368s  shared=10.0ms   ratio=137x
mega-stress-test.md     588,374 bytes 6,682 blocks  one map build=14.6ms -> ~102s projected vs ~69ms shared (~1400x)
```

4x the blocks (151 -> 593) costs 37x the time, i.e. the expected quadratic growth.

**Expected vs actual.** Expected: a renderer looping over blocks pays one map build per document (the design's own intent, `inline.rs:37-38`). Actual: one per block unless the caller knows to switch APIs.

**Fix.** Make the cached path the primary API: a `Document`/`InlineContext` owning `BlockIndex` + `DefinitionMap` (rebuild on edit), or a `OnceCell<DefinitionMap>` inside `BlockIndex` reset by `apply_edit`. Keep `parse_inlines` only as an explicitly documented convenience, and add a test that both paths return identical spans.

### F-AR-006 - Epoch/fingerprint contract over-claims: identical duplicate removal and empty title are invisible

- **Severity:** S4 (version-tag accuracy; resolution output unchanged)
- **Confidence:** high
- **Location:** `definitions.rs:63-74` (epoch doc), `definitions.rs:182-190` (fingerprint doc), `definitions.rs:205-217`, `definitions.rs:220-233`

**What.** Two transitions change a `Definition`'s own fields without changing its epoch or the map fingerprint:

1. **Identical duplicate removed.** `[a]: /url\n\n[a]: /url\n\n[a]\n`: deleting the first definition makes the second effective, and its `block_id` changes (0 -> 1), but label/destination/title and the block's content hash are identical, so `epoch("a")` and `fingerprint()` are unchanged. The doc says the epoch changes on "the removal of an earlier duplicate that makes another definition effective".
2. **Empty title vs no title.** `[a]: /url` has `title: None`, `[a]: /url ""` has `title: Some("")`; both hash to the same epoch (`0x6748aeeb5d102252`) and fingerprint (`0x8074dbc47c176c12`). The doc says two maps have the same fingerprint "exactly when their definitions agree", but the `Definition`s are not equal (derived `PartialEq` includes `title`).

**Evidence** (`epoch` bin):

```
before: Definition { destination: "/url", title: None, block_index: Some(0), block_id: Some(0), epoch: 6386838575771085364 }
after:  Definition { destination: "/url", title: None, block_index: Some(0), block_id: Some(1), epoch: 6386838575771085364 }
epoch equal=true fingerprint equal=true
"[a]: /url\n":      title=None      epoch=6748aeeb5d102252 fingerprint=8074dbc47c176c12
"[a]: /url \"\"\n": title=Some("")  epoch=6748aeeb5d102252 fingerprint=8074dbc47c176c12
```

**Expected vs actual.** Expected: epoch/fingerprint distinguish every observable change of the effective definition (or the docs say they are resolution-identity, not `Definition` identity). Actual: a cache keyed on the epoch can keep a stale `block_id` or title.

**Fix.** Include `block_id` (or the definition's source span start) and an explicit `title.is_some()` marker in the epoch/fingerprint encoding, or narrow the docs to "same epoch means the same label/destination/title".

## What held up

- **Span invariants.** 513 documents (targeted + seeded fuzz, ASCII, unicode `é中🙂`, CRLF, tabs, containers) x both entry points: every span non-empty, ordered, non-overlapping, inside its block's byte range, on document char boundaries. 0 violations. Multi-byte and CRLF offset mapping is correct.
- **Reference forms.** Full `[text][ref]`, collapsed `[ref][]`, shortcut `[ref]`, image `![alt][ref]` and `![ref]` all resolve to the exact construct range; `[ref][missing]` and unknown labels produce no span; `[foo] [bar]` and `[foo](url)` precedence match the document parser; reference-like text in code spans, fenced code, indented code and HTML blocks is not resolved.
- **Definitions are document-scoped.** Definition before and after use, in blockquotes, in list items, multi-line destination/title forms, duplicate labels (first wins), case/ASCII-whitespace variants, and escaped `]` labels all behave like the whole-document parse for ASCII labels.
- **Incremental invalidation.** Rename a definition label -> dependent spans disappear; retarget the destination -> epoch and fingerprint change, span survives; edit a title continuation block -> epoch changes; unrelated edit -> epoch and fingerprint unchanged; a different duplicate becoming effective -> epoch changes. Only the identical-duplicate case is F-AR-006.
- **Robustness.** No panic on 100k open brackets, 100k nested brackets, 100k-char titles, 200k-char labels, 5,000 definitions, malformed definitions, unterminated `[`, or empty labels. Huge labels are rejected by pulldown's 1,000-codepoint limit and simply do not resolve.
- **Bench coverage.** `inline_parse_ms` now includes a fixed reference section exercising all four forms plus a missing one, with definitions in separate blocks; `reference_section_exercises_reference_resolution` asserts 5 links + 2 images. The map is prebuilt outside the timer, which is the right unit for resolution but hides F-AR-005.

## Verdict

**fail.** The document-scoped map and the broken-link-callback design are correct, and ordinary reference resolution is solid (no offset, ordering, panic or invalidation failures beyond the noted edges). But F-AR-001 produces `Link` spans over reference-definition text that the whole-document parse does not produce, on valid and plausible Markdown - a direct violation of the unit's own whole-document-equivalence claim - and F-AR-002 hides links the document parser resolves. Both are boundary-alignment bugs between `BlockIndex` and pulldown, both are in the unit's file scope, and both are invisible to the current differential generator. F-AR-003/F-AR-004 are the normalization issues the report only partly acknowledges; F-AR-005 and F-AR-006 are documented-cost and contract nits. If F-AR-001 is accepted as a documented limitation instead of fixed, the verdict downgrades to pass-with-findings.
