# KU-win-032 adversarial review - outline overlay

- **Unit:** KU-win-032 (outline overlay), repository `~/Projects/kern`
- **Reviewer role:** adversarial subagent (try to break heading extraction, jumping and picker state)
- **Date:** 2026-12-12
- **Tree:** working tree on top of `6b652e2` (KU-win-031). No repository source file was modified by this review.
- **Read:** `windows/crates/kern-shell/src/{outline,app,overlay,paint,gdi,win32}.rs`, `windows/crates/kern-shell/tests/{outline,quick_open}.rs`, `.swarm/units/KU-win-032/{brief,plan,build/report}.md`
- **Method:** read-only source review plus scratch probes in `.swarm/scratch/KU-win-032/ar-probe` (a cargo project over the workspace crates, own target dir; no repo file touched). Re-ran `cargo test -p kern-shell --test outline` (14 passed), `cargo fmt --all -- --check` and `cargo clippy -p kern-shell --all-targets -- -D warnings` (both clean).
- **Severity:** S1 blocker / S2 major / S3 minor / S4 cosmetic or test-hygiene.

## Findings

### F-AR-001 - A tab-indented line is listed as a heading (S3, confidence: high)

- **Evidence:** `kern_core::block_index::count_spaces` counts `\t` as one column (`block_index.rs:1083-1089`), and `block_index.rs:693-695` already documents that CommonMark expands a tab to the next tab stop, so the indentation guard can be off on tab-indented lines. The outline faithfully lists whatever the index calls a heading leaf, so it inherits this.
- **Repro:**
  ```rust
  let index = kern_core::BlockIndex::new("\t## tab\n");
  kern_shell::outline_items(&index)
  // observed: [OutlineItem { level: 2, text: "## tab", source: 0 }]
  // same for " \t## tab\n"
  ```
  (In the app: open `"\t## tab\n"`, press Ctrl+Shift+O, get one row `"  ## tab"`.)
- **Expected:** nothing - a tab at line start is four columns of indentation, i.e. an indented code block, not a heading.
- **Actual:** an outline row (and a jump target) for a code line. The unit's own test only covers four *spaces* (`empty_and_headingless_documents_have_no_items`).
- **Fix:** the real fix is tab-stop indentation in `kern-core` (outside this unit's OWN scope - kern-core is DENY). Within this unit: add the case to the report's limitations and pin the divergence with a documented (ignored or expected-failure) test in `outline.rs`, or at least a note.

### F-AR-002 - Unicode no-break whitespace is collapsed out of heading text (S4, confidence: high)

- **Evidence:** `heading_text` normalizes with `split_whitespace`, which treats U+00A0 (and all Unicode `White_Space`) as collapsible whitespace. The module docs say "whitespace-normalized", but NBSP is content in Markdown, not a line break.
- **Repro:**
  ```rust
  outline_items(&BlockIndex::new("# a\u{a0}b\n"))[0].text // observed: "a b"
  outline_items(&BlockIndex::new("# \u{a0}\n"))[0].text    // observed: "(empty heading)"
  ```
- **Expected:** the NBSP preserved (or at least the collapse called out explicitly); a user pasting the heading text as a query can still find it.
- **Actual:** `# a b` and `# a<NBSP>b` get the identical label `a b`, and a query containing the NBSP does not match the row (the query keeps its NBSP, the haystack has a space).
- **Fix:** normalize only real line structure (`\r`, `\n`, `\t`) and trim, leaving NBSP and other content whitespace intact - or document the NBSP collapse in the module docs and report.

### F-AR-003 - Deep-level rows paint as indentation plus ellipsis, with no heading text, on narrow windows (S4, confidence: high)

- **Evidence:** indentation is part of the label and is therefore consumed by the same elision budget as the text (`app.rs:3196-3199`, `elide` at `app.rs:3543`). Probe with `App::new(MockMetrics::monospace(), w, 240.0)` over `"# One\n\n###### Six\n"`:
  ```
  w=100: ["One", "  …"]
  w=120: ["One", "     …"]
  w=160: ["One", "          …"]
  w=240: ["One", "          Six"]
  ```
- **Expected:** some of the heading text stays visible; the indent should give way first.
- **Actual:** for levels with enough indentation the entire budget is spaces, and only `…` remains. The row is still selectable and the `> ` marker/selection fill identifies it, so it is cosmetic, not a navigation bug.
- **Fix:** cap the indentation at a share of the label budget (e.g. `min(2*(level-1), budget/3)`), or elide the indentation separately from the text.

### F-AR-004 - Duplicate headings are reordered by a filter, because the id tie-break is lexicographic (S4, confidence: high)

- **Evidence:** ids are decimal source-offset strings (`outline_rows`), and the shared overlay ranks exact ties by id string (`overlay.rs:336`, documented tie-break 4).
- **Repro:** document `"# Same\n\n# Same\n\n# Same\n"`, open the outline, type `same`; the filtered item ids are `["0", "16", "8"]`.
- **Expected:** document order `["0", "8", "16"]` (the rows are visually identical, so the only sensible order is where they are).
- **Actual:** `"16" < "8"` lexicographically, so the last heading is listed before the middle one; Up/Down in that filtered list follow the same order (Enter still jumps to the correct row, because the id is the source).
- **Fix:** zero-pad the id (or use a fixed-width encoding) so the string order equals the numeric order, or extend the overlay ranking to use the item's input index instead of the id as the last tie-break.

### F-AR-005 - Outline-specific test gaps (S4, confidence: high)

- **Evidence:** reading `tests/outline.rs`:
  - no outline-specific **reopen after filter** test (the KU-win-031 S2 class): it is only covered by the shared `overlay` unit test, the quick-open integration test, and probabilistically by the seeded outline driver;
  - no integration test for a **jump into a container heading**, although `plan.md` explicitly calls it "acceptable and testable" (only extraction is tested for containers);
  - no **upward jump** test: accept is tested jumping down and for an already-visible heading, but not from below the viewport back up;
  - no **multibyte prefix** source-offset test: the seeded oracle plants only ASCII before headings, and the post-edit check compares `outline_items` to `outline_items`, so a char-vs-byte mistake would cancel out;
  - no **CRLF** input test;
  - no **`a\n---` setext-vs-thematic** test (only `---` alone after a blank line);
  - no **tab indentation** test (it would fail today, see F-AR-001).
- **Repro:** `grep -n "reopen\|scroll\|é" windows/crates/kern-shell/tests/outline.rs` - the only scroll assertions are the downward and already-visible accepts.
- **Expected:** the attack cases above pinned in the outline's own test file.
- **Actual:** absent. The scratch probe verified all of them except the tab case actually behave correctly today (container jump caret = block start, upward jump scrolls to 0, multibyte source is a byte offset, CRLF normalized, `a\n---` is H2).
- **Fix:** add the cases to `tests/outline.rs` (they are cheap and all pass except the tab one).

### F-AR-006 - The pid-dependent quick-open flake is real, and only that test depends on it (S3, confidence: high; pre-existing)

- **Evidence:** `tests/quick_open.rs` `scratch_dir` embeds `std::process::id()`; `ListItem::haystack` is `label + " " + detail`; the detail is the scratch directory. Query `row-09` is a subsequence of the row-00 haystack whenever the pid contains a `9`, because the `9` can come from the directory after `row-00.md `. Demonstrated directly with the public matcher:
  ```
  subsequence_match("row-09", "row-00.md /repo/.swarm/.../reopen-1411794-0") == Some(0)  // pid has 9
  subsequence_match("row-09", "row-00.md /repo/.swarm/.../reopen-1412472-0") == None     // pid has no 9
  ```
  For a 7-digit pid the chance of at least one `9` is ~50%, matching the report's one-fail-many-pass observation and the observed `[0..=9]` instead of `[9]`.
- **Other tests depending on the pid/scratch path:** none. `duplicate_basenames_are_told_apart_by_their_directory` filters on the unique `Ψ`; `unicode_names_and_case_insensitive_queries_filter` has a single item; `long_paths_are_elided_to_the_panel` only asserts elision geometry; the seeded quick-open driver never asserts an exact filtered set; the settings tests do not filter paths. `reopening_after_a_filter_starts_at_the_first_row` is the only one.
- **Expected:** a deterministic filtered result.
- **Actual:** ~half of runs match all ten rows.
- **Fix:** in a separate maintenance unit: type `row-09.md` instead of `row-09` (`subsequence_match("row-09.md", ...pid with 9...) == None`, verified - no `.md` follows the pid), or assert on the selected item's id rather than the filtered index, or drop the pid from the scratch path. The unit correctly documented it instead of hiding it.

## What held up

Attacks that did not break the unit (scratch probes, `.swarm/scratch/KU-win-032/ar-probe`):

- **Extraction:** ATX 1-6 and setext 1-2; headings in blockquotes, lists and nested quote+list keep the leaf level; ATX closing hash runs; escaped opening and closing markers; inline emphasis/code/link markers stripped and images as `U+FFFC`; empty headings (`#`, `# #`, `## ##`) as a placeholder row; headings at 1-3 spaces indentation; four-space and fenced code excluded; 7 hashes and `#foo` are not headings; duplicate texts stay distinct rows; unicode/emoji/entities preserved as raw display text; CRLF; multibyte prefix gives the correct **byte** offset (verified `é🎉\n# h` -> source 7).
- **Setext ambiguity:** `a\n---` is H2, `a\n===` is H1, `---` alone and after a blank line is a thematic break, `# h\n---` adds no second heading, `- a\n  ---` is a setext H2 inside the item.
- **Ordering:** block starts strictly increasing and ids unique in the unit's fuzzed documents; no heading block shares a start.
- **Jump:** every heading of a 60-heading document accepted at viewport heights 240 and 100, caret exactly on the source, caret rect inside the viewport, scroll clamped; jumping from the bottom back to the first heading scrolls to 0; container headings, empty headings, setext headings, CRLF, the last heading, and 0x0 / 400x0 / 0x240 windows all behave (no panic; accept closes and lands the caret).
- **Picker state:** Ctrl+Shift+O opens/toggles; Ctrl+P and Ctrl+Shift+O switch pages without leaving a hidden list; the sheet swallows both shortcuts and the dedicated outline event; Escape unwinds sheet -> overlay -> find; a document open (including `OpenPath`) closes the outline; `ClearRecentFiles` leaves the outline page alone; reopen after a filter resets query and selection (50 cycles); Enter on an empty list stays open; a second accept is a no-op; `OverlayMove(i32::MIN/MAX)` stays in range; a 100 KB query over 200 headings is handled and cleared; composition/IME state is dropped consistently with quick open.
- **Paint:** for sizes 1x1, 40x30, 120x80, 400x240, 900x700 and empty/no-match/300-char queries: rect inside the client width, rows stacked inside the panel, exactly one selected row when rows exist, footer below the rows, count consistent with the state, empty rows exactly when nothing matches. The panel is painted above the status/find chrome and below the sheet, as documented.
- **Panics:** a 1 MB heading, empty documents, headingless documents, huge movement deltas, and zero-size clients produce no panic.
- **Seeded randomized test:** the extraction oracle is construction-based (independent of the implementation), and the event driver asserts after *every* event: page/query model, paint agreement, no document edit under the modal, and accept landing on the selected row's id. Its structural checker does reuse `block_byte_range` (self-referential for "source is a block start"), but the construction oracle independently pins the sources, so this is acceptable.
- **No folded/collapsed regions exist in this editor** (no fold feature in kern-view/kern-core), so the "heading inside a collapsed region" attack is not applicable.
- **Scope:** tracked source changes are confined to `windows/crates/kern-shell/**` (plus the new outline module/test); no `Cargo.toml`/`Cargo.lock` change. `.swarm/program.md` carries the program status-table update and `windows/.swarm/` is generated test scratch from earlier units - neither is unit source.

## Verdict

**pass-with-findings** - no S1/S2 defect was found in the unit's own deliverable; extraction, jump and picker state survived every adversarial probe. The S3/S4 findings are an inherited kern-core tab-indent divergence (F-AR-001), cosmetic text/ordering issues (F-AR-002/003/004), outline-specific test gaps (F-AR-005) and the confirmed pre-existing pid flake (F-AR-006).
