# KU-win-009 technical review

Unit: KU-win-009 (block-level decoration v2) · Reviewer: technical review subagent · Date: 2026-12-08

Scope reviewed (read-only): `windows/crates/kern-core/src/{decoration.rs,block_index.rs,definitions.rs,inline.rs,lib.rs}`, `windows/crates/kern-core/tests/{block_decoration.rs,decoration.rs}`, `.swarm/units/KU-win-009/{brief.md,plan.md,build/report.md}`. Scratch probes live under `.swarm/scratch/KU-win-009/` (a throwaway `probe` crate with a path dependency on `kern-core`).

Gate verification (run from `windows/`):

- `cargo build --release` - pass.
- `cargo test` - pass (all suites, including `block_decoration` 16/16 and `decoration` 7/7).
- `cargo clippy --all-targets -- -D warnings` - pass, no warnings.
- `cargo fmt --all -- --check` - pass.

Severity scale used below: **major** = acceptance criteria violation or a viewport-blocking defect; **moderate** = AC-adjacent behavior or design gap a renderer will hit; **minor** = polish, docs, test-strength.

---

## Findings

### F-TR-001 - Leaf markers with 1-3 leading spaces are never claimed (under-hiding)

- Severity: **major** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:566-567` (ATX), `:428-429` (setext), `:615-616` (fence). The block scanner does skip the indent: `windows/crates/kern-core/src/block_index.rs:803-811` (`count_spaces` then `indent < 4`).
- Expected: for valid CommonMark with up to three spaces of indentation relative to the container content, the leaf markers are hidden (`#`, `===`, fences), per AC-2. For example `"  # h\n"` should claim bytes 2..4 (`"# "`) as `HiddenBlock { HeadingHash }`, and ``"  ```\ncode\n```\n"`` should hide both fences.
- Actual (reproduced in the scratch probe): `"  # h\n"` and `"   # h\n"` decorate to a single `Text(0)` piece over the whole block; `"title\n  ===\n"` leaves the underline as text; ``"  ```\ncode\n```\n"`` produces **no** `CodeFence` claims at all - `fence_claims` returns early when `fence_open` fails on the indented opening line, so even the unindented closing fence stays visible. `">   # h\n"` claims `"> "` as `QuoteMarker` but leaves `"  # h"` as text. The block scanner classifies all of these correctly (`AtxHeading`, `SetextHeading`, `FencedCode`), so decoration and block model disagree.
- Fix: mirror the scanner's indent handling before leaf detection (`let indent = count_spaces(body.as_bytes(), 0); if indent < 4 { ... }` - note `count_spaces` counts tabs, `skip_spaces` does not), and offset the claim by that indent. Add these shapes to `edge_shapes_tile_with_valid_roles` plus a completeness assertion (see F-TR-009).

### F-TR-002 - Per-block definition-span scan is quadratic in document definitions

- Severity: **major** (performance / viewport viability) · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:362-376`, specifically `:366` (`definition_line_range(buffer, span)` is called for every span whose start is before the block end, before any intersection test) and `:462-479` (each call does rope conversions, `line_range`, an allocating `slice`, and a char scan).
- Expected: cost per block proportional to the block, or at least a cheap range comparison per non-intersecting span.
- Actual (measured with the probe, release build): a synthetic document with 2000 definitions and 4000 blocks takes **4.83 s** for one `decorate_block` pass (1252 us/block). Parsing the inlines for the same document is 5.6 ms. With 500 definitions it is 789 ms. The benchmark fixture contains **0** definitions, so `fixture_blocks_tile_under_block_decoration` cannot catch this. The report's statement that spans "stop at the block end instead of scanning the label map per block" (`build/report.md:23-26`) is true but understates the remaining prefix scan: every block still walks every earlier definition and pays the rope work.
- Fix: compute the extended span once (precompute extended spans per `DefinitionMap` revision, or cache in the index) and skip spans with `span.end <= block_range.start` before any rope work. A binary search by start (`partition_point`) plus the end check would make the common case O(log n) per block. Add a perf regression test with many definitions.

### F-TR-003 - `make_disjoint` is quadratic (re-sorts `taken` for every claim)

- Severity: **major** (performance) · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:696-719`, especially `:707-716` (`subtract(&claim.range, &taken)` scans the whole taken list, `taken.push(...)` followed by `taken = merge_ranges(taken.into_iter())` re-sorts and re-merges it for every claim).
- Expected: O(k log k) for k claims in a block.
- Actual (measured): one table block with 1000 rows x 4 columns costs **38.3 ms** per `decorate_block` call; 500 rows is 10.3 ms and 100 rows is 0.51 ms - clearly quadratic. This runs on every caret move for the visible table, so a large table makes typing stutter (a 5000-row table would be roughly a second).
- Fix: process claims in one sweep (sort by `(start, priority)` and assign each byte to the highest-priority owner), or maintain `taken` as an incrementally merged sorted structure instead of re-sorting it per claim. Add a large-table timing/regression test.

### F-TR-004 - Ordered task items never get a `TaskBox` (AC gap, documented)

- Severity: **moderate** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:531` (only claims a task box when `marker.task`), `windows/crates/kern-core/src/block_index.rs:1125` (`let task = !ordered && is_task_marker(rest)`). Probe with `kern_core::parse_with_offsets("1. [ ] todo\n")` shows pulldown emits `TaskListMarker(false)` at `3..6`, so GFM treats ordered items as task items too.
- Expected: AC-2 says task `[ ]`/`[x]` is rendered as a widget or styled marker, without restricting the list kind.
- Actual: `1. [ ] todo` gets only `HiddenBlock { ListMarker }` for `"1. "`; `"[ ] "` stays ordinary text. The report documents this (`build/report.md:188-189`) but it is still a gap against the AC.
- Fix: detect the task marker independently of `ordered` (in `parse_list_marker` or in the decoration's list branch), update the container `task` flag or add a separate one, and extend the role grammar test (its `has_task` check currently derives from the container path, so it would need the same fix).

### F-TR-005 - `TaskBox` carries no checked state; a widget would need an API change

- Severity: **moderate** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:205-207` (unit variant), `:531-539` (claim), `:186-188` (`Widget { node: usize, widget: WidgetKind }` is tied to an inline node). Report limitation: `build/report.md:185-187`.
- Expected: a renderer can draw a checkbox (checked/unchecked) from the decoration alone.
- Actual: a renderer must read the hidden source range (`[ ]` vs `[x]`) from the buffer to know the state - i.e. it must look inside a piece the model says is hidden.
- Recommendation: carry the state in the role (`TaskBox { checked: bool }`) - it stays `Copy`, costs nothing, and is a non-breaking change for this crate's own match sites. A widget is the cleaner end state for interaction, but `PieceKind::Widget` currently requires an inline `node: usize`, which block markers do not have; making it a widget means introducing a block-widget piece or making `node` optional. That is a larger API change and should be a separate decision. My recommendation is the checked payload now, block widget later.

### F-TR-006 - Container-prefix matching is duplicated from the block scanner

- Severity: **moderate** (maintainability) · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:487-549` (`container_prefix_claims`) duplicates the per-line container matching in `windows/crates/kern-core/src/block_index.rs:571-632` (`Scanner::process`, steps 1-2).
- Expected: `plan.md:6` says a "shared line-prefix matcher inspects each line's marker characters"; brief AC-2 wants hidden ranges prefix-derived from the block scanner.
- Actual: the low-level helpers are shared (`skip_spaces`, `count_spaces`, `is_blank`, `parse_list_marker`, ...), but the matching policy (lazy continuation, blank-line handling, continuation indentation, new-item updates) is re-implemented. F-TR-001 already shows decoration and the scanner disagreeing about what counts as a marker (there at the leaf indent, not in the container loop), and any future scanner change must be mirrored by hand or decoration silently drifts.
- Fix: extract the per-line container match into one shared function returning `(content_start, matched_containers)` (or at least add a differential test that compares decoration's content start with the scanner's for generated documents).

### F-TR-007 - `BlockMarkerRole::TablePipe` is unreachable in the public output

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:208-209` (public variant), `:330-334` (priority), `:803-812` (`dim` claims always emit `Text` or the original kind, never `HiddenBlock`). Test: `windows/crates/kern-core/tests/block_decoration.rs:250-253` (grammar arm that can never run) and `:784-791` (the seeded test deliberately expects only 9 hidden roles).
- Expected: every variant of a public role enum is either producible or clearly internal, and a renderer can identify what it received.
- Actual: `TablePipe` never appears in a `HiddenBlock` piece; a dimmed pipe is just `Text { styles: MARKER }`, indistinguishable from a revealed inline/block marker. The role grammar's `TablePipe` branch is dead test code.
- Fix: either emit `HiddenBlock { TablePipe }` with an explicit "dim, do not drop" hint in the piece contract, or keep the role private to `Claim` and remove it from the public enum; if renderers need to distinguish it, add a style bit or role to the text piece.

### F-TR-008 - Table code-span tracker diverges from CommonMark on escaped backticks

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:658-691` - the backtick branch (``if byte == b'`'``) toggles the code state with no check for a preceding backslash, and the whole lexer is hand-rolled instead of using the block's `InlineParse`.
- Expected: `| a | b |` pipes are styled; a backtick escaped with `\` does not open a code span, so later pipes in the row are still cell pipes.
- Actual (probe case "table backtick odd"): in a row whose first cell contains a backslash-escaped backtick before a pipe, the following pipes are not dimmed because the tracker believes a code span is open. (Purely cosmetic - pipes are never hidden - but it is a visible inconsistency.)
- Fix: count preceding backslashes before toggling, or better, derive code-span ranges from the already-parsed `InlineParse` nodes (`InlineKind::Code`) instead of re-lexing the row.

### F-TR-009 - Tests verify over-hiding but not under-hiding, and miss several reveal shapes

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/tests/block_decoration.rs:883-914` (edge shapes), `:703-756` (seeded generator), `:272-287` (`check_block`), `:649-651` (comment), `:784-791` (role coverage).
- Expected: the seeded property would fail on a valid Markdown block marker that stays visible, and the role grammar would hold for every generated document.
- Actual: the generator always puts block markers at column 0, and the edge shapes have no indented heading/setext/fence, so F-TR-001 passes. `check_block` only asserts that hidden pieces are not on the caret line; it never asserts that the line's markers were revealed (range equality), nor range stability across caret moves for block pieces. There is no CRLF `\r` affinity test (behavior is correct, but unpinned), no ordered-task test, and no container-hosted definition in the seeded corpus. The `Definition` grammar arm (`:258-267`) accepts only pieces inside a pulldown span or a `ReferenceDefinition` block, but decoration deliberately extends a definition to its line end; probing `"> [q]:\n> /u \"t\"\n"` produces a `Definition` piece `2..16` for span `2..15` in a `Paragraph` block, which that arm would reject.
- Fix: add the indented shapes (they fail today), ordered tasks, a container definition, `\r`/`\n` affinity, and a "revealed range == hidden range" assertion for each block piece. Consider a completeness oracle (every byte pulldown strips as block syntax must be hidden/revealed) rather than only the aggregate role count.

### F-TR-010 - `DefinitionMap::spans` doc says "every definition" but only effective definitions are stored

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/definitions.rs:232-239` and the map's first-definition-wins rule at `:186-197`; the limitation is acknowledged in `build/report.md:192-194`.
- Expected: docs match behavior.
- Actual: duplicate definitions are collapsed, so "every definition's source span" can read as "all definition text is hidden", while a duplicate definition inside a paragraph stays visible.
- Fix: say "every effective definition's span" and mention the duplicate limitation in the doc.

### F-TR-011 - Definition claims swallow continuation-line container prefixes; caret can land in fully hidden text

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:326-335` (Definition has top priority) and `:362-376`. Probe: `"> [q]:\n> /u \"t\"\n"` has span `2..15` (`"[q]:\n> /u \"t\""`), extended to `2..16`; the `"> "` at `7..9` is inside the `Definition` claim, so `Reveal::caret(8)` reveals nothing. The test comment at `block_decoration.rs:650` says "the quote marker can reveal".
- Expected: either the continuation line's `> ` reveals when the caret is on that line, or the behavior is stated and tested.
- Actual: the comment is wrong for continuation lines; a caret on line 2 sits in invisible text with no feedback. Hiding the definition is correct per AC-2, but the container prefix is not definition syntax.
- Fix: decide the intended behavior. Either exclude container prefixes from definition claims (let `QuoteMarker` claim them; the definition bytes stay hidden) or document that a multi-line definition hides its continuation prefixes too, fix the comment and add a test.

### F-TR-012 - Renderer-facing API cannot evolve without breaking matches, and cannot reuse cached parses

- Severity: **minor** · Confidence: **high**
- Evidence: `windows/crates/kern-core/src/decoration.rs:176-244` (`PieceKind`, `BlockMarkerRole`, `Reveal` with a public field), `:288-310` (`decorate_block` always calls `parse_inline_tree`), `windows/crates/kern-core/src/lib.rs:22-25` (re-exports).
- Expected: a renderer compiled against this API survives additive changes, and a hot caller can pass an already-parsed `InlineParse`/`DefinitionMap`.
- Actual: `BlockMarkerRole`/`PieceKind` are exhaustive enums (adding a role breaks downstream matches), `Reveal` exposes `caret` publicly (adding a selection field breaks struct literals), and there is no `decorate_block_with`. Note `InlineCache` stores `InlineSpan`s, not the tree, so it cannot feed this API at all. The report raises the prebuilt-parse question itself (`build/report.md:216-217`).
- Fix: `#[non_exhaustive]` on the renderer-facing enums plus constructors/accessors, and a `decorate_block_with(index, block_index, &InlineParse, reveal)` variant (the definition map is already cached on the index).

---

## Strengths

- **Right model choice.** Approach A (a dedicated `HiddenBlock { role }`) instead of sentinel `marker_of` values keeps block markers out of the inline coordinate system and gives renderers/diagnostics a meaningful role. The plan's rejected alternative was correctly rejected.
- **Tiling by construction.** `overlay` only splits and relabels the inline partition; every push helper rejects empty ranges. The tests confirm it, but the design itself makes gaps/overlaps structurally hard.
- **Sound reveal semantics.** Line-scoped block reveal with an explicit newline-affinity rule (a caret at `\n` belongs to the line it ends) is documented and pinned by `quote_markers_reveal_line_by_line`; reference definitions are never revealed, as specified.
- **Range stability reasoning.** Keeping non-definition block markers as one piece per claim (never merging) so a caret move flips kind but not range is the same discipline as the v1 marker rule, and it is documented at the point of implementation (`decoration.rs:972-1002`).
- **Genuine reuse where it matters.** The scanner's low-level matchers (`skip_spaces`, `count_spaces`, `is_blank`, `atx_heading`, `fence_open/close`, `setext_level`, `parse_list_marker`, `is_task_marker`, `is_table_delimiter`) are shared via `pub(crate)`, not re-implemented and not made public.
- **Coordinate discipline.** `BlockIndex::block_byte_range` puts the char/byte bridge in one documented place, and `DefinitionMap::spans` gives decoration a positional view instead of forcing it to walk the label-ordered map.
- **Priority model.** definition > container > leaf > cosmetic is explicit, and the widget-wins exception is documented rather than accidental.
- **Test design.** Independent oracles (pulldown text mask, hand-written role grammar, the block scanner's public model, tiling over source), seeded documents with nesting and CRLF, edge shapes where block and inline syntax meet, and a real-fixture sample. The v1 suite keeps its behavior and only widens its helper matches to `HiddenBlock`.
- **Report honesty.** All four gate claims reproduce, the limitations and open questions are candid (TaskBox payload, ordered tasks, duplicate definitions, no cache, selection reveal), and no file outside the unit's scope is in the diff.

---

## Verdict

**Changes requested.** The architecture is sound and the tiling/reveal contract is well designed, but F-TR-001 is a functional gap in the primary deliverable (valid indented headings, setext underlines and fenced code keep their syntax visible - in the fence case both fences), and F-TR-002/F-TR-003 are viewport-scale performance cliffs that the current fixture cannot expose. F-TR-004 is a documented AC gap. After fixing F-TR-001 and either fixing or explicitly bounding F-TR-002/F-TR-003, this is approvable; F-TR-005 through F-TR-012 are follow-ups that can be scheduled rather than blocking.
