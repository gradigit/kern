# KU-win-008 adversarial review - decoration model v1

| | |
|---|---|
| Unit | KU-win-008 (decoration model v1) |
| Review type | adversarial |
| Repo | `~/Projects/kern` |
| Sources read | `windows/crates/kern-core/src/{inline.rs,decoration.rs,definitions.rs,block_index.rs}`, `windows/crates/kern-core/tests/decoration.rs`, `.swarm/units/KU-win-008/{brief.md,plan.md,build/report.md}` |
| Probe | `.swarm/scratch/KU-win-008/adversarial` (own binary: independent per-byte oracle derived from the node tree, run over the 27k-block fixture, 8k random strings, 6k grammar-generated nested docs, 2k structured-document blocks, 4k arbitrary char-boundary sub-ranges, 71 targeted cases at every char caret, plus targeted dumps) |
| Baseline suite | `cd windows && cargo test -p kern-core` - all tests pass |
| Verdict | **pass-with-findings** |

## Summary

I could not break the two guarantees this unit is about. Exact tiling held for every
input I tried - 27,096 fixture blocks across 13 block kinds, 2,040 blocks of
structured documents, 8,000 random strings, 6,000 grammar-generated nested
documents, and 4,000 arbitrary char-boundary sub-ranges that cut through nodes and
widgets - with no gap, overlap, empty piece, out-of-block range or split character.
Caret reveal also held byte-for-byte against an independent oracle: with the closed
interval `[start, end]`, a marker is hidden exactly when the caret is outside its
node, ancestors are always revealed with their descendants, and a caret at
`usize::MAX` or an inverted range never panics.

The findings are outside those two guarantees: one real display defect where a
backslash escape inside a hidden link/image destination or title leaks the escaped
character as visible text (and into `LinkInfo::text`), one piece-identity nuance
that contradicts the report's claim that caret flips are testable by range equality,
one vacuous randomized property, and one plan item that is documented as a
limitation instead of implemented.

## Findings

### F-AR-001 - Escapes inside a hidden destination/title leak the escaped character as visible text

- **Severity:** S3 (wrong display on valid input; also corrupts image alt text; no crash or data loss)
- **Confidence:** high (deterministic repros; root cause visible in the node tree)
- **Location:** `windows/crates/kern-core/src/inline.rs` - `escape_ranges` (606-637) and the escape-parent assignment in `fold_inlines` (415-435); `windows/crates/kern-core/src/decoration.rs` - `segments` (329-387).

**What**

Every backslash escape outside a code/HTML/autolink region becomes an `Escape` node,
and `innermost_frame` attaches it to the innermost link/image frame that contains it -
even when the escape is in the destination, title or reference label, which are
*marker* regions of that frame, not content. `segments` then treats the escape as a
child and emits its escaped character as `Text` content, so one character of a region
that is supposed to be hidden is displayed (in the link's style). The same escape
content is merged into `LinkInfo::text` by `subtree_text`, so image widgets get a
polluted alt string too.

**Evidence**

`parse_inline_tree_in_block("[x](u \"a\\*b\")", 0)`, `decorate(.., 0..13, None)`:

```
node Link 0..13 parent=None children=[1] content=[1..2]
node Escape 8..10 parent=Some(0) children=[] content=[9..10]
hidden 2..8 of 0 "](u \"a"
hidden 8..9 of 1 "\\"
text   9..10 0b10000 "*"      <- the escaped char of the hidden title is displayed
hidden 10..13 of 0 "b\")"
```

With the caret inside the link but outside the escape (`[x](a\*b)`, caret 4) the
destination is revealed as `MARKER` except the escape, which stays half-hidden:

```
text   2..5 0b1000000 "](a"
hidden 5..6 of 1 "\\"
text   6..7 0b10000   "*"
text   7..9 0b1000000 "b)"
```

Link payloads:

```
"[x](a\\*b)"       -> LinkInfo { target: Inline { destination: "a*b", .. }, text: "x*"  }
"[x](u \"a\\*b\")" -> LinkInfo { target: Inline { destination: "u", title: Some("a*b") }, text: "x*" }
"![alt](a\\*b)"    -> LinkInfo { target: Inline { destination: "a*b", .. }, text: "alt*" }
"![alt](u 'a\\*b')"-> LinkInfo { target: Inline { destination: "u", title: Some("a*b") }, text: "alt*" }
```

**Repro**

`.swarm/scratch/KU-win-008/adversarial/src/main.rs` (`show(r"[x](u \"a\*b\")", None)` and
the "link payload contamination" section); `cargo run --release` in that directory.

**Expected vs actual**

- Expected: the whole destination/title region is a marker of the link - hidden with
  no caret, fully `MARKER` text when revealed - and `LinkInfo::text` is the label/alt
  only (`"x"`, `"alt"`).
- Actual: the escape's character is always `Text` (styled `LINK`), the backslash is
  hidden separately, and `LinkInfo::text` gains a `*`.

**Fix**

Do not create an `Escape` node when the escape lies in a marker region of an
enclosing construct. Concretely, in the escape pass, attach an escape to the
innermost frame only when its escaped character falls inside one of that frame's
content ranges (or when there is no enclosing frame); otherwise leave it to the
enclosing marker, which already hides (and reveals) the whole destination/title.
Equivalently, after content assignment, skip escapes whose content byte is in no
content range of any open frame. Then `subtree_text` no longer picks the leaked
character up either.

### F-AR-002 - Piece identity is caret-dependent: revealed markers of adjacent nodes merge

- **Severity:** S4 (cosmetic/model nuance; displayed text is unchanged and byte-level reveal is correct)
- **Confidence:** high (deterministic dumps)
- **Location:** `windows/crates/kern-core/src/decoration.rs` - `push_text` merging (247-268); the claim is in `.swarm/units/KU-win-008/build/report.md` lines 176-180 and the test method in `decoration.rs` tests 560-582.

**What**

Adjacent revealed markers are both `Text { styles: MARKER }`, so `push_text` merges
them across node boundaries. The piece list therefore changes shape when the caret
moves, even though every affected byte is revealed correctly. This contradicts the
report's statement that merging "makes 'the caret flips exactly these pieces'
testable by range equality": a pairwise range comparison of the piece lists fails as
soon as two adjacent markers of different nodes are revealed together.

**Evidence**

`[*a*](u)` (link + emphasis, markers adjacent):

```
caret None: [(0..1, hidden0), (1..2, hidden1), (2..3, text LINK), (3..4, hidden1), (4..8, hidden0)]   // 5 pieces
caret 1:    [(0..2, text MARKER), (2..3, text LINK), (3..8, text MARKER)]                            // 3 pieces
```

`**_x_**`, `**a *b* c**` and `~~*a*~~` keep the piece count but change ranges
(e.g. `**_x_**` `0..2 hidden0` becomes `0..2 text MARKER`). The unit test
`moving_the_caret_flips_exactly_the_marker_pieces` avoids this by using only
`**a *b* c**`, whose markers are not adjacent.

**Repro**

Same scratch binary, "piece identity across carets" section.

**Expected vs actual**

- Expected (per report/AC wording): moving the caret flips exactly the affected pieces,
  which can be checked by comparing the piece lists by range.
- Actual: the piece list is re-partitioned where revealed markers are adjacent; only a
  byte-level oracle (which I used) confirms the reveal is exactly right.

**Fix**

Either state the guarantee at the byte level ("every marker byte is Hidden iff its node
does not contain the caret") and test it that way, or stop merging revealed markers
across different `marker_of` nodes (e.g. keep them separate by carrying the owning node,
or only merge hidden pieces). The display is identical either way; the model/test claim
should match the behavior.

### F-AR-003 - The randomized "text property" is tautological given tiling

- **Severity:** S3 (test gap: the seeded randomized test cannot detect over-hiding)
- **Confidence:** high (argument + demonstration)
- **Location:** `windows/crates/kern-core/tests/decoration.rs` - `assert_displayed_text` (70-110), used by `check_block` (135-158).

**What**

`expected` is built from the same piece list by skipping the hidden ranges, and
`displayed` is the concatenation of the non-hidden pieces. For any piece list that
tiles the block (already asserted by `assert_tiling`), the two strings are equal *by
construction*, whatever is hidden. The text-only half is the same identity for
`Text` pieces. So the 1,500 random strings and 200 documents verify tiling, not the
report's claim that "concatenating the non-hidden pieces reproduces the block source
minus hidden markers" as a property of the decoration.

**Evidence**

An all-hidden decoration of a construct-heavy block passes the helper:

```
source = "*a* **b** `c` [d](e) ![f](g)"
pieces = [Hidden { range: 0..len, marker_of: 0 }]
all-hidden decoration passes the suite's displayed-text helper: true
```

(i.e. `decorate` returning one hidden piece for the whole block would satisfy every
randomized assertion.)

**Repro**

Scratch binary, "vacuous displayed-text property" section (the helper is copied
there verbatim in spirit).

**Expected vs actual**

- Expected: a property that fails if the decoration hides too much or too little.
- Actual: a property implied by the tiling assertion alone.

**Fix**

Derive the expectation from the parse tree rather than from the pieces: for every node
marker range assert `Hidden { marker_of: node }` when the caret is outside and
`Text { MARKER }` when inside, and for content assert `Text` with the composed styles
(exactly the oracle in my scratch probe, `expectations`). A cheaper independent check:
the union of hidden ranges must equal the union of marker ranges of non-revealed nodes.

### F-AR-004 - Reference-definition blocks decorate as fully visible text (plan says hidden or excluded)

- **Severity:** S4 (documented limitation; block-level chrome is scoped out)
- **Confidence:** high (deterministic)
- **Location:** `windows/crates/kern-core/src/decoration.rs` `decorate`/`emit_roots`; plan risk at `.swarm/units/KU-win-008/plan.md` line 17; limitation acknowledged in the report lines 189-190.

**What**

A `ReferenceDefinition` block has no inline nodes, so `emit_roots` fills the whole
block with `Text { EMPTY }`: the definition source stays visible in a WYSIWYG
decoration. The plan's risk list says definitions "should be fully hidden or
excluded".

**Evidence**

- `decorate(parse_inline_tree_in_block("[a]: /u", 0), 0..7, None)` -> one
  `Text { EMPTY }` piece `0..7`.
- In the every-block-kind document, the `ReferenceDefinition` block `193..205` has
  `nodes=0` and decorates as plain text.

**Repro**

Scratch binary, targeted dump `"[a]: /u"` and the "every block kind" section.

**Expected vs actual**

- Expected (plan): the definition block is hidden or excluded from decoration.
- Actual: it is displayed verbatim as plain text.

**Fix**

When `block.leaf == BlockKind::ReferenceDefinition` (or when a block contains only a
definition), emit one `Hidden` piece for the block range - which needs either a
sentinel `marker_of` or a new `PieceKind` (the report already lists this as an open
question). Tiling is unaffected either way, so this is informational for v1.

## What held up

Checked with the scratch oracle (independent expectations derived from
`InlineNode` ranges/content/children, parent chains and the documented rules):

- **Exact tiling** - no gap, overlap, empty piece, out-of-block piece or split
  character in every run: 27,096 fixture blocks, 2,040 structured-document blocks,
  8,000 random strings (alphabet includes `*_~\`[]()!<>@:/\\.& #|-"'=+;?` and
  `é 中 🙂`, up to 140 bytes), 6,000 grammar-generated nested documents, and 4,000
  arbitrary char-boundary sub-ranges of a block (including ranges that start/end
  inside constructs and widgets, and carets at `usize::MAX`).
- **Every block kind** - paragraph, ATX/setext heading, list, ordered list, task list,
  blockquote, table, fenced code, indented code, HTML block, thematic break and
  reference definition all tile; the four kinds the fixture lacks were checked
  separately.
- **Marker ownership and styles** - every marker byte is `Hidden { marker_of }` for
  exactly the node that owns it (never a parent/child), and every content byte is
  `Text` with the union of the styles of its whole ancestor chain (`***x***` ->
  `EMPHASIS|STRONG`, `[**a**](u)` -> `LINK|STRONG`, `~~*a*~~` -> `STRIKETHROUGH|EMPHASIS`).
- **Caret reveal** - closed interval at both edges; a caret in a child always reveals
  all ancestors (`![a *b*](i)` at the inner `*b*` reveals the image too); no marker of
  a containing node stays hidden; hidden/text flips are exactly per node at the byte
  level.
- **Merging** - never crosses a `marker_of` boundary or a style boundary; no hidden
  piece is attributed to the wrong node.
- **Widgets** - an unrevealed image is one widget covering its whole node range
  (nested `[![alt](i)](u)` included), and a revealed image exposes its source.
- **Link payloads** - inline, autolink and full/collapsed/shortcut reference forms keep
  their targets; `def_epoch` changes after a definition edit through `BlockIndex`;
  reference `title: Some("")` and `None` stay distinct.
- **Edges** - empty document, empty/inverted block range, out-of-range block index,
  out-of-range caret, CRLF and multibyte content, and a block range that does not
  match the parse all behave (tile, no panic).
