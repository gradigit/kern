# KU-win-032 technical review: outline overlay

Reviewer role: technical reviewer (read-only) · Date: 2026-12-12
Repository: `~/Projects/kern` (KU-win-032 changes uncommitted on top of `6b652e2`)

Reviewed: `windows/crates/kern-shell/src/{outline,app,overlay,paint,gdi,win32,lib}.rs`, the new
`windows/crates/kern-shell/tests/outline.rs`, `tests/quick_open.rs`, the brief/plan/build report,
and the KU-win-031 technical review for the expected depth. Severity is the impact if the finding
is real (Critical/High/Medium/Low); confidence is how sure I am it is real (High/Medium/Low).

**Summary: no correctness defect in the outline feature.** Seven low-severity findings: one
jump-target/UX question whose report justification is demonstrably inaccurate, one reproduced
pid-dependent quick-open flake (the test is faulty, not the code), one duplicated picker-open path,
one stringly-typed accept, one triplicated Win32 modal check, one gap in the committed test
coverage, and one doc/report precision item. The extraction is a clean pure read of the block
index, the quick-open suite passes unchanged after the `Picker` unification, and every gate I
re-ran passes except the two known flakes.

## Verification I ran (not taken from the report)

All in `windows/` unless noted:

| Check | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo test -p kern-shell --test outline --test quick_open` | exit 0: outline **14 passed**, quick_open **25 passed** |
| `cargo test -p kern-shell --lib outline` | exit 0: 10 passed |
| `cargo test --workspace --no-fail-fast` | **1008 passed, 2 failed, 4 ignored** across 67 suites: the `kern-bench` timing flake documented in `.swarm/program.md:11`, and `quick_open::reopening_after_a_filter_starts_at_the_first_row` (pid-dependent, see F-TR-002) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean (only the pre-existing `windres` warning) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | clean (only the pre-existing `windres` warning) |
| `cargo fmt --all -- --check` | exit 0 |

The full test log is at `.swarm/scratch/KU-win-032/review/workspace-test.log`; the focused run is
`focused-tests.log` beside it. I also built two read-only probes under
`.swarm/scratch/KU-win-032/tech-review-probe/` (path dependencies on `kern-shell`/`kern-view`,
separate target dir) to observe the jump behaviour the headless tests cannot show; their output is
quoted in F-TR-001. No tracked repository file was modified; the probes live in the unit's
scratch area.

Scope note: `git status` shows `windows/crates/kern-shell/src/{app,gdi,lib,overlay,paint,win32}.rs`
modified, `src/outline.rs` and `tests/outline.rs` added, and `.swarm/program.md` modified (the
orchestrator recording KU-win-031's commit and this unit). `windows/.swarm/` is older-unit scratch.
No `Cargo.toml`/`Cargo.lock` change, as the report says.

## Findings

### F-TR-001 - An outline jump lands before the Markdown markers; the report's "caret reads as the heading start" is false

- **Severity**: Low · **Confidence**: High
- **Evidence**: `outline.rs:87-90` (`source: range.start`, the block's first byte); `outline.rs:166-178`
  (the unit test pins `> ### Quoted` to offset 0 and `- #### Listed` to the `-`); `outline.rs:30-32`
  ("the display map collapses the hidden markers, so the caret reads as the heading's own start");
  `plan.md:16` ("source offset is the block start (**after markers**)"); `report.md:38-42` (same
  claim); `report.md:187-189` (the limitation, container-only); `kern-view/src/state.rs:32-36` and
  `950-954` (the layout is synced with `Reveal::caret` and `set_caret` settles at the caret).
- **Expected**: per the plan, the caret at the heading text (after `> `, `- `, `# `), so the next
  keystroke edits the heading.
- **Actual**: `set_caret(Caret::before(block_start))` keeps the source offset before every marker,
  and the caret reveal makes those markers visible. Probe output after accepting the row:
  `quote: caret=Caret { offset: 0, affinity: Before } caret-line runs=["> ## ", "Quoted"]`,
  `list: caret=Caret { offset: 13, affinity: Before } caret-line runs=["- #### ", "Listed"]`,
  `top: caret=Caret { offset: 0, affinity: Before } caret-line runs=["# ", "Top"]`,
  `nested: caret=Caret { offset: 0, affinity: Before } caret-line runs=["> - ### ", "Deep"]`.
  Typing one character then gives `"x> ## Quoted..."`, `"y- #### Listed..."`, `"z# Top"` and
  `"w> - ### Deep"` - the heading is demoted and the quote/list marker is displaced. A second probe
  confirms the reveal is caret-driven: a heading line away from the caret paints `["Two"]`, the
  caret line paints `["# ", "One"]`.
- **Fix**: decide the product semantics. If the caret should be on the heading, compute the first
  visible source offset (e.g. the innermost `Container::content_indent`, or display offset 0 mapped
  back with `Affinity::After` on a `Reveal::NONE` map) and use it for `source`/the row id. Either
  way, correct the doc/report sentence: the markers are revealed at the caret, they are not
  collapsed. Add an accept test for a container heading (and a top-level one) pinning the chosen
  offset, since today only extraction asserts it.

### F-TR-002 - `reopening_after_a_filter_starts_at_the_first_row` is pid-dependent; the full-suite gate is not reliably green

- **Severity**: Low · **Confidence**: High
- **Evidence**: `tests/quick_open.rs:142-162` (types `row-09`, expects `filtered() == [9]`);
  `tests/quick_open.rs:24-34` (the scratch directory name embeds the process id); `overlay.rs:82-88`
  (the haystack is `label + " " + detail`, and the detail is that directory).
  `.swarm/scratch/KU-win-032/review/workspace-test.log:1089-1112` from my full run: pid 1439031,
  `left: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]`, `right: [9]`. `report.md:143-146` claims
  "1010 passed; 0 failed"; `report.md:163-175` discloses the flake.
- **Expected**: a deterministic test.
- **Actual**: the pid can supply the `9` after `row-0` matched in the label, so every `row-XX.md`
  matches when the pid contains a `9`. **This is a faulty test, not a faulty program**: matching
  the detail is documented, intentional policy. The report's decision to leave it (citing a
  "program convention") is defensible only for the `kern-bench` flake already recorded in
  `program.md:11`; this one is not recorded there, and this unit refactored the very quick-open
  suite that fails.
- **Fix**: type `row-09.md` (the trailing `.md` cannot come from the directory detail), or build
  the fixture without a pid-bearing detail. If left, add it to `program.md`'s backlog and qualify
  the report's gate line ("green on a run whose pid does not contain 9").

### F-TR-003 - `open_quick_open` and `open_outline` duplicate the same prologue and open logic

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:2857-2881` and `app.rs:2883-2906`: identical composition cancel,
  find-unfocus/`last_replacement` clear, early return and `open_with` + `Repaint`; only the kind
  and the item builder differ. `app.rs:2990-3003` (accept) and `app.rs:3044-3061` (page keys) add
  per-kind arms.
- **Expected**: one open path parameterized by the page, so a third picker (the command palette
  the module docs promise) adds a kind, not a third copy.
- **Actual**: two near-identical functions; a third page would be a third copy, and a fix to the
  prologue (e.g. another composition rule) must be made twice.
- **Fix**: `fn open_picker(&mut self, kind: PickerKind, items: Vec<ListItem>, effects: &mut Vec<Effect>)`
  with small `recent_items` / `outline_rows` callers; optionally let `PickerKind` own the accept
  outcome as data.

### F-TR-004 - The outline accept is a stringly-typed round trip with a silent failure path

- **Severity**: Low · **Confidence**: High
- **Evidence**: `outline.rs:96-101` (the row id is `source.to_string()`); `app.rs:2996-3000`
  (`if let Ok(source) = item.id.parse::<usize>() { ... }`); `overlay.rs:277-284` (`accept` closes
  the overlay and returns the item).
- **Expected**: an invariant that cannot silently fail: the id was produced by the same module.
- **Actual**: if the parse ever failed (a future `set_items` on the outline page, a changed id
  format), the overlay still closes and nothing happens - no message, no caret move. The `if let`
  hides the violation instead of asserting it.
- **Fix**: at least `debug_assert`/`expect` with the invariant documented, or carry the source in
  a typed payload (`PickerKind::Outline` plus a parallel `Vec<usize>`, or an accept outcome enum).

### F-TR-005 - The Win32 modal check is now written three times, each listing the pages by hand

- **Severity**: Low · **Confidence**: High
- **Evidence**: `win32.rs:229-235` (WM_KEYDOWN: sheet, find, quick open, outline); `win32.rs:490-496`
  (link cursor: sheet, quick open, outline - no find); `win32.rs:1263-1272` (`modal_open` for IME:
  sheet, quick open, outline - no find).
- **Expected**: one place to ask "is a modal layer open" (with a find-bar variant), like
  `modal_target` on the app side.
- **Actual**: three hand-written `||` chains; the next page (command palette) must be added to all
  three, and a missed one silently breaks key dispatch, the cursor or IME for that page only.
- **Fix**: add `App::picker_open()` (or `App::modal_open()` and `App::keyboard_modal_open()`) and
  use it in all three sites.

### F-TR-006 - Three documented behaviors have no committed test (only out-of-tree probes)

- **Severity**: Low · **Confidence**: High
- **Evidence**: `tests/outline.rs:236-278` covers a jump downward only (`follow_caret`'s
  `rect.y < scroll` branch is untested through the outline); `app.rs:3013-3019` documents that
  `ClearRecentFiles` leaves the outline page alone, with no test; `tests/outline.rs:99-109` opens a
  document through `open_text`, not the host `Event::OpenPath` round trip. The builder's own
  scratch probe checks the missing cases (`.swarm/scratch/KU-win-032/probe/src/bin/state_probe.rs:106-169`),
  but it is not part of the suite and will not run in CI.
- **Expected**: the committed suite pins each documented behavior.
- **Actual**: they hold today but regress silently; the upward-scroll branch in particular has two
  distinct arms in `follow_caret` and only one is exercised.
- **Fix**: add a jump-up test (scroll to the bottom, accept an early heading, assert the scroll
  decreased and the caret is visible), a `ClearRecentFiles`-under-outline assertion, and one
  `Event::OpenPath` close test.

### F-TR-007 - Two doc/report statements are imprecise after the generalization

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:3112-3113` ("The quick-open panel's geometry") and `app.rs:3153-3154`
  ("The quick-open paint section") now serve both pages; `report.md:146` ("pre-existing ignores:
  spec_conformance (corpus), wrap_equivalence (slow corpus)") vs the actual four ignores
  (`workspace-test.log:475,689,1060,1061`: the golden-regeneration tests in `spec_conformance`,
  `wrap_equivalence` and the two `paint_plan_golden` ones).
- **Expected**: prose that matches the generalized `Picker` and the actual ignores.
- **Actual**: stale quick-open-only naming; the ignored tests are golden regenerators, not corpus
  tests (the corpus suites themselves run).
- **Fix**: rename to "list overlay" in those docs; correct the ignore sentence.

## Strengths

- **Extraction is a pure function of the block index, and the leaf rule is right.** Walking
  `blocks()` in order and taking `block.leaf` (not `kind`) gives `> ###`, `- ####` and nested
  containers the heading's own level; the clamping and the `None` range guard keep it total.
- **Display text reuses the editor's own display map.** `Reveal::NONE` + `display_text()` means the
  outline sees exactly what a caret-free render sees (container prefixes, hash runs, setext
  underline, inline delimiters, link destinations hidden; a widget as `U+FFFC`), and the
  whitespace normalization makes a multi-line setext heading one row. The empty-heading policy is
  explicit, implemented and tested.
- **Byte-offset semantics are documented and pinned.** The source is a byte offset (the `Caret` unit),
  the tests check char boundaries, strict document order and uniqueness, and the seeded test checks
  every source is a heading block start.
- **The `Picker` unification is real and preserved quick open.** One `ListOverlay` value plus a
  `PickerKind`, page switching in both directions, quick-open's 25 tests unchanged, and the
  quick-open page's accessor stops lying when the outline is the open page. The empty messages and
  footer are kind-owned, so the paint plan stays shared.
- **The routing table was consolidated.** `modal_target` is now the single precedence point and the
  sheet owns overlay events too (`Event::OutlineRequested` is in `is_overlay_event`), addressing the
  KU-win-031 F-TR-005 hazard; the stacking test exercises sheet > picker > find > editor, including
  Escape unwinding one layer at a time.
- **Paint reuse held.** No new GDI code; the outline goes through `OverlayPaint`/`OverlayRowPaint`,
  indentation survives end-elision because it is at the start of the label, the query budget
  subtracts the marker (the KU-win-031 F-TR-001 fix is in place), and the paint test pins counts,
  footer, row stacking, windowing and selected-row uniqueness.
- **The seeded test is genuinely strong.** Construction oracle for documents, `incremental ==
  full reparse` after random edits, structural invariants (increasing sources, heading leaves,
  unique ids, indentation), then a page/query model over 80 events per round asserting page state,
  paint agreement, no document edits under the modal, and caret-on-accept.
- **Honest split.** The report states what was observed on this host and what is type-checked only
  (Win32 plumbing, GDI), and the limitation list (raw display text, filterable indentation,
  snapshot semantics, container offset) matches the code.
- **Previous review findings were actually fixed, with tests that cite them** (F-TR-001/003/004/007/008
  of KU-win-031 appear by id in `quick_open.rs`, F-TR-006 in `overlay.rs`'s `set_items` test).

## Open questions (not findings against this unit)

1. **Jump target** (F-TR-001): heading text, block start, or line start? If the block start is
   intended, the report sentence should say so plainly and the typing hazard should be accepted.
2. **Indentation in the haystack**: a query beginning with spaces filters by level. A separate paint
   field (or matching only `text`) would avoid it; the plan chose the label.
3. **Level in `detail`**: `H2` would help scanning but halves the label width (the report asks).
4. **Empty message on an empty list with a query**: "No matching headings" vs "No headings" - the
   same question the KU-win-031 review raised for quick open.
5. **Empty heading**: placeholder vs skip - currently placeholder, and it is filterable.
6. **IME over the picker** has no test (inherited from quick open); the Win32 side could not be
   observed here anyway.
7. **Command palette**: with `PickerKind` private, each page still needs a public `Event` variant and
   a `ShellAction`; consider whether a public page enum is cleaner before the third one.

## Verdict

**Accept.** Every acceptance item is implemented and covered, the release build, host and GNU
clippy, GNU check and fmt pass, and the focused outline + quick-open suites pass (39 tests). The
full workspace run has two failures, both known and neither caused by this unit: the `kern-bench`
timing flake recorded in `program.md`, and the pid-dependent quick-open test - a test defect, not a
code defect, reproduced with pid 1439031. All findings are low severity: F-TR-001 needs a product
decision (and a corrected report sentence), F-TR-002 is a one-line test fix, F-TR-003/004/005 are
extensibility cleanups worth doing before the command palette, F-TR-006 is a small test expansion,
and F-TR-007 is prose. None blocks the unit.
