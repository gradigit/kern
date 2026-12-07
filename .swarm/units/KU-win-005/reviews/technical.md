# Technical review - KU-win-005 (block model v2 + inline spans)

| | |
|---|---|
| Unit | KU-win-005 |
| Reviewer | technical subagent |
| Date | 2026-12-07 |
| Repo / commit | `~/Projects/kern` at `5da14ad` (HEAD of KU-win-004; the unit's changes are uncommitted) |
| Verdict | **fail** - one blocking correctness bug (F-TR-001); the block-model half passes |

Reviewed files (sha256):

```
7648b099...  windows/crates/kern-core/src/inline.rs
fac79da3...  windows/crates/kern-core/src/block_index.rs
a9135869...  windows/crates/kern-core/src/buffer.rs
e9f9be0a...  windows/crates/kern-core/src/parser.rs
ee8a8760...  windows/crates/kern-core/tests/inline_spans.rs
4941c6de...  windows/crates/kern-core/tests/incremental_blocks.rs
4ccab178...  windows/crates/kern-bench/src/bench.rs
```

**Method.** Read the module sources, the unit tests, the brief/plan/build report and
the Windows stack decision. Ran `cargo test` (140 passed), `cargo clippy
--all-targets -- -D warnings` (clean), `cargo fmt --check` (clean), `cargo build
--release` (clean), one `kern-bench` sample, and cross-checked the report's
benchmark numbers against the saved JSON in `.swarm/scratch/KU-win-005/bench/`.
Drove the public API from a scratch harness
(`.swarm/scratch/KU-win-005/review-probe`, path dependency on the repo crate; no
repo files touched) that exercises golden constructs, reference links, container
offset mapping, hash behavior, the full fixture span census, and two randomized
fuzzes (200k invariant checks, 500k construct-range tiling checks).

**Severity scale used here.** High = violates the unit's documented core
invariant on ordinary Markdown. Medium = functional gap or API limitation a
consumer will hit. Low = documentation, measurement or coverage issue, not a
correctness claim.

## Findings

### F-TR-001 - Autolink frames are never popped, which breaks the non-overlap invariant (High, confidence high)

**Location.** `inline.rs:208-213` (`start_kind` maps an autolink `Link` to
`InlineKind::Autolink`), `inline.rs:219-228` (`end_kind` maps `TagEnd::Link` to
`InlineKind::Link`), `inline.rs:133-135` (End handler), `inline.rs:275-279`
(`pop_frame` matches by kind), invariant claimed at `inline.rs:11-12` and
`inline.rs:18-20`.

**Mechanism.** An autolink is pushed as a frame of kind `Autolink`, but its
`End(Link)` event is looked up as kind `Link`. `pop_frame` finds no match and
leaves the autolink on the stack. Every later top-level construct in the block is
then pushed as a *child of the autolink*, and `innermost_frame`
(`inline.rs:282-297`) refuses to descend into the autolink for ranges it does not
contain. An escape inside such a construct is therefore never attached to it:
the construct's span keeps the escape bytes while the escape span is emitted
separately, so the two spans overlap.

**Repro** (verified by the scratch probe; `parse_inlines_in_block` is public):

```rust
let source = r"<https://x> *a\*b*";
// Expected: Emphasis over 12..18 split around the escape, e.g.
//           Emphasis 12..14, Escape 14..16, Emphasis 16..18.
// Actual:   Autolink 0..11, Emphasis 12..18, Escape 14..16   <-- overlap
```

The same happens with `<https://x> [a\*b](u)`, `<https://x> ~~a\*b~~` and
`<https://x> <a@b.c> *c\*d*`. A 500k-string fuzz over a Markdown-heavy alphabet
found no other tiling violation once autolinks were removed from the alphabet,
i.e. this is the only frame-stack defect.

**Why the tests miss it.** The fixture happens to contain no block with an
autolink before an escape-bearing construct (0 overlaps over 27,096 blocks), and
the unit tests only parse a lone autolink (`inline.rs:505-514`).

**Fix.** Close `TagEnd::Link` against both `Link` and `Autolink` frames (e.g. a
`end_kinds(&TagEnd) -> &[InlineKind]` and an `rposition` matching any of them, or
store the opening `Tag` discriminant in `Frame` and pop by tag identity). Add the
repro above as a unit test, and extend the fixture fuzz with a generated
autolink+escape mix.

### F-TR-002 - Reference links are never resolved: per-block parsing loses document-global definitions (Medium, confidence high)

**Location.** `inline.rs:81-89` (only the block slice is parsed) and
`inline.rs:114` (`Parser::new_ext`, no reference-definition context);
`InlineKind::Link` is documented as "inline link" at `inline.rs:43`.

**Mechanism.** Link reference definitions are document-global, but the block
index gives each definition its own `ReferenceDefinition` block
(`block_index.rs:776-783`), so a use in another block is parsed in isolation and
stays plain text. Reference, collapsed and shortcut links/images therefore never
produce a `Link`/`Image` span.

**Repro** (scratch probe):

```
"[foo]: https://example.com\n\n[foo] text\n\n[bar][foo]\n\n![img][foo]\n"
block 1 Paragraph  src="[foo] text\n"   spans=[]
block 2 Paragraph  src="[bar][foo]\n"   spans=[]
block 3 Paragraph  src="![img][foo]\n"  spans=[]
```

Expected: `[foo]`, `[bar][foo]` and `![img][foo]` each yield a `Link`/`Image`
span (pulldown treats them as links when the definition is in scope). Actual:
no spans at all. The benchmark fixture contains zero reference links (measured:
`{"link Inline": 14196, "link Autolink": 200, "image Inline": 200}`), so neither
the seeded test nor the span census can catch this.

**Fix.** Build a definition map from the index's `ReferenceDefinition` blocks
(parse each with pulldown and read `Parser::reference_definitions()`, or a small
label/destination reader) and pass it to
`Parser::new_with_broken_link_callback` (available in 0.13.6); cache the map (for
example in a new `InlineParser`/context struct, or in `BlockIndex`) so it is not
rebuilt per block. Add reference/collapsed/shortcut link and image golden tests.

### F-TR-003 - Flat spans attribute each region to one construct only, so a decoration layer loses ancestor styles (Medium, confidence high)

**Location.** `inline.rs:9-25` (span model), `inline.rs:55-62` (`InlineSpan` has
only `kind` and `range`); the build report discloses the limitation at
`report.md:155-159`.

**Mechanism.** A region covered by a nested construct is emitted only for the
innermost construct. For `**a *b* c**` the spans are `Strong 0..4`,
`Emphasis 4..7`, `Strong 7..11`: the `b` region is attributed to Emphasis alone,
so a decoration layer that applies one style per span renders it italic but not
bold, although the document renders it bold italic. Recovering the ancestor
chain requires re-parsing delimiters, and hiding delimiters (`*`, `**`,
backticks, the link destination) requires the same re-parse because a span covers
the whole construct including its delimiters.

**Expected vs actual.** Expected for a WYSIWYG decoration layer: every region is
attributable to all enclosing constructs (or carries an explicit parent/open
flag). Actual: exactly one kind per region, no nesting metadata.

**Fix.** Extend the span (or add a companion API) with `depth`, a parent id, or
`open: bool` delimiter spans; alternatively return a small tree alongside the
flat list. If the flat shape is kept, document explicitly that consumers must
reconstruct nesting from delimiters - and note that the current docs imply the
spans are directly decoration-ready.

### F-TR-004 - `content_hash` documentation says container nesting is excluded, but container markers are hashed (Low, confidence high)

**Location.** `block_index.rs:96-101` ("Document position, block id and
container nesting are not part of the hash"), repeated in `report.md:43-44`;
implementation hashes the full block slice at `block_index.rs:462-473`.

**Expected vs actual.** Expected from the docs: identical text moved into a
quote/list keeps its hash. Actual (scratch probe, FNV-1a of the block slice):

```
"text\n"    -> 6baca648789c851c
"> text\n"  -> c647751b313820fa
"- text\n"  -> 1ecb9744b32776ff
```

The block range starts at the line start, so `> ` / `- ` and continuation-line
markers are part of the hashed bytes. (Position and id are genuinely excluded;
the `content_hash_tracks_content_not_position_or_id` test covers those.)

**Fix.** Correct the wording to "hash of the block's source slice, including
container markers", or hash only the content after container prefixes (more
work, and arguably not desirable - the markers are part of the source). Add a
test pinning the chosen semantics.

### F-TR-005 - `parser.rs` claims autolink literals are enabled, but bare URLs are not autolinked (Low, confidence high; pre-existing)

**Location.** `parser.rs:8-11` ("autolink literals are part of the parser's
default inline behavior"). This is pre-existing from KU-win-001; KU-win-005 only
changed the visibility of `GFM_OPTIONS`.

**Expected vs actual.** Probe: `"https://example.com/path"` produces only
`Start(Paragraph)`, `Text`, `End(Paragraph)` - no link. pulldown-cmark 0.13.6
only assigns `LinkType::Autolink` to `<...>` forms (`scanners.rs:1342`), and
`Options::ENABLE_GFM` covers blockquote tags only. If the sentence means
CommonMark `<...>` autolinks it should say so; if it means GFM bare-URL literals
it is false.

**Fix.** Reword to "angle-bracket autolinks are core CommonMark and always on;
GFM bare-URL autolink literals are not enabled". (`inline.rs`'s
`InlineKind::Autolink` doc is accurate - it only names the `<...>` forms.)

### F-TR-006 - `inline_parse_ms` sample is representative in span density but not in block-type mix, and its absolute value is highly noise-sensitive (Low, confidence high)

**Location.** `bench.rs:24-35` (`INLINE_BLOCKS = 200`, "visible-ish"),
`bench.rs:169-187` (measured loop).

**Measured composition** (scratch probe over the fixture):

- first 200 blocks: 25,399 bytes, 646 spans, leaves
  `{ Paragraph: 104, AtxHeading(1..6): 93, HtmlBlock: 3 }` - **no** fenced code,
  table, list or quote blocks;
- whole fixture: 3,773,839 bytes, 84,076 spans, including 2,160 fenced-code and
  350 table blocks; average block 139 bytes vs 126 in the sample; spans per
  block 3.10 vs 3.23.

So the span density is close, but code blocks (no inline events) and tables
(many cells) are absent from the sample. The reported p50 also varies a lot with
machine load: 0.248 ms in the saved clean run, 0.363 and 0.531 ms in the two
saved noisy runs, and 0.470 ms in my one-run sample at load average 22. The
report honestly discloses the failed variance runs, but the number should be
quoted as a range, not a stable claim.

**Fix.** Document the sample's block-type composition next to the metric (or in
the report), and consider a strided/random sample or a viewport-sized mix that
includes tables and code so the metric tracks a real viewport. This is a
measurement-quality note, not a harness defect: the batch-mean methodology,
warmup, `black_box` and equivalence checks are sound.

**Performance observations.** Per block, `parse_inlines` allocates the block
slice string (`buffer.slice`), a pulldown parser, and `frames`/`raw`/spans
vectors, plus an O(log n) `char_to_byte`; there is no cache across calls. That is
inherent to the on-demand design and is what the metric measures. The new
`content_hash` is the natural cache key for a later incremental inline pass.

### F-TR-007 - Inline tests check structure, not semantics, and the fixture cannot exercise the two real gaps (Low, confidence high)

**Location.** `inline_spans.rs:33-94`; golden unit tests at `inline.rs:406-612`.

**Assessment.** The golden cases are exact-range assertions derived from the
same partition model the implementation defines, and the seeded test only
asserts non-empty/ordered/non-overlapping/in-range/char-boundary with
`kinds_seen.len() >= 3`. There is no independent oracle for span semantics and
no generated input containing reference links or autolink+escape combinations -
exactly the two cases that are wrong (F-TR-001, F-TR-002). A useful independent
property is that every pulldown inline-construct range must be exactly tiled by
the emitted spans inside it; the scratch probe checks it and finds only
F-TR-001.

**Fix.** Add the F-TR-001/F-TR-002 repros as regression tests and a
generator-based Markdown fuzz (not just fixture slices) asserting the tiling
property per construct range.

## Strengths

- **Block-model refactor is faithful and well tested.** Moving the container
  stack into `Block` and leaving only the `convergeable` flag parallel preserved
  the incremental state machine; the `incremental == full` invariant is now
  extended to `leaf`, `container_path()` and `content_hash` and still passes the
  600-edit seeded fuzz, the from-empty fuzz and the fixture replay. The
  adversarial KU-win-004 repros still pass.
- **`leaf` is correct where it is easy to get wrong.** It follows setext and
  table promotion (`block_index.rs:757-764`, `821-841`) and stays independent of
  containers: verified `> title\n> ===\n` gives `BlockQuote / SetextHeading(1)`
  and a quoted table gives `BlockQuote / Table`.
- **`content_hash` is deterministic, cheap and correctly reused.** FNV-1a over
  UTF-8 bytes with real test vectors; suffix blocks keep their hash only because
  their content is unchanged, and the invariant test checks the hash against a
  fresh parse after every edit.
- **Inline offsets are genuinely document byte offsets.** The char-addressed
  block index is bridged through `TextBuffer::char_to_byte`, and both the unit
  test with a multibyte prefix and my probe (local spans == shifted spans) agree.
- **The escape scan is correct.** It skips code spans/blocks, HTML and
  autolinks, handles escaped backslashes (`\\*` is one escape; `\\\*` is two),
  ignores a backslash before a newline or non-ASCII, and restricts itself to
  CommonMark ASCII punctuation. My probes of HTML attributes, code, fenced code
  and autolinks matched CommonMark.
- **Honest documentation and reporting.** Collision risk, per-block parsing,
  missing pairing metadata and the failed benchmark variance runs are all
  disclosed; the span census (84,076 spans, per-kind counts) and the clean-run
  p50s reproduce exactly from the saved artifacts.

## Notes (non-blocking)

- `Block` now has a private `containers` field, so external crates can no longer
  construct it with a struct literal or match it exhaustively. That is a
  reasonable encapsulation choice and no consumer in this workspace is affected,
  but it is a breaking API change not mentioned in the report; note it for the
  changelog.
- `parse_inlines` returns an empty vector for an out-of-range block index,
  indistinguishable from "block has no inline constructs". A stale block index
  silently yields no decoration; an `Option`/`Result` (or an explicit doc
  warning) would be safer.
- FNV-1a is not collision-resistant against crafted input. For a local editor
  this is acceptable and disclosed, but if `content_hash` gates a persistent
  layout cache, include the block length (or a keyed hash) in the cache key.
- `BlockKind` derives `Hash`/`Eq` but not `Ord`, while `InlineKind` does; consumers
  that want ordered maps need a wrapper. Minor ergonomic inconsistency.

## Verification summary

| Check | Result |
|---|---|
| `cargo build --release` | pass |
| `cargo test` | 140 passed, 0 failed |
| `cargo clippy --all-targets -- -D warnings` | pass |
| `cargo fmt --check` | pass |
| `kern-bench` JSON contains `inline_parse_ms` | yes (0.470 ms this run, 0.248 ms clean saved run) |
| Block-model incremental invariant | pass (tests + refactor inspection) |
| Inline span invariants | **fail** - F-TR-001 |
| Report claims reproduced | span census, benchmark p50s, 140 tests: yes; hash/container claim: no (F-TR-004) |

**Verdict: fail.** The block-model half is solid and the span design is sound for
well-nested input, but F-TR-001 is a reproducible violation of the module's
documented non-overlap invariant on ordinary Markdown and must be fixed (with a
regression test) before the unit is accepted. F-TR-002 through F-TR-007 are
non-blocking follow-ups.
