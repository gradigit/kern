# KU-win-005 adversarial review - block model v2 + inline spans

| | |
|---|---|
| Unit | KU-win-005 (block model v2 + inline spans) |
| Review type | adversarial |
| Repo | `~/Projects/kern` |
| Sources read | `windows/crates/kern-core/src/{inline.rs,block_index.rs,buffer.rs,parser.rs}`, `windows/crates/kern-core/tests/{inline_spans.rs,incremental_blocks.rs,fixture_block_index.rs}`, `windows/crates/kern-bench/src/bench.rs`, `.swarm/units/KU-win-005/{brief.md,plan.md,build/report.md}` |
| Probe | `.swarm/scratch/KU-win-005/adv` (own binary: targeted cases, 400k-string inline fuzz, random-edit block fuzz, 3.8 MB fixture fuzz) |
| Baseline suite | `cd windows && cargo test -p kern-core` - all tests pass |
| Verdict | **fail** |

## Summary

The block model survived everything I threw at it: 54,000 randomized edits across
three seeds, explicit whole-document edits (delete-all / replace-all / EOF), and 10
edits on the 3.8 MB fixture all kept `incremental == fresh` for kind, leaf, ranges,
container paths and content hashes. Inline spans are also correct for the ordinary
constructs and their nesting.

But the span invariants can be broken by ordinary Markdown: an autolink followed by
another inline construct inside the same container produces **overlapping spans**
(F-AR-001), violating the module's documented "non-overlapping partition" and
AC-2's explicit "spans are ordered, non-overlapping". The root cause is a single
event-kind mismatch in `inline.rs`. A second, lower-severity gap is that reference
links/images are never resolved when the definition lives in another block
(F-AR-002).

## Findings

### F-AR-001 - Autolink `End` events pop the wrong frame, producing overlapping spans

- **Severity:** S2 (breaks a documented invariant / AC-2 on valid input; no crash or data loss)
- **Confidence:** high (deterministic repros, root cause visible in the event trace)
- **Location:** `windows/crates/kern-core/src/inline.rs` - `start_kind` (lines 203-217),
  `end_kind` (219-228), `pop_frame` (275-279), `push_leaf` (255-268), event loop (114-144).

**What**

`Start(Link { link_type: Autolink | Email, .. })` pushes a frame of kind
`InlineKind::Autolink`, but the matching `End(Link)` is mapped by `end_kind` to
`InlineKind::Link`. `pop_frame` therefore searches the stack for a `Link` frame,
finds none (or, worse, an enclosing real link) and never removes the autolink frame.
The autolink frame stays on top of the stack, so every later leaf/frame is
registered as its child. When an enclosing construct (emphasis, strikethrough, link)
later computes its own regions, it does not see those spans as its children and
emits a region that covers them - overlapping spans.

The stale frame alone is enough for the overlap (the `~~...~~` repro has no link
frame at all). When a real `Link` frame is open below the autolink,
`pop_frame`'s `stack.truncate(pos)` additionally closes that link frame (and
everything above it) at the autolink's `End`, corrupting the stack further -
`[a <https://x> *b*](u)` shows both effects.

**Evidence**

From `cargo run --release -- quick` in `.swarm/scratch/KU-win-005/adv`:

```
--- "~~<https://x> `c`~~"
    Strikethrough 0..2 => "~~"
    Autolink 2..13 => "<https://x>"
    Strikethrough 13..19 => " `c`~~"
    Code 14..17 => "`c`"
    INVARIANT VIOLATION: overlap: previous end 19 > InlineSpan { kind: Code, range: 14..17 }

--- "*<https://x> `c`*"
    Emphasis 0..1 => "*"
    Autolink 1..12 => "<https://x>"
    Emphasis 12..17 => " `c`*"
    Code 13..16 => "`c`"
    INVARIANT VIOLATION: overlap: previous end 17 > InlineSpan { kind: Code, range: 13..16 }

--- "[a <https://x> *b*](u)"
    Link 0..3 => "[a "
    Autolink 3..14 => "<https://x>"
    Link 14..22 => " *b*](u)"
    Emphasis 15..18 => "*b*"
    INVARIANT VIOLATION: overlap: previous end 22 > InlineSpan { kind: Emphasis, range: 15..18 }
```

Other confirmed variants: `[a <a@b.c> *b*](u)` (email autolink),
`[a <https://x> ![i](j)](u)`, `~~<https://x> *b*~~`, `~~<https://x> ![i](j)~~`,
`[![<https://x>](i) *c*](u)`.

The random-edit block fuzz also reached it from arbitrary text (seed
`0xfeed5eed`, doc 57, step 86): inside one 145-byte block, a `Strikethrough 90..115`
was emitted overlapping `Code 91..115` after an `<h@h>` email autolink. So the
defect is not limited to hand-picked inputs.

**Why it happens (event trace)**

For `` ~~<https://x> `c`~~ ``, pulldown-cmark emits
`Start(Strikethrough 0..19)`, `Start(Link Autolink 2..13)`, `End(Link 2..13)`,
`Code(14..17)`, `End(Strikethrough 0..19)`. The trace is:

1. `S` pushed; stack `[S]`.
2. Autolink pushed as a child of `S`; stack `[S, A]`.
3. `End(Link)` → `pop_frame(..., InlineKind::Link)` finds no `Link` frame → stack stays `[S, A]`.
4. `Code` → `push_leaf` attaches it to `stack.last()` = `A`, not `S`; stack still `[S, A]`.
5. `S`'s `own_regions` only excludes its direct children (`A`), so it emits `13..19`,
   which contains the code span's `14..17`.

**Expected vs actual**

- Expected: spans are non-overlapping (module docs lines 9-25; AC-2). For
  `` ~~<https://x> `c`~~ `` one valid partition would be `Strikethrough 0..2`,
  `Autolink 2..13`, `Strikethrough 13..14`, `Code 14..17`, `Strikethrough 17..19`.
- Actual: `Strikethrough 13..19` overlaps `Code 14..17`.

**Fix**

Make `End` close the frame that its `Start` opened:

- Minimal: in the `End(Link)` path, if the top frame is `Autolink`, pop it;
  otherwise fall back to the `Link` search. Autolinks contain no nested inline
  constructs, so their frame is always on top at their `End`.
- Structural (preferred): keep a parallel stack of open tag identities (push for
  every `Start`, pop for every `End`) and close the frame recorded by that `Start`
  instead of searching by kind. `pop_frame`'s "defensive" `rposition`/`truncate`
  then becomes unnecessary - `truncate(pos)` silently closing still-open ancestors
  is exactly what amplified this bug.
- Alternative: keep `Frame.kind = Link` for stack matching but store a separate
  reported kind (`Autolink`) on the frame.

Add regressions for at least `` ~~<https://x> `c`~~ ``, `` *<https://x> `c`* ``,
`[a <https://x> *b*](u)` and an email-autolink variant; the current seeded
fixture fuzz never hits the pattern.

### F-AR-002 - Reference links/images are unresolved when the definition is in another block

- **Severity:** S3 (functional gap, not an invariant break)
- **Confidence:** high
- **Location:** `windows/crates/kern-core/src/inline.rs` - `parse_inlines` parses each block slice in isolation (lines 81-89, 105-114).

**What**

`parse_inlines` runs pulldown-cmark over one block's source. Link reference
definitions are separate `ReferenceDefinition` blocks, so a reference link or
image in a paragraph never sees its definition and is emitted as plain text -
no `Link`/`Image` span at all. Inline links (`[x](u)`) and autolinks are fine.

**Evidence** (`cargo run --release -- quick`):

```
block 0 leaf=Paragraph source="[foo][bar]\n" -> []
block 1 leaf=ReferenceDefinition source="[bar]: /url\n" -> []
block 2 leaf=Paragraph source="![img][pic]\n" -> []
block 3 leaf=ReferenceDefinition source="[pic]: /img\n" -> []
whole document source -> [Link, Image]
```

The same five lines parsed as one string do produce `Link` and `Image`, proving
the Markdown is valid and only the per-block isolation loses it.

**Expected vs actual**

- Expected: a renderer can address `[foo][bar]` and `![img][pic]` as link/image spans, as it can for inline links.
- Actual: no spans for reference links or reference images unless the definition happens to be inside the same block.

**Fix**

Resolve definitions document-wide: `parse_inlines` already has the whole
`BlockIndex`, so collect the destinations/titles of all `ReferenceDefinition`
blocks (or scan the document once) and pass them to pulldown-cmark via its
broken-link callback (`Parser::new_with_broken_link_callback`), which is called
for exactly the labels the slice could not resolve. `parse_inlines_in_block` is
slice-only by design, so either give it an optional definition map or document
that it cannot resolve references. If this is intentionally out of scope, add it
to the report's limitations instead of leaving it silent.

### F-AR-003 - `content_hash` documentation says container nesting is not hashed, but it is

- **Severity:** S4 (documentation accuracy; the behavior itself is probably the right one)
- **Confidence:** high
- **Location:** `windows/crates/kern-core/src/block_index.rs` lines 96-101 (and the build report, "Position, id and containers are not part of the hash").

**What**

The `containers` field is indeed not hashed, but a block's source range starts at
the line start and therefore includes the container markers (`> `, `- `), which
are bytes in the hashed slice. The same paragraph text at different quote depths
gets different hashes.

**Evidence**

```
quoted: containers=[Container { kind: BlockQuote, content_indent: 2, marker_indent: 0 }] hash=f6e1be2ba19cd894
plain:  containers=[]                                                                    hash=089bdc07b544e7b2
```

(`> a\n` vs `a\n`.)

**Expected vs actual**

- Expected per the doc: container nesting does not affect the hash.
- Actual: `> a\n` and `a\n` hash differently.

**Fix**

Reword the doc/comment to say the hash covers the raw block slice including
container markers (position and id are excluded; the `containers` vector is not
hashed separately). This is arguably the correct behavior for an inline-parse
cache key, since `parse_inlines` feeds the same slice to pulldown-cmark - so I
would change the documentation, not the hash.

## What held up

- **Span structure on ordinary input.** 400,000 random Markdown-heavy strings
  (metacharacters, `\r\n`, tabs, `é中🙂`) produced no panic and no violation of
  non-empty / ordered / within-source / char-boundary. Every invariant violation
  found anywhere (the ten targeted cases and the one random-edit case) was the
  autolink pattern of F-AR-001.
- **Nested constructs.** `**a *b* c**` (`Strong 0..4`, `Emphasis 4..7`,
  `Strong 7..11`), `***x***`, `[**a**](url)`, `[![alt](img)](url)`,
  `![a *b*](u)`, `~~a ~~b~~ c~~`, code spans containing `* [ ]` and embedded
  backticks, `\**a*`, `*a\*b*`, entities (`&#42;` produces no spans) all follow
  the documented split model.
- **Links, images, titles, autolinks.** `[x](u "t")`, `[x](<u v> "t")`,
  `[x](u\*v)` (escape splits the link), `<https://x>`, `<a@b.c>`.
- **Escapes.** Two-byte spans, not double-reported inside code spans, fenced
  code, inline/block HTML or autolinks; `\\*` is one escape; a trailing lone
  backslash is not an escape.
- **Tables and HTML.** Table blocks (including a code span containing `|`) and
  raw HTML blocks kept all invariants.
- **Byte mapping.** Every span of every block of the 3.8 MB fixture, plus all
  fuzz documents, stayed inside its block's byte range and on document char
  boundaries; `&document[span.range]` never panicked. Multibyte prefixes and
  CRLF blocks shifted correctly.
- **Block model.** 3 seeds x 150 random documents x 120 edits (54,000 edits)
  kept `BlockIndex` identical to a fresh parse for kind, leaf, range, container
  path and content hash; explicit delete-all / replace-all / EOF edits did too.
  On the 3.8 MB fixture, 10 seeded edits (tables, fences, quotes, CRLF,
  multibyte) preserved the same invariant over all 27,096 blocks. Every block's
  `content_hash` equalled FNV-1a 64 of its slice at every step. The repo suite's
  id-uniqueness/range checks also pass.
- **Benchmark.** `inline_parse_ms` measures the full public `parse_inlines`
  call per block - rope slice + `char_to_byte` offset mapping + pulldown parse -
  not the parse alone (`bench.rs` lines 169-182), which is a defensible unit but
  worth knowing when comparing against `parse_ms`. The first-200-blocks sample
  covers only 0.67% of the fixture's characters (25,217 / 3,766,015) but has a
  comparable span density: 646 spans (3.23/block) vs 84,076 overall
  (3.10/block), so it is representative in construct mix more than in size.

## Verdict

**fail** - F-AR-001 breaks the unit's central span invariant on valid Markdown
(`` ~~<https://x> `c`~~ ``, `[a <https://x> *b*](u)`), so AC-2's "non-overlapping"
requirement is not met in general. The remaining work is strong: no other span
invariant broke, and the block model (including the moved container storage,
leaf kinds and content hashes) survived 54k randomized edits plus fixture-scale
edits unchanged. Fixing the autolink frame bookkeeping is small and local.
