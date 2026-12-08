# KU-win-014 technical review

- **Unit:** KU-win-014 - `kern-view` M0: editor state, caret/selection, motions, edits, undo/redo, reveal-aware layout
- **Reviewer:** technical reviewer subagent (SubQ Savant), read-only on the repo
- **Date:** 2026-12-09
- **Verdict:** **pass-with-findings** - the unit delivers what the brief asks for and all gates reproduce, but one S2 affinity bug makes Home/End/word/vertical motion paint or skip the wrong wrapped line, and several S3 API gaps shape the shell unit.

Severity legend: **S1** blocks the unit, **S2** real correctness bug on plausible input, **S3** edge-case bug / contract or readiness gap, **S4** robustness, documentation or test-quality nit.

## Scope and method

Read: `windows/crates/kern-view/src/{lib,caret,command,history,state}.rs`, `src/bin/command-bench.rs`,
`windows/crates/kern-view/tests/{common/mod,motion_matrix,reveal,undo_redo,edit_roundtrip,randomized,viewport}.rs`,
`windows/crates/kern-layout/src/{lib,layout,hit}.rs`, `.swarm/units/KU-win-014/{brief.md,plan.md,build/report.md}`,
`.swarm/units/KU-win-013/refinement/ideas.md`, and the `Reveal`/decoration contract in
`kern-core/src/decoration.rs`.

Ran:

- `cargo test -p kern-view` - green (48 tests).
- `cargo test --workspace` - **391 passed across 30 test binaries**, exactly the report's count.
- `cargo clippy --workspace --all-targets -- -D warnings` - clean; `cargo fmt --check` - clean.
- `cargo run --release -p kern-view --bin command-bench` - reproduced: state-build p50 **254.4 ms**,
  move-right 281.3, move-down 291.3, insert 332.4, backspace 323.0, undo 321.6 ms p50, scroll 0 rebuilds/1000,
  mixed **3.918 commands/s** (the report says 3.617 at higher machine load; same order, same split).
- A scratch probe under `.swarm/scratch/KU-win-014/affinity-probe/` (path dependency on `kern-view`, no repo
  file touched) calling only the public API to pin the affinity behavior in F-TR-001.

Working-tree note: `.swarm/program.md` is modified (the orchestrator's KU-win-014 bookkeeping row and the
KU-win-013 acceptance hash), not the builder. Every builder change is inside OWN (`windows/crates/kern-view/**`,
`windows/Cargo.{toml,lock}`, `kern-layout/src/{layout,lib}.rs`).

## Assessment summary

| Check | Result |
|---|---|
| API design | Solid core (`Caret`, `Selection`, `Command`, `EditOutcome`, `History`), but the command set is not yet sufficient for a real shell: no select-all, word delete, indent, clipboard policy for visible text, composition state or history seal (F-TR-003, F-TR-004). |
| Undo grouping | Documented precisely in `history.rs:1-22` and the code matches; run-based grouping is robust and tested. The missing piece is a public way for the shell to close a run (F-TR-003). |
| Reveal-aware layout placement | **Right layering.** `Reveal` is a layout input (`layout.rs:117-126,145-158`), the "which caret reveals what" policy stays in the view (`state.rs:22-31`), and existing callers keep `Reveal::NONE` via delegation. Matches KU-win-013 ideas 1.5/3.4. |
| Architecture / dirty set | Every caret-offset change or edit rebuilds the whole layout (~305-367 ms measured). The dirty-set contract is exactly `document_dirty \|\| caret.offset != revealed_caret` (`state.rs:337-341`); it is sufficient to drive a future `LayoutEngine::sync`, but it is whole-document, exact-offset keyed and conflates resize with edit (F-TR-005, F-TR-006). |
| Correctness | Caret normalization, clamping and block ownership are carefully handled; the affinity policy at shared soft-wrap boundaries is wrong in the view (F-TR-001). |
| Tests | Strong for an M0 (generated docs, reference model, randomized replay, layout freshness oracle), but the motion matrix chains motions instead of testing them independently, and soft-wrap boundaries are untested (F-TR-008 to F-TR-010). |
| Performance / report honesty | Numbers reproduced within machine-load noise; test and clippy counts are exact. The report's "one full layout build per edit" understates the normalization path (F-TR-005). |

## Findings

### F-TR-001 - Affinity at shared soft-wrap boundaries: the caret paints on the wrong line, so Home/End/word/vertical motion stall or skip a line

- **Severity:** S2
- **Confidence:** high (demonstrated through the public API with the scratch probe)
- **Evidence:** `state.rs:595-617` (`move_line` starts from `line_at_source`, then hit-tests with `Affinity::Before` at 614-616), `state.rs:620-636` (same in `move_page`), `state.rs:670-704` (`line_edge` returns `Before` for starts and `After` for ends), `state.rs:741-760` (dispatch), `hit.rs:86-105` (`caret_line`: `Before` at a soft boundary stays at the previous line end), `hit.rs:58-76` (`offset_at_point_with`). The report documents the ownership rule at `report.md:217-220` but not the visual consequences.
- **Expected vs actual:** on `"aaaaaaaaaaaaaaaa"` at width 40 (lines `0..5`,`5..10`,`10..15`,`15..16`):
  - Down from column 0: expected the caret on line 1 at x=0, y=20; **actual `offset 5, Before`, painted x=40, y=0** - no visual movement.
  - Down from `Before(5)` (painted at line 0 end): expected line 1 end; **actual `offset 15`, painted y=40** - line 1 is skipped.
  - Home from a wrapped continuation (offset 7): expected x=0, y=20; **actual `offset 5, Before`, painted x=40, y=0** - jumps to the previous line's end.
  - End from offset 2: expected x=40, y=0; **actual `offset 5, After`, painted x=0, y=20** - jumps to the next line's start.
  - WordRight onto a boundary: **painted one line above the word it selected.**
  Hard line boundaries are correct (Down from 0 in `"abc\ndef\n"` gives offset 4 at y=20), because `caret_line` only keeps `Before` upstream for soft boundaries.
- **Fix:** make motions return a caret owned by the intended target line instead of blindly using `Before`: at a line start use `After`, at a line end use `Before` (or add `Layout::line_at_source_with(source, affinity)` and an owned-caret helper). Use the same policy for mouse placement (`offset_at_point` defaults to `Before`). Add motion-matrix cases on documents that wrap, including hanging whitespace.

### F-TR-002 - `EditOutcome::needs_repaint` is false after a scroll or viewport change

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `command.rs:72-88` (`needs_repaint` = document/selection/layout flags), `state.rs:299-304` (`Scroll`, `ScrollTo`, `SetViewportHeight` touch `self.scroll`/viewport but leave the outcome default), `state.rs:475-485` (`follow_caret` changes scroll after the outcome was computed).
- **Expected vs actual:** a `Command::Scroll` that moves the viewport must repaint, but `needs_repaint()` returns `false`; the same holds for a viewport resize that changes the visible lines, and for a no-op motion whose `follow_caret` jumps the scroll back to the caret. The benchmark itself shows scroll does no layout work (`rebuilds 0/1000`) - it still changes what is on screen.
- **Fix:** add a `scroll_changed`/`viewport_changed` field to `EditOutcome`, set it in the scroll/viewport commands and in `follow_caret` when the offset moves, and include it in `needs_repaint`. Add a test asserting the flags for scroll, resize, no-op motion and a same-line move.

### F-TR-003 - No public history-run boundary: the shell cannot close a typing run

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `history.rs:133-136` (`seal` is `pub(crate)`), `state.rs:310-313` (only commands seal), `history.rs:1-22` (grouping docs).
- **Expected vs actual:** run grouping (typing forward, backspacing backwards, deleting at one spot) is exactly what a shell wants, but the grouping boundary is "any non-edit command". A shell receiving focus loss, a timeout, a save or a toolbar action cannot seal the run except by faking a non-edit command (`Scroll(0.0)`). There is also no clock input, so a pause never breaks a run; grouping is purely adjacency-based.
- **Fix:** expose `EditorState::seal_history()` (or a `Command::SealHistory`), and document that the shell decides time/focus boundaries. Add a test that a sealed run starts a new undo step.

### F-TR-004 - The command set is not yet sufficient for a real editor shell

- **Severity:** S3 (API-sufficiency gap for the next unit, not an M0 defect)
- **Confidence:** high
- **Evidence:** `command.rs:40-70` (the complete `Command` enum), `caret.rs:54-103` (`Selection`), `state.rs:192-197` (`selected_source` is the only clipboard hook).
- **Expected vs actual:** a real shell needs at least: **select-all** (not expressible as one command; only `set_selection` from outside the trace), **word delete** (Ctrl+Backspace/Delete - only single-unit deletes exist), **indent/outdent** (Tab/Shift+Tab), **clipboard commands or a copy policy** (`selected_source()` gives the Markdown flavor only; the ideas' product default "Copy = what you see" needs display-text extraction and a display-range API), **caret placement commands** for mouse (`set_caret` exists as a method, not a command, so click policy lives in the shell), **IME composition state** (`SetComposition`/commit), **multi-cursor hooks**, and **history seal** (F-TR-003).
  The brief explicitly defers clipboard, IME and multi-cursor, so those are acceptable M0 gaps; select-all, word delete, indent and composition-free caret commands are cheap and not excluded.
- **Fix:** add `Command::SelectAll`, `Command::{DeleteWordBackward,DeleteWordForward}`, `Command::{Indent,Outdent}` and `Command::SetCaret(Caret)`/`SetSelection` at minimum; model `Composition { display_range, text }` in the state now if IME is the next shell unit. A `copy_text(&Layout, &Selection, Flavor)` policy (Plain = display text, Markdown = source) would close the clipboard hook.

### F-TR-005 - An edit can rebuild the full layout twice, and the report's per-edit cost is understated

- **Severity:** S3
- **Confidence:** high
- **Evidence:** `state.rs:825-832` - `apply_edit`, then `rebuild_layout` to normalize the raw caret, then `normalize_caret`, then a second `rebuild_layout` when the normalized offset differs from the revealed one. The documented cost is one build per edit (`state.rs:30-31`, `report.md:200-204`).
- **Expected vs actual:** normalization can move the caret after an edit (inserting `\r` before an existing `\n`, or editing inside a revealed link destination so the caret snaps out of the widget), in which case the command pays two full document layouts (~600+ ms on the 3.8 MB fixture). The report says one.
- **Fix:** document the worst case now; in the incremental unit the second build is nearly free because only the reveal of the caret's block changes. A cheaper M0 option is to normalize against the new map and rebuild only if the reveal actually changed (it already only rebuilds when the offset changed - the point is to state the 2x cost honestly). Add a bench class that forces the path.

### F-TR-006 - Dirty-set contract: whole-document, exact-offset keyed, and resize conflated with edit

- **Severity:** S3 (architecture readiness)
- **Confidence:** high
- **Evidence:** `state.rs:65-72` (`revealed_caret`, `document_dirty`), `state.rs:337-341` (`sync_layout`), `state.rs:256-262,305-308` (width change sets `document_dirty` without a document change), `kern-core/src/decoration.rs:29-31,72-73,986-994` (inline reveal is per node, closed interval; block markers are line-scoped), `report.md:104-111`.
- **Expected vs actual:** the entire dirty set is one boolean plus one offset: rebuild iff `document_dirty || caret.offset != revealed_caret`. That is enough to drive a future `LayoutEngine::sync(&index, Reveal::caret(offset))` without changing the state's public API, so incremental layout is addable - but the key over-invalidates: any Right press inside a plain paragraph has an identical reveal and still rebuilds the whole document (~305 ms). `document_dirty` is also misnamed - it is "layout dirty" (width changes set it with no document change).
- **Fix:** rename to `layout_dirty` (or split width generation from edit), and in the incremental unit key block reuse on `(id, content_hash, effective_reveal, definitions)` per KU-win-013 ideas 1.1 - the effective reveal is derivable from the caret offset, so the view contract stays. Write the contract down as an invariant (e.g. "the layout is always the full build at `(index, width, Reveal::caret(revealed_caret))`") instead of prose.

### F-TR-007 - AC-2 grapheme atomicity is not met (documented, inherited from kern-layout)

- **Severity:** S3 (acceptance criterion not fully met, documented)
- **Confidence:** high
- **Evidence:** `brief.md:26` ("left/right (grapheme and hidden-marker atomicity)"), `report.md:206-208` (admits no grapheme clusters), `kern-layout` invariant 13 in KU-win-013 ideas (an atom is a char, not a cluster).
- **Expected vs actual:** a press must never stop inside a grapheme cluster; actual stops are display units, so `"e\u{0301}"` yields two caret stops (the combining mark is a zero-width stop). Astral pairs, widgets and hidden runs are atomic - surrogate and hidden-marker atomicity hold; cluster atomicity does not.
- **Fix:** this cannot be fixed in the view alone: extend the metrics contract to carry cluster boundaries (KU-win-013 ideas 4.3, `reduce_clusters`) and consume them in atomization/word motion. Add the combining-mark regression test now with a mock that returns base+mark advances, so the gap is pinned rather than discovered later.

### F-TR-008 - The motion matrix is a chain, not a matrix

- **Severity:** S3 (test strength)
- **Confidence:** high
- **Evidence:** `tests/motion_matrix.rs:23-30` - the caret is set once per char boundary (`state.set_caret(...)` at line 25), then every motion is applied in sequence to the result of the previous one.
- **Expected vs actual:** the test is named "every_motion_from_every_caret" but a motion is only applied from the intended offset for the first entry of `MOTIONS`; afterwards it starts from wherever the previous motion landed. An order-dependent bug in one motion can hide or fabricate failures in the next.
- **Fix:** re-set the caret before each motion (`state.set_caret(caret)` inside the loop; `EditorState` is not `Clone`). Add `Command::Select` motions to the matrix and assert the selection stays ordered and legal.

### F-TR-009 - The randomized replay has no independent text oracle, and the layout oracle is partial

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `tests/randomized.rs:32-82` (invariants and undo/redo parity, no reference model), `tests/randomized.rs:10-30` (fresh-layout comparison only checks block count, line count, total height), `tests/edit_roundtrip.rs:132-196` (the `Reference` model is plain text only and excludes `Join`/`Undo`).
- **Expected vs actual:** AC-2 asks the seeded randomized test to assert "document text equals a reference String model"; the replay only compares the document with its own undo state. The reference model exists in another file over a different command subset, and the fresh-layout oracle would not catch a wrong line range or per-line height at the same count.
- **Fix:** in the replay, maintain a reference `String` for the commands a naive model can predict (Insert, Backspace at plain boundaries, Enter/Join on plain text, undo/redo stack snapshots) and compare after every command; compare the full `LineBox` source/display ranges of the fresh layout, not just three totals.

### F-TR-010 - Coverage gaps: soft-wrap boundaries, Select affinity, resize commands, non-monospace metrics, outcome flags, and a missing invariant

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `tests/common/mod.rs:147-163` (MOTIONS), `tests/motion_matrix.rs` (no test moves through a soft-wrap boundary for Up/Down/Page/Home/End/Word - this is why F-TR-001 is invisible), `caret.rs:40-45` (selection affinity is documented but untested), no test uses `Command::SetWidth`/`SetViewportHeight`, every test uses `MockMetrics::monospace` (`tests/common/mod.rs:9-21`) so the generic `M: TextMetrics` path and fractional advances are unexercised, no test asserts `EditOutcome` fields, and `state.rs:1085-1135` checks caret/anchor/head individually but never `caret == selection.head`.
- **Fix:** add a wrapped-line motion test per direction (it fails today - good), a selection that exactly covers a hidden run, resize command tests, a fractional/proportional `MockMetrics` flavor, `EditOutcome` assertions (see F-TR-002), and `assert_eq!(self.caret, self.selection.head)` in `invariant_violations`.

### F-TR-011 - `lib.rs` claims same-line commands do no layout work; the code rebuilds on every offset change

- **Severity:** S4 (documentation)
- **Confidence:** high
- **Evidence:** `lib.rs:22-24` ("A command that keeps the caret on the same line does no layout work"), contradicting `state.rs:26-31` ("rebuilt when ... the caret offset changed ... even two offsets on one line can decorate differently") and `state.rs:337-341`. The bench shows `move-right` rebuilding 10/10.
- **Expected vs actual:** the crate-level doc says line-scoped invalidation; actual invalidation is exact-offset.
- **Fix:** reword `lib.rs` to match: a command that does not change the caret offset or the document does no layout work; any offset change rebuilds (conservatively).

### F-TR-012 - Setter methods and `Command` variants of the same operation disagree on sealing and caret following

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `state.rs:256-262` (`set_width` seals and settles, which follows the caret) vs `state.rs:305-308` (`Command::SetWidth` rebuilds but `follow` is false, `state.rs:277-288`); `state.rs:241-254` (`scroll_to`/`set_viewport_height` do not seal) vs the same commands through `apply`, which seal (`state.rs:310-313`).
- **Expected vs actual:** the same logical operation leaves different history/follow state depending on the entry point.
- **Fix:** have command arms delegate to the methods (or drop the methods' extra behavior) and document one policy.

### F-TR-013 - Metrics are stored twice and cloned into every layout rebuild

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `state.rs:56` (`metrics: M` on the state) plus `Layout<M>` owning its own metrics (`layout.rs:86-94`), cloned on every rebuild at `state.rs:324-329`; the whole impl is bounded by `M: Clone` (`state.rs:86`).
- **Expected vs actual:** the state and the layout hold the same metrics; for a DirectWrite-backed metrics type this is a clone per keystroke and an extra `Clone` bound on the API.
- **Fix:** read metrics from the layout (`self.layout.metrics()`) or store `Arc<M>` and let `Layout` share it.

### F-TR-014 - `block_containing` duplicates `Layout::block_for_source`

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `state.rs:376-389` reimplements the partition-point + clamp logic that exists (crate-private) at `layout.rs:445-456`.
- **Expected vs actual:** two copies of the boundary-ownership rule can drift; KU-win-013 ideas 3.4 item 1 already asked for a public `Layout::block_at_source`.
- **Fix:** make `block_at_source` public in `kern-layout` and delete the view copy.

## Strengths

- **Caret/selection model is small and honest.** `Caret { offset, affinity }` and `Selection { anchor, head }` keep affinity on both ends, `range()` is ordered, `is_collapsed` deliberately ignores affinity, and the semantics are documented (`caret.rs:15-103`).
- **Motions are built on the display map**, so hidden runs, widgets, surrogate pairs and tabs are atomic without special cases; boundary ownership is handled explicitly (`last_stop_before`, `state.rs:399-420`) and the word class is documented.
- **Legality is centralized** in `normalize_caret`, and `invariant_violations`/`assert_invariants` are used across the suites - a strong testability seam for a headless state machine.
- **Undo grouping is documented and matches the code**: run adjacency (forward inserts, backward backspaces, deletes at one spot), everything else its own step, redo cleared on a new edit, caret+selection restored (`history.rs:1-22,56-79`; `state.rs:1033-1070`). Unit and integration tests cover grouping, redo invalidation and checkpoint parity.
- **Reveal layering is right:** `Reveal` is a layout input, the view owns the policy, and `build`/`build_with_metrics` keep `Reveal::NONE` by delegation (`layout.rs:113-158`). No Win32, no rendering, `#![forbid(unsafe_code)]`, deterministic and generic over metrics.
- **The benchmark is honest and reproducible**: scroll 0 rebuilds/1000, all editing classes rebuild 10/10, mixed throughput 3.918 vs the report's 3.617 commands/s at higher load. The report states the fixture, the load and the limitations instead of claiming a clean number.
- **The report is candid** about the M0 costs and gaps (full rebuild, grapheme clusters, line-local Join, no clipboard/IME, CRLF policy, affinity ownership, bench noise).

## Verdict

**pass-with-findings.** All gates reproduce (391 tests, clippy/fmt clean, release build, benchmark recorded), the brief's acceptance criteria are met except grapheme atomicity, which is documented and inherited from `kern-layout`, and the layering decisions (reveal in layout, policy in view, headless state machine) are the right ones.

Before the shell wires keyboard and mouse input, fix **F-TR-001** - it is the only S2 and it makes Home/End, word and vertical motion visibly wrong on wrapped lines. **F-TR-002/F-TR-003/F-TR-004** should shape the shell unit (repaint flags, a history seal, select-all/word-delete/indent and clipboard/composition policy). The remaining findings are test-strength, documentation and small-duplication polish.
