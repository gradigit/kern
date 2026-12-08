# KU-win-012 adversarial review

- **Unit:** KU-win-012 - display map: source bytes <-> display UTF-16
- **Reviewer:** adversarial reviewer subagent (SubQ Savant), read-only on the repo
- **Date:** 2026-12-08
- **Verdict:** **pass-with-findings**

Severity legend used here: **S1** blocks the unit (wrong core behavior on ordinary
input or a panic on valid input), **S2** real correctness bug on plausible input,
**S3** edge-case correctness bug / contract violation, **S4** robustness or
test-quality nit.

## Scope and method

Read: `windows/crates/kern-core/src/display.rs` (1,386 lines),
`src/{decoration.rs,inline.rs,block_index.rs,buffer.rs}`,
`tests/spec_conformance.rs`, and `.swarm/units/KU-win-012/{brief.md,plan.md,build/report.md}`.

Experiments ran only in `.swarm/scratch/KU-win-012/fuzz/` (no repo source file
was touched; `git status` after the review matches the state before it). I linked
a standalone harness directly against the built `kern-core` rlib:

```text
rustc --edition 2021 -L dependency=windows/target/debug/deps \
  --extern kern_core=$(ls -t windows/target/debug/deps/libkern_core-*.rlib | head -1) \
  fuzz.rs -o fuzz
```

`fuzz.rs` generates random source strings (astral chars, combining marks, ZWJ,
flags, `\r`, `\n`, `\r\n`, tabs) and random exactly-tiling decoration piece lists
(Text / Hidden / HiddenBlock / Widget, widgets spanning newlines), then checks
every documented property against two oracles derived from the **input piece
list**, never from `DisplayMap::entries()`:

- a one-cell-per-UTF-16-unit table (text char -> one cell per UTF-16 unit,
  widget -> one cell over its whole source, hidden -> none);
- a line model from the source alone: every `\n` outside a widget ends a line,
  the `\r` immediately before it is never content, a widget is never split, no
  phantom trailing line.

Checked per map: entry tiling and widths, entry refinement of every piece,
line tiling / content nesting / break kind / widget atomicity, forward map and
monotonicity, inverse min/max preimage and both affinities, surrogate clamp,
mid-char snap-down, base shift, clamping (including `usize::MAX`), line
lookups. Runs: 200,000 random piece lists on the default seed plus 30,000 on
each of three further seeds, and 2,000 generated documents through
`BlockIndex -> decorate_block -> DisplayMap` at several carets and display
bases. `cargo test -p kern-core` (all suites, including the spec-corpus
conformance lane) passes.

## Findings

### F-AR-001 - A lone CR before a CRLF is swallowed by the line break

- **Severity:** S3
- **Confidence:** high (demonstrated through the public `BlockIndex` API)
- **Evidence:** `display.rs:609-651` (`build_lines`). When a `LineBreak` entry is
  seen, the code retracts the previous byte from the line content if it is `\r`
  and adjacent (`display.rs:613-620`):

  ```rust
  if retractable
      && pos + 1 == entry.source.start
      && source.as_bytes()[pos - block_start] == b'\r'
  ```

  It does not check that the break entry itself starts with `\n`. For a source
  line ending in `\r\r\n`, `push_split` already puts the **second** `\r` into
  the break entry (`display.rs:524-527`), so the retraction then grabs the
  **first** `\r` - a lone CR that is ordinary line content under the
  `\n`-only line semantics of `TextBuffer` (`buffer.rs:148-164` strips exactly
  one trailing `\r`). The first `\r` disappears from `content_source` and one
  unit disappears from `content_display`; the line's implicit break becomes
  `"\r\r\n"` instead of `"\r\n"`.
- **Repro:**

  ```rust
  let index = BlockIndex::new("\r\r\n");
  let map = DisplayMap::build(&index, 0, Reveal::NONE);
  let line = &map.lines()[0];
  // actual:   line.source 0..3, content_source 0..0, content_display 0..0, break_kind CrLf
  // expected: line.source 0..3, content_source 0..1, content_display 0..1, break_kind CrLf
  // because TextBuffer::line(0) == "\r"
  ```

  Also `from_pieces("\r\r\n", 0..3, [Text 0..1, Text 1..3], 0)`.
  A document `"x\r\r\ny\r\n"` gives `content_source 0..1` for the first line
  where `TextBuffer::line(0) == "x\r"` (expected `0..2`).
- **Expected vs actual:** the lone CR is content (expected); it is folded into
  the break (actual). `content_source`/`content_display` are documented as "the
  line minus its break" and the break is documented as `\r\n`
  (`display.rs:46-53`, report.md line 73).
- **Fix:** only retract when the break entry begins with `\n`, i.e. add
  `&& source.as_bytes()[entry.source.start - block_start] == b'\n'` (the
  break entry starts with `\r` exactly when it already owns a CR). A regression
  test in `lines_cover_block` with `"\r\r\n"`, `"a\r\r\n"` and a hidden `\r`
  before a visible break would pin it; the spec-corpus line check would catch
  this class if a corpus example contained `\r\r\n`, but none does.

### F-AR-002 - The naive differential oracle is derived from `DisplayMap::entries()`, so it cannot see a wrong entry partition

- **Severity:** S4
- **Confidence:** high (by construction, and confirmed empirically)
- **Evidence:** `naive_cells` (`display.rs:1247-1282`) walks `map.entries()`, not
  the decoration pieces it was built from. It independently re-derives the
  forward and inverse mapping formulas, which is good, but the cell table is
  identical for any entry partition that assigns the same source range to each
  UTF-16 unit. A `\r` moved between a text run and the adjacent break entry (or
  a byte moved between two entries of equal-width kinds) is invisible to it.
  `assert_tiling` (`display.rs:701-745`) checks source tiling and per-kind
  widths but never that entries refine the input pieces; `check_display_map`
  in `tests/spec_conformance.rs:413-678` likewise checks widths but not
  refinement. My harness - piece-derived cell table, a refinement check, and a
  source-derived line oracle - found F-AR-001 and F-AR-003, which none of the
  existing tests see.
- **Repro:** swap the cell derivation in `naive_cells` for a walk over the
  `DecorationPiece` list and add a refinement assertion (entries tile each
  piece exactly). The current suite stays green on the F-AR-001 input because
  its line check is source-based but no corpus example contains `\r\r\n`;
  the piece-derived table closes the entry-level hole, the line oracle the
  content-level one.
- **Expected vs actual:** expected the oracle to be independent of the code
  under test; actual it shares the entry-construction half. The mapping
  functions are covered well, the partition is not.
- **Fix:** derive the cell table from `DecorationPiece`s (text chars -> cells,
  widget -> one cell, hidden -> none) and assert entries refine pieces exactly;
  the existing mapping assertions can stay as they are.

### F-AR-003 - A widget that owns the `\r` of a CRLF breaks "`\r\n` is one break, the `\r` is never content"

- **Severity:** S4
- **Confidence:** high (demonstrated; not reachable from `decorate_block` today)
- **Evidence:** `build_lines` refuses to retract a `\r` that is the last byte of
  a `Widget` entry (`retractable = false`, `display.rs:641-649`), so a
  `\r` owned by a widget stays in `content_source`, and the following `\n` break
  is classified `LineBreak::Lf` even though `line.source` ends in `\r\n`.
- **Repro:**

  ```rust
  let pieces = [
      DecorationPiece { range: 0..1, kind: Text  { styles: EMPTY } }, // "x"
      DecorationPiece { range: 1..2, kind: Widget { node: 0, widget: Image } }, // "\r"
      DecorationPiece { range: 2..3, kind: Text  { styles: EMPTY } }, // "\n"
  ];
  DisplayMap::from_pieces("x\r\n", 0..3, &pieces, 0);
  // actual:   line.source 0..3, content_source 0..2, break_kind Lf
  // expected per docs: break_kind CrLf, content 0..1 (impossible while the
  // widget is atomic - the contract is self-contradictory here)
  ```

  `decorate_block` never produces a widget ending in `\r` (image node ranges end
  at `)`/`]`), so this is a `from_pieces`-contract issue, not a live pipeline
  bug.
- **Expected vs actual:** the module docs (`display.rs:46-53`) promise the `\r`
  of a CRLF is never content; the widget atomicity rule wins instead.
- **Fix:** document the exception ("a widget is atomic; if it ends in `\r` the
  following `\n` is an `Lf` break and the widget's bytes are content"), or
  reject widget ranges whose last byte is `\r` and whose next entry starts with
  `\n` in `from_pieces`, or treat the widget as the line break owner.

### F-AR-004 - Unchecked display arithmetic: `display_base = usize::MAX` panics in debug and silently wraps in release

- **Severity:** S4
- **Confidence:** high (demonstrated on both profiles)
- **Evidence:** `from_pieces` documents its panics as decoration bugs only
  (`display.rs:191-196`), but the display offsets are accumulated with plain
  `+` (`display.rs:254`, `:545`, `:548`, `:579-582`). With a valid tiling and a
  huge base the first width overflows.
- **Repro:** `DisplayMap::from_pieces("ab", 0..2, &[Text 0..2], usize::MAX)`.
  - debug: `panicked at display.rs:579: attempt to add with overflow`.
  - release: succeeds with `display() == 18446744073709551615..1` (inverted),
    `display_len() == 2` (wrapping subtraction), and
    `display_to_source(usize::MAX)` then panics at `display.rs:378`:
    `min > max. min = 18446744073709551615, max = 1` - a panic in a getter,
    far from the cause.
- **Expected vs actual:** expected either a documented precondition or a
  checked failure at construction; actual an overflow panic (debug) or an
  invalid `Range` that panics later (release).
- **Fix:** `checked_add` in the entry walk returning a documented panic (or
  saturating with a debug assert), and/or `assert!(display_base <=
  usize::MAX - total_width)` up front; a `debug_assert!(self.display.start <=
  self.display.end)` in the accessors would at least localize the failure.
  A real viewport chains bases from actual document lengths, so this is caller
  abuse rather than a live scenario.

## What held up

Every other documented invariant survived 200,000 random exactly-tiling piece
lists (plus 30,000 each on three more seeds) and 2,000 generated documents
through the full `BlockIndex -> decorate_block -> DisplayMap` pipeline at
several carets and display bases:

- **Tiling:** entries are ordered, non-empty, on char boundaries, tile the block
  source exactly and their display ranges are contiguous from `display_base`;
  every entry refines its piece (widgets exactly one entry) and hidden pieces
  only produce hidden/line-break entries.
- **Widths:** text width equals the UTF-16 length of its slice; hidden is 0;
  widget is 1; a visible break is 1 (LF) or 2 (CRLF); a hidden break is 0. The
  total display length matches the piece-derived cell count on every map.
- **Surrogate clamp:** no inverse ever left a char boundary; the second unit of
  an astral char always mapped to the pair start for both affinities; a
  mid-char source byte always snapped down to the char start (except strictly
  inside a widget, where the documented affinity jump applies).
- **Affinity:** the forward map was single-valued everywhere except widget
  interiors; `Before`/`After` were exactly the smallest/largest preimage for
  every display offset, including hidden runs, widget boundaries, block edges
  and zero-width lines; every display offset round-tripped through both
  affinities.
- **Widgets:** atomicity held for widgets containing newlines, at line
  starts/ends, adjacent widgets, and widgets at block edges; no line boundary or
  inverse ever landed strictly inside one.
- **Lines:** lines tile both coordinate spaces, content is nested, `\r\n` is one
  break (apart from F-AR-001/F-AR-003), no phantom line after a final `\n`, an
  empty block has no lines, and hidden breaks still end a line with zero width.
- **Clamping:** source/display offsets below and above the block (including
  `usize::MAX`) clamped to the documented ends on normal maps.
- **Base shift:** shifting `display_base` shifts every display range and leaves
  source ranges, kinds, lines and inverse results identical.
- **No panics** for any generated valid tiling other than F-AR-004; the repo's
  own `cargo test -p kern-core` is green, including the spec-corpus sweep.

## Observations (not findings)

- The map is by UTF-16 code unit, not grapheme cluster: combining marks, ZWJ
  sequences and flags are split at char boundaries. That is consistent with the
  brief ("display UTF-16"), but the view layer must do cluster-aware caret
  movement on top of it.
- At a hidden-break boundary `display_to_source(d)` (Before = smallest
  preimage) and `line_of_display(d)` (last line starting at or before `d`)
  deliberately disagree about which side of the break they pick. Both are
  documented; a consumer should not mix the default affinity with the line
  lookup without deciding which side it wants.
- Tabs are one UTF-16 unit, as documented; this map is not about columns.
