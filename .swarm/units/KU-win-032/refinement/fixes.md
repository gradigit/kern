# KU-win-032 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-001 (Low, real UX)** An outline jump lands at the block start before the Markdown markers: accepting `> ## Quoted` gives caret 0 with `"> ## "` revealed, and typing yields `"x> ## Quoted"`. Fix: jump to the heading content start (after container and heading markers), and add tests for `# Top`, `> ## Quoted`, `- #### Listed`, `> - ### Deep`.
- **F-TR-002 / F-AR-006 (S4)** The quick-open `reopening_after_a_filter_starts_at_the_first_row` flake is a faulty test: the filter haystack includes the pid-bearing scratch directory, so `row-09` matches everything when the pid contains a 9. Fix the test (stable labels, no pid in the haystack) and re-run it repeatedly.
- **F-AR-002 (S4)** NBSP and other Unicode whitespace are collapsed out of heading text by `split_whitespace`, so a pasted-NBSP query cannot match its own heading. Preserve non-ASCII whitespace in display text.
- **F-AR-003 (S4)** On narrow windows, deep-level rows elide to indentation + `…` with no heading text left. Cap indentation or elide the text rather than the label.
- **F-AR-004 (S4)** Duplicate identical headings reorder under a filter because the id tie-break is lexicographic over decimal offsets. Use document-order (or numeric) tie-breaking.
- **F-TR-003/004/005 (Low)** Deduplicate `open_quick_open`/`open_outline`, replace the stringly-typed accept with a typed action (no silent failure path), and unify the triplicated Win32 modal check.
- **F-TR-006/007 / F-AR-005 (S4)** Add the committed-test gaps (jump up, `ClearRecentFiles`, `OpenPath` close, outline reopen-after-filter, container/upward jump, multibyte prefix, CRLF, `a\n---`) and correct the imprecise doc/report statements (heading start, gate reproducibility).
- **Regression S4** Document the Ctrl+Shift+O rebind (Open remains Ctrl+O; Outline is Ctrl+Shift+O) and the `quick_open()` overlay-reporting semantics.

## Deferred
- Tab-indented heading (F-AR-001): kern-core's tab-as-one-column indent model; a block-model unit.
- Command palette, DirectWrite pure half, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
