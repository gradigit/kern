# KU-win-009 adversarial review - block-level decoration v2

- **Unit:** KU-win-009 (`decorate_block`, `BlockMarkerRole`, `Reveal`, `HiddenBlock`)
- **Reviewer role:** adversarial (attempt to break exact tiling, marker ownership, line-scoped reveal)
- **Tree reviewed:** working tree at `ffb2449` + uncommitted KU-win-009 changes (no repo source modified by this review)
- **Date:** 2026-12-08
- **Method:** public-API harness in `.swarm/scratch/KU-win-009/adversarial` (`cargo run --offline --bin ku-win-009-adv`): 18,476,602 assertions over 66 hand-written adversarial documents, 400 seeded generated documents, and 661 sampled blocks of `test-fixtures/native-editor-benchmark.md`; every block at every char boundary, both block edges, `caret = usize::MAX`, `caret = len + 7`, and one caret past the block. Also `cargo test --release -p kern-core` in `windows/` (all 183 tests pass).
- **Severity scale used:** S1 blocker (wrong output / data loss / crash on ordinary input) · S2 high (user-visible content loss or wrong hiding in a reachable edge) · S3 medium (marker left visible or unclaimed in a valid construct) · S4 low (cosmetic, test-strength, or design question).

**Summary:** tiling, caret-reveal scoping and definition-never-revealed held under every attack. Six findings: one S2 (whole definition line hidden when the block scanner over-classifies a line), two S3 (1-3 space indentation loses leaf markers; tab column counting), three S4 (table-pipe code tracking, definition-owned quote marker, an oracle property that is not true in general).

---

## Findings

### F-AR-001 - S3 - confidence high - Leaf markers after 1-3 spaces of indentation are never claimed

`atx_heading_claims`, the setext branch and `fence_claims` run their matchers on `line.content[content_start..]`, but `Scanner::process` first strips up to 3 columns of indentation after the container prefix (`let indent = count_spaces(rest); let body = &rest[indent..]; if indent < 4 { ... }`, `block_index.rs:802-820`). Whenever 1-3 spaces (or a tab) sit between the container prefix and the leaf marker, the scanner sees a heading/fence and the decoration sees nothing.

**Evidence** (all `HiddenBlock` sets are at `Reveal::NONE`):

| document | block scanner says | decoration emits | missing |
|---|---|---|---|
| `"   # h\n"` | `AtxHeading(1)` | `[]` | `HeadingHash` at byte 3 |
| `" # h\n"` | `AtxHeading(1)` | `[]` | `HeadingHash` at byte 1 |
| `">    # h\n"` | `AtxHeading(1)` | `[(0..2, QuoteMarker)]` | `HeadingHash` at byte 5 |
| `"title\n   ---\n"` | `SetextHeading(2)` | `[]` | `SetextUnderline` at bytes 9..12 |
| `"> title\n>   ---\n"` | `SetextHeading(2)` | `[(0..2, QuoteMarker), (8..10, QuoteMarker)]` | `SetextUnderline` at byte 12 |
| `"   ```\ncode\n```\n"` | `FencedCode` | `[(12..16, CodeFence)]` | opening `CodeFence` at bytes 3..6 |
| `">  ```\n> code\n>  ```\n"` | `FencedCode` | quote markers only | opening `CodeFence` at byte 3 |
| `"\t# h\n"` | `AtxHeading(1)` | `[]` | `HeadingHash` at byte 1 |

**Repro:** harness `attack_indented_leaf_markers`; the per-block invariant "ATX/setext/fenced blocks have their leaf claim" also fails on generated documents (e.g. `">   ### h ###\r\n"`, `"  ```rust\r\n..."`).

**Expected vs actual:** the leaf marker is hidden/revealed on its line (AC: "heading `#` markers hidden unless...", "fenced code: fences hidden (or styled) when the caret is outside"). Actual: the marker is left as plain text forever, and the closing `#` run is lost with it (the function returns before the closing-run scan).

**Fix:** in all three sites mirror the scanner: `let indent = count_spaces(body.as_bytes(), 0); if indent >= 4 { return; } let body = &body[indent..];` and start the claim at `content_start + indent` (decoration.rs:426-438, 565-608, 611-640). The closing fence already skips spaces (`skip_spaces`, spaces only) but leaves them as text; using `count_spaces` there too would match the scanner for tabs.

---

### F-AR-002 - S4 - confidence high - Table cell-pipe detection uses a lexical backtick scan, not the inline parse

`table_claims` (decoration.rs:656-691) tracks code spans by toggling on any backtick run. It does not know about escaped backticks or unmatched runs, so real cell separators after them are not styled.

**Evidence:**
- In
  ```
  | a \` | b |
  |---|---|
  ```
  the pipe at byte 7 is a cell separator (the backtick is escaped, i.e. literal), but `marker_text` is `[0..1]`.
- In
  ```
  | `a | b |
  |---|---|
  ```
  the backtick is unclosed, so per GFM it is literal and the pipe at byte 5 separates cells; `marker_text` is `[0..1]`.

**Expected vs actual:** expected a `TablePipe` `MARKER` text piece for each separator; actual: skipped as "inside code".

**Impact:** cosmetic only - `TablePipe` claims are `dim`, so they can never hide bytes; tiling and reveal are unaffected.

**Fix:** derive code regions from the already-computed inline parse (`InlineKind::Code` node ranges), or at minimum skip backticks preceded by an odd backslash run and only treat a run as opening when an equal run closes later on the line.

---

### F-AR-003 - S2 - confidence high - A whole `ReferenceDefinition` block is hidden even when the line is not a definition

`block_claims` hides the entire block when `block.leaf == ReferenceDefinition` (decoration.rs:379-386). The block scanner's `is_reference_definition` only checks that a destination parses after `[label]:` (block_index.rs:1165-1207); CommonMark additionally forbids any non-whitespace after the destination/title. Lines the scanner calls definitions but pulldown renders as prose therefore disappear from the WYSIWYG view, and `Definition` claims are never revealed.

**Evidence:**
- `"[TODO]: fix this later\n"` -> one block, `ReferenceDefinition`; decoration is a single `(0..23, Definition)` piece. pulldown: `Paragraph` with `Text` events over 0..23.
- `"[a]: /u \"t\" extra\n"` -> `(0..18, Definition)`. pulldown: paragraph text 0..18.
- `"[a]: /u [b]: /v\n"` -> `(0..16, Definition)`. pulldown: paragraph text 0..16.
- `"[a]: /u \"title\n# heading\nend\"\n"` -> block 0 `(0..15, Definition)`. pulldown: paragraph text 0..15 (the title never closes, so it is not a definition).

**Expected vs actual:** expected the line to stay visible prose (it is text per the CommonMark/pulldown grammar); actual: the entire line is hidden and cannot be revealed. This is content loss in the view (the buffer is untouched).

**Root cause / fix:** fix `is_reference_definition` to require that only whitespace (or a title that actually closes, including its continuation lines) follows the destination, per CommonMark. As a decoration-side safety net, make the whole-block claim conditional on the block being covered by `DefinitionMap` spans plus whitespace/container prefixes, rather than hiding any block the scanner labels `ReferenceDefinition`.

---

### F-AR-004 - S3 - confidence high - Tabs count as one column, so scanner and decoration disagree with CommonMark and with each other

`count_spaces` (block_index.rs:985-991) counts `\t` as one column; CommonMark advances a tab to the next 4-column tab stop. Both the scanner and the decoration use this count, but they use it at different points, producing opposite defects.

**Evidence:**
- `"\t[a]: /u\n"`: scanner -> `ReferenceDefinition`; decoration -> `(0..9, Definition)` hiding the whole line. pulldown: indented code, `Text("[a]: /u\n")` at 1..9. (The code text is hidden.)
- `"\t# h\n"`: scanner -> `AtxHeading(1)`; decoration -> `[Text(0..5, EMPTY)]` (no `HeadingHash`). pulldown: indented code. (The two models disagree, and the heading marker is left visible.)

**Expected vs actual:** with tab = 4 columns both lines are indented code; actual: one is hidden as a definition and the other is an unclaimed heading.

**Fix:** expand tabs to the next multiple of 4 in the shared column counter (and in `skip_spaces`, which currently only skips spaces), then re-run the block/decoration differential tests.

---

### F-AR-005 - S4 - confidence high - Definition claims own continuation-line quote markers, which then never reveal

A multi-line definition's pulldown span is contiguous source, so it includes the `> ` of continuation lines. Priority puts `Definition` above `QuoteMarker` (decoration.rs:326-335), so those bytes become a never-revealed `Definition` piece.

**Evidence:** `"> [q]:\n> /u \"t\"\n"`: definition span `2..15`; pieces are `[(0..2, QuoteMarker), (2..16, Definition)]`. Line 2's `> ` is `7..9`, inside the definition piece; `decorate_block(.., Reveal::caret(7))` reveals nothing of it (no `MARKER` text at 7..9).

**Expected vs actual:** per the "a marker is revealed when the caret is on its line" contract, the line-2 quote prefix should reveal on line 2; actual: it can never be revealed, so the quote level of a definition line cannot be edited. The priority comment says this is deliberate, but `build/report.md` does not list it under Limitations.

**Fix:** exclude bytes that are a matched container prefix from `Definition` claims (e.g. give container claims priority only on their own prefix bytes), or document the behavior explicitly as a limitation.

---

### F-AR-006 - S4 - confidence high - `hidden_block_never_covers_pulldown_text` is not true in general; the generator never exercises the counterexamples

The integration test asserts a strong property over generated documents. Several shapes violate it, so the property is currently an artifact of the corpus rather than a fact about the decoration.

**Evidence:**
- In
  ```
  > `a
  > b`
  ```
  pulldown `Code("a b")` has range `2..9`; decoration hides `5..7` as `QuoteMarker`. (This is arguably correct behavior - `> ` is a block marker, and the code payload is `"a b"` - but it contradicts the test's premise that a pulldown text/code event can never be covered.)
- `"> -\n>  /u \"t\"\n"`: pulldown `Text("-")` `13..14`; decoration emits `(13..14, ListMarker)`.
- `"10) \n[a]: /u\n  text *em\n    ### h ###"`: pulldown `Text("### h ###")` `73..82`; decoration emits `HeadingHash` `73..77` and `78..82`.
- In
  ```
  - [x]   
  /u "t"
    ~~~
  > > `code`
  ```
  pulldown keeps the fence open and emits text for the `> > ` line; decoration emits `QuoteMarker` for those bytes.

**Expected vs actual:** expected either the property to hold or its scope to be stated; actual: it fails for multi-line inline spans crossing container prefixes and for scanner/pulldown block-model divergences (lazy continuation, fences in lists, lone `-`).

**Fix:** scope the oracle to inline *content* (exclude bytes that are container prefixes) or generate these shapes and pin the intended ownership explicitly. The scanner-vs-pulldown divergences in the last three bullets are pre-existing `block_index` model choices, not decoration logic errors, but they are exactly the cases a WYSIWYG renderer will hit.

---

## What held up

- **Exact tiling:** no gap, overlap, empty piece, out-of-block piece or char-split piece in ~18.5M checks (66 hand docs, 400 generated docs, 661 fixture blocks, every caret at every char boundary plus out-of-range carets). Combined block+inline pieces always tile the block byte range, including CRLF and multibyte documents.
- **Line-scoped block reveal:** for every sampled caret, no non-definition `HiddenBlock` remained on the caret's line, every off-line block marker stayed hidden, and (for blocks without image widgets) the set of hidden block ranges flipped exactly with the line - including nested quotes, nested list/task items, and multi-line fences.
- **Definition bytes never revealed:** for carets `None`, at the span start, inside, and at `span.end - 1`, every piece fully inside a definition span stayed `HiddenBlock { Definition }` (both definition blocks and definitions embedded in paragraphs/quotes). Definition hidden ranges were identical across all carets.
- **Inline reveal:** no `PieceKind::Hidden` piece ever stayed hidden with the caret inside its node's closed interval `start <= caret <= end`, including emphasis spanning quote continuation lines.
- **Widget/claim disjointness:** no `HiddenBlock` overlapped an image widget piece at any caret; the documented widget exception behaved as documented.
- **Task boxes:** `TaskBox` always followed the `ListMarker` it belongs to; checked (`[x]`/`[X]`), unchecked (`[ ]`), empty (`- [ ]`), nested (`- [ ] a\n  - [x] b`) and quoted (`> - [x] task`) items all tiled and revealed on their line.
- **Tables:** delimiter row hidden and revealed on its line; escaped pipes and pipes in code spans are not styled; pipe-less rows and alignment markers tile.
- **No panics:** out-of-range block index returns empty; `caret = usize::MAX` clamps and equals `caret = len`; carets inside multibyte chars, empty documents and empty buffers are all safe.
- **Test suite:** `cargo test --release -p kern-core` passes (183 tests, including the 16 new block-decoration tests).

## Verdict

**pass-with-findings**

The core decoration contract (exact tiling, line-scoped reveal, definitions never revealed, no panics) held under every attack I could mount. The findings are: one S2 that is rooted in the block scanner's definition heuristic but made user-visible by the whole-block `Definition` claim; two S3 decoration-level gaps (1-3 space indentation, tab columns); and three S4 items (cosmetic pipe tracking, an undocumented definition/quote priority, and an over-strong oracle property). F-AR-003 and F-AR-004 should be fixed or explicitly accepted before a renderer relies on hidden definitions.
