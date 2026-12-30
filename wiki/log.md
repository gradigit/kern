# Event log

## 2026-12-30
* **Windows**: [Checkpointed the Windows port](raw/windows-2026-12-30-checkpoint.txt) on local main with multi-paragraph callouts, session handling and an opt-in clipboard test. Recorded the UI Automation timeout and station permission failure.
* **Windows**: Matched Mac grouping in [fractions and roots](raw/windows-2026-12-30-math-operands.txt) and kept nested commands intact when replacing rendered operands.
* **Windows**: Honored Windows wheel settings and reduced scrolling work through [pixel-verified reuse of DirectWrite glyphs](raw/windows-2026-12-30-glyphs.txt).
* **Windows**: Kept status, Find and Settings labels intact at grapheme boundaries. [Measured both cached and changing text](raw/windows-2026-12-30-status.txt) in a private Windows bitmap and the running editor.
* **Windows**: Exposed rendered tasks as [undoable checkboxes](raw/windows-2026-12-30-uia-tasks.txt) with state and position notifications. Verified them with an independent Windows client after correcting its handling of borrowed event data.
* **Windows**: Removed the 32,000-unit [link and image field limit](raw/windows-2026-12-30-link-fields.txt) and verified a full saved link on both renderers.
* **Windows**: Verified native field names and values from a separate Windows client, including the [previously unnamed Find and Replace fields](raw/windows-2026-12-30-control-names.txt).
* **Windows**: Kept [Find, status and picker labels](raw/windows-2026-12-30-control-font.txt) readable at all document zoom levels and showed the end of long filter text.
* **Windows**: Verified [native caret](raw/windows-2026-12-30-caret.txt) positioning, focus transfer, clipping and IME composition on both Windows text paths.
* **Windows**: Limited [Windows presentation](raw/windows-2026-12-30-paint.txt) to damaged rows and changes in scrollbar pixels, fixed quote overdraw and measured both wheel and Page Down.
* **Windows**: Added [code block controls and native syntax colors](raw/windows-2026-12-30-code-controls.txt), verified linked UI Automation ranges and timed a 38 MB listing.
* **Windows**: Added opt-out spelling with explicit corrections, desktop menu coverage and [worker timing](raw/windows-2026-12-30-spelling.txt).
* **Windows**: Matched [rendered Shift+Enter](raw/windows-2026-12-30-line-breaks.txt), including list continuations and independent table cell breaks, and compared large-document timings.
* **Windows**: Matched rendered [list editing](raw/windows-2026-12-30-list-editing.txt) and verified the keyboard workflow in DirectWrite and GDI.
* **Windows**: Open [relative documents and heading links](raw/windows-2026-12-30-document-links.txt) in Windows tabs and send bare domains to HTTPS.
* **Windows**: Apply [four-column Markdown tab stops](raw/windows-2026-12-30-tab-stops.txt) to the Windows editor, heading sidebar and export.
* **Windows**: Separated UI Automation test client startup, picker operations and COM shutdown in [native timings](windows-bring-up.md).
* **Windows**: Preserved Markdown for rendered Copy and Cut, including attachments and selected inline formatting. [Windows command checks and timings](raw/windows-2026-12-30-clipboard-private.txt).
* **Windows**: Matched Mac heading anchors with the approved legacy fallback. Fixed sidebar navigation and stale keyboard previews. [External Windows probes](raw/windows-2026-12-30-anchors.txt) and [local lookup measurements](raw/windows-2026-12-30-anchors.csv).
* **Windows**: Reading formatted selections reuses parsed links and can process independent blocks concurrently. [Isolated Windows results](raw/windows-2026-12-30-clipboard-selection.txt).
* **Windows**: Faster large selections, whole-document Markdown export and paste. [Windows clipboard measurements](raw/windows-2026-12-30-clipboard-copy.txt).
* **Windows**: Word selection, movement and deletion follow visible Markdown across styles, links, table cells and page boundaries. [Native and model results](raw/windows-2026-12-30-rendered-words.txt).
* **Windows**: Recorded [120 repeated picker checks](raw/windows-2026-12-30-picker-rounds.csv) after an intermittent external UI Automation timeout.
* **Windows**: Matched [whole-word and line selection](raw/windows-2026-12-30-selection.txt), continued drag scrolling and Unicode word movement on Windows.
* **Windows**: Limited [image previews](raw/windows-2026-12-30-preview-paths.txt) to relative paths under the document folder and opt-in HTTPS. Tested a retargeted NTFS junction and a private TLS listener.
* **Windows**: Selected full link-time optimization for release builds after [alternating native runs](windows-benchmark-harness.md#timing-the-application) on the same fixture.
* **Windows**: Verified [large-document UI Automation content](raw/windows-2026-12-30-range-contents.txt) across process boundaries and recorded the single-call failures.
* **Windows**: Added [IME input to all three Windows filters](raw/windows-2026-12-30-filter-ime.txt) and prevented late compositions from editing a new input target.
* **Windows**: Restored whole labels in [narrow Windows flowcharts](raw/windows-2026-12-30-flowcharts.txt) and kept graphemes together through wrapping and shortening.
* **Windows**: Combined grouped Undo and Redo into single index updates, narrowed exact dirty comparisons and [verified the desktop histories](raw/windows-2026-12-30-history.txt).
* **Windows**: Reused Source search pages, the sidebar index and link definitions. [Windows timings and controls](windows-benchmark-harness.md) include both views.
* **Windows**: Exposed commands, headings and recent files to UI Automation and [verified the actions and event stream](raw/windows-2026-12-30-pickers.txt).
* **Windows**: Offer [Open recent file](windows-rewrite.md#review-notes-for-the-windows-editor) in the command palette while Ctrl+P opens the file chooser.
* **Windows**: Keep the original through [Windows replacement failures](windows-rewrite.md#review-notes-for-the-windows-editor) and show the recovery path if another writer occupies the target.
* **Windows**: Reuse unchanged [rendered Find sections](windows-rewrite.md) across edits and release the editor index before parsing. [Undo, Replace and overlapping typing](windows-benchmark-harness.md#timing-the-application).
* **Windows**: Retry [transient settings file locks](windows-rewrite.md#review-notes-for-the-windows-editor) seen while changing editor views.
* **Windows**: Start [Quick Open](windows-rewrite.md#review-notes-for-the-windows-editor) beside the active document and preserve Find button clicks across native focus changes.
* **Windows**: Format selected paragraphs in a single undo step and keep the active Find selection on close. Preserve the entire document on [unrepresentable formatting](windows-rewrite.md#review-notes-for-the-windows-editor).
* **Windows**: Include the consumed empty brackets of [collapsed link and image references](windows-rewrite.md#review-notes-for-the-windows-editor) in rendered selection and dialog edits.
* **Windows**: Reuse the UTF-8 file allocation for uniform line breaks and compare [saved bytes](windows-rewrite.md#review-notes-for-the-windows-editor) incrementally. [Uniform and mixed line-ending measurements](windows-benchmark-harness.md#timing-the-application).
* **Windows**: Reuse the decoded file for [reference resolution](windows-rewrite.md) and limit the parser input when the surrounding Markdown allows it. [Paired desktop runs](windows-benchmark-harness.md#timing-the-application).
* **Windows**: Compute large block summaries concurrently and refresh page metadata on edit. [Timing and CPU tradeoffs](windows-benchmark-harness.md#timing-the-application).
* **Windows**: Wait for actual raster pixels and completed exports in the [native regression suite](windows-bring-up.md).

## 2026-12-29
* **Windows**: Checkpoint the Windows port on local main. Reuse the [rope leaf for line queries](../windows/crates/kern-core/src/buffer.rs) and keep the [existing timing gate](raw/windows-2026-12-29-lines.txt).
* **Windows**: Handle mixed reading directions in [editor geometry](windows-rewrite.md) and exercise client hits through [UI Automation](../windows/crates/kern-shell/examples/uia_probe.rs).
* **Windows**: Include locked crate and compiler notices in the [Windows packages](../windows/packaging/README.md) and check them on upgrade.
* **Windows**: Preserve formatted clipboard selections, convert RTF and HTML, and add Paste as Plain Text
  - [Copy, paste and UI Automation](windows-rewrite.md) · [Native format references and decision](raw/windows-2026-12-29-clipboard.txt) · [Limitations](../windows/LIMITATIONS.md)
* **Windows**: Stream indexed accessibility ranges and eliminate temporary per-glyph paint lists
  - [Design and measurements](windows-rewrite.md) · [CPU harness](raw/windows-2026-12-29-painting.txt) · [Windows ranges](raw/windows-2026-12-29-ranges-small-runs.csv)
* **Windows**: Enable UI Automation selection, scrolling and undoable Markdown replacement
  - [Provider contract](windows-rewrite.md) · [Windows client output](raw/windows-2026-12-29-uia-client.txt) · [Limits](v1-scope.md)
* **Windows**: Reuse the live block index without trapping the editor behind search readers
  - [Revocation, input bursts and retained Find pixels](windows-rewrite.md#shipped-implementation) with [paired native measurements](windows-benchmark-harness.md#timing-the-application). A [test pauses a reader across an edit](../windows/crates/kern-view/tests/find.rs).
* **Windows**: Bound repeated work on escaped Markdown
  - [Inline parser](../windows/crates/kern-core/src/inline.rs) now visits parser openings in sequence, excludes earlier escape leaves and checks visible parent ranges by position. [Local input, probe and raw timings](raw/windows-2026-12-29-inline-escapes.txt) include 24,000 links with both label and destination escapes. Tests compare the tree, span and full-scan answers.
* **Windows**: Stream and compact Markdown Find positions
  - [Search implementation and exploratory paired runs](windows-rewrite.md#shipped-implementation) cover source ownership, accent boundaries, worker joins and replacement. [The Windows driver](../windows/scripts/measure-windows.cs) now identifies the specific command and process state on a timeout.
* **Windows**: Match font fallback, theme clearing and application menus
  - [Native typography and exit behavior](windows-rewrite.md#shipped-implementation) with [DirectWrite observations](raw/windows-2026-12-29-font-designs.txt).
* **Windows**: Add opt-in sign-in and the notification icon
  - [Desktop lifecycle and redirected profile tests](windows-rewrite.md#shipped-implementation) with [primary references](raw/windows-2026-12-29-background.txt).
* **Windows**: Scroll wide tables independently
  - [Layout and tests](windows-rewrite.md#shipped-implementation) keep wrapping by default and add a table scrollbar in Editing settings. [Native input references](raw/windows-2026-12-29-table-input.txt).
* **Windows**: Edit individual formula terms through rendered Find
  - [Math token correspondence](../windows/crates/kern-core/src/math/mapping.rs) and [Windows behavior choices](windows-rewrite.md#shipped-implementation) for Find, startup and wide tables.
* **Windows**: Move large Find jobs off the Windows message thread
  - [Search revisions and native timing](windows-rewrite.md#shipped-implementation) with [paired samples](raw/windows-2026-12-29-search-runs.csv) and [host data](raw/windows-2026-12-29-search-environment.json).
* **Windows**: Full-document Find and Replace
  - [Desktop Find](windows-rewrite.md#shipped-implementation) covers displayed phrases, Markdown source, accent folding and a single undo across all matches. [Dependency inventory](../docs/dependencies.md).
* **Windows**: Find keyboard navigation
  - [Windows Find](windows-rewrite.md#shipped-implementation) supports the [F3 command family](../windows/USAGE.md#find-and-replace), selection seeding and per-document search recall.
* **Windows**: Wrapped and centered equations
  - [Windows rendering](windows-rewrite.md#shipped-implementation) keeps long formulas intact in prose and tables and gives standalone equations independent baselines. [Usage](../windows/USAGE.md#equations).
* **Windows**: Keep the standalone layout comparison and portable guide intact
  - [Decision-node geometry](../windows/crates/kern-layout/tests/diagram_modes.rs) reserves label clearances in editor diagrams only. [The original layout comparison](../windows/crates/kern-layout/tests/wrap_equivalence.rs) and [packaged link check](../windows/crates/kern-shell/tests/docs.rs) pass with unchanged reference data.
* **Windows**: Preserve source on Save and offer conversion in File → Export Markdown
  - [Decision](raw/windows-2026-12-29-save-policy.txt) · [format choices](../windows/USAGE.md#exporting-a-markdown-copy) · [snapshot, encoding and open-file checks](../windows/crates/kern-shell/tests/file_lifecycle.rs)
* **Windows**: Added the optional official Mermaid renderer with cached PNGs
  - [Settings](../windows/USAGE.md#diagrams) and [cache tests](../windows/crates/kern-shell/src/image/official.rs) cover activation, width changes, cancellation and failed output.
* **Windows**: Render Mermaid sequences and choose between native and text diagrams
  - The [geometry tests](../windows/crates/kern-layout/tests/diagram_modes.rs) cover four flow directions, self-messages, Unicode, narrow views and guide clearance. The [editor parser](../windows/crates/kern-core/src/mermaid/editor.rs) checks all three sequence fixtures.
* **Windows**: Load visible local and optional web images off the Windows UI thread
  - [Projection tests](../windows/crates/kern-shell/tests/images.rs) cover duplicate image references, undo coalescing, folder changes and scroll anchoring. [The native gate](../windows/scripts/test-ui-windows.ps1) checks opt-in, cancellation and opt-out with a loopback PNG.
* **Windows**: Reuse Markdown references across edits in unrelated paragraphs
  - The [block scanner](../windows/crates/kern-core/src/block_index.rs) keeps untouched reference owners across paragraph splits and handles a trailing backslash safely. [Generated edits](../windows/crates/kern-core/tests/definition_edits.rs) compare the cached map with independent resolution. See [Windows measurements](raw/windows-2026-12-29-references-runs.csv) and [conditions](raw/windows-2026-12-29-references-environment.json).
* **Windows**: Provide modeless native Settings and Mac task rendering preferences.
  - [Appearance and Editing](../windows/kern.rc) cover installed fonts, centered width, projections, task presentation and hit targets. [Tests](../windows/crates/kern-shell/tests/document_layout.rs) exercise typing, undo and switching to a retained sparse view. The [native suite](../windows/scripts/test-ui-windows.ps1) drives the dialog controls.
* **Windows**: Port the 29 named themes and JSON importer and follow Windows system colors.
  - The [generated palettes](../windows/crates/kern-shell/src/theme/presets.rs), [settings checks](../windows/crates/kern-shell/tests/settings.rs) and [native tests](../windows/scripts/test-ui-windows.ps1) cover named and imported themes. The [layout tests](../windows/crates/kern-shell/tests/document_layout.rs) also cover nested quotes that continue across visual lines.
* **Windows**: Added wrapped table cells, image scaling, cross-page navigation and inline code pipes
  - [Geometry and source ownership](windows-rewrite.md) · [native edit and accessibility checks](../windows/scripts/test-ui-windows.ps1)
* **Windows**: Preserved rendered Markdown across large layout pages and kept code header input in the body
  - [Paging and editing invariants](windows-rewrite.md) · [Windows diagnostic](windows-benchmark-harness.md)
* **Windows**: Desktop icon regression check
  - [Resource test](../windows/crates/kern-shell/tests/packaging.rs) compares the shared icon ID in the host with the resource script and checks the [top-level class](../windows/crates/kern-shell/src/win32/frame.rs) that consumes it.
* **Windows**: Heading sidebar and Windows keyboard conventions
  - [The heading index](windows-rewrite.md) supports a resizable native list, source edits and tab changes. [Windows keyboard references](raw/windows-2026-12-29-shortcuts.txt) document shortcuts for panes, file locations and Explorer. [Timing evidence](windows-benchmark-harness.md) records the cost of rebuilding references on sidebar redraws.
* **Windows**: Windows and tab lifecycle
  - [Desktop controls](windows-rewrite.md) preserve a document's native editor across tab switches and detaching. The [Windows scope](v1-scope.md) now covers several files. The [process benchmark](windows-benchmark-harness.md) waits for child painting as well as the main window.
* **Windows**: Editing links and local image paths
  - [Windows dialogs](windows-rewrite.md) use parser label boundaries. The [packaging script](../windows/scripts/package-windows.ps1) checks resource IDs before staging. Reusing a Cargo target between checkouts with identical package versions picked up an older `kern.res` with no dialog. Use a separate target directory for control builds.

## 2026-12-27
* **Windows**: Font selection, zoom and native menu routing
  - [Windows controls](windows-rewrite.md) include a font chooser and clickable settings. [The window test](../windows/scripts/test-ui-windows.ps1) can check preference changes in its isolated profile. [File menu dispatch](../windows/crates/kern-shell/src/win32.rs) now distinguishes Reload from Exit, which had shared ID 106.
* **Windows**: Giant lines and source view
  - [Large document handling](windows-rewrite.md) covers single constructs and literal line packing. [Editing regressions](../windows/crates/kern-shell/tests/oversized_blocks.rs) exercise hard line and word movement across offscreen pages, edits around both types of fence, CRLF, graphemes, undo and view reuse. The [window script](../windows/scripts/test-ui-windows.ps1) accepts `-CheckLarge` for generated files.
* **Windows**: File changes and opt-in autosave
  - [File handling](windows-rewrite.md) records the reload and save protocol. [Tests](../windows/crates/kern-shell/src/app/files.rs) cover edits on either side of replacement, disk conflicts with preserved timestamps, deleted files, encoding changes and an open document switch.
* **Windows**: Native image decoding and retained pixels
  - [Local images](windows-rewrite.md) now use Windows codecs for four additional formats. [Damage tracking](../windows/crates/kern-shell/src/paint.rs) and [GDI paint](../windows/crates/kern-shell/src/gdi.rs) share one rounded pixel boundary between neighbors. Outward rounding can make DirectWrite draw the same antialiased edges twice.
* **Windows**: Native reading surface and table editing
  - [Windows implementation](windows-rewrite.md) records fitted table geometry, native callout projection, syntax colors and shared DirectWrite and GDI paint. The [typing tests](../windows/crates/kern-shell/tests/rendered_editing.rs) now exercise redo of a backward selection.
* **Windows**: Rendered editing as the default
  - [Product intent](product-intent.md) and [editing behavior](windows-rewrite.md) now distinguish rendered, hybrid and literal editing. A [generated cross-mode program](../windows/crates/kern-shell/tests/randomized.rs) found a restored redo caret inside a collapsed image. Both history directions now recheck endpoints.
  - The [process timing guide](windows-benchmark-harness.md) links raw smoke data for an intermediate build with on-demand layout. See [geometry output](raw/windows-2026-12-27-geometry.txt) for the native text range checks.
* **Windows**: Large documents and application timing
  - [Layout policy](windows-rewrite.md) records when the interactive editor uses estimates, which positions need preparation and how to verify visible geometry. The [Windows benchmark guide](windows-benchmark-harness.md) distinguishes the process test from library timing.
* **Windows**: Native editing, file protection and packaging
  - Distinguished [Windows implementation and original proposal](windows-rewrite.md) and [platform editing modes](product-intent.md). [Source view](../windows/crates/kern-view/src/state.rs) shares the rope and undo history and anchors the visible page to a source location across a switch.
  - Fixed a [selection regression](../windows/crates/kern-shell/tests/document_layout.rs) when undoing a source edit in rendered view. [Generated tests](../windows/crates/kern-shell/tests/randomized.rs) replay edits and history across both views. [Cut](../windows/crates/kern-shell/tests/editing.rs) now waits for clipboard success and [saving](../windows/crates/kern-shell/tests/file_lifecycle.rs) checks for external changes.
  - Updated [Windows scope](v1-scope.md) and [Windows evidence](windows-bring-up.md) for the real DirectWrite and GDI app, Korean IMM and DPI checks, Windows automation, per-user setup and remaining manual checks. These supersede the earlier installer and host-validation blockers.
  - Linked the MSVC C runtime into the [Windows x64 executable](raw/windows-2026-12-27-imports.txt). [Packaging](../windows/scripts/package-windows.ps1) checks the machine type and rejects builds that require the Visual C++ redistributable.
  - The [native test matrix](../windows/BRING-UP.md) now covers editing and packaging. [Benchmark CLI tests](../windows/crates/kern-bench/tests/cli_contract.rs) verify the regression verdict against measured values. The benchmark policy is unchanged.
  - A recycled process ID reused a previous symlink during the [atomic save test](../windows/crates/kern-shell/src/file.rs). The [shared fixture helper](../windows/crates/kern-shell/tests/common/dirs.rs) reserves a new directory on every run. The [Quick Open test](../windows/crates/kern-shell/tests/quick_open.rs) checks both slash styles on its own Unicode directory.
  - The [desktop test](../windows/scripts/test-ui-windows.ps1) checks a saved source edit and undo in rendered view on eight fixtures. Its captures exposed missing arrowheads and overlapping labels. See the [corrected flowchart](raw/windows-2026-12-27-flowchart.png) and [layout tests](../windows/crates/kern-layout/src/mermaid.rs).
  - The [GDI fallback](raw/windows-2026-12-27-gdi.png) uses a separate font for normalized math. The [Windows font test](../windows/crates/kern-shell/src/gdi.rs) covers subscript glyphs and formula widths in body text and headings at three DPI settings.

## 2026-12-26
* **Perf**: KU-win-058 vendored parser capacity tuning + Windows dependency policy
  - Vendored `pulldown-cmark` 0.13.6 under `windows/vendor/pulldown-cmark` via `[patch.crates-io]` with only two capacity heuristics patched (tree start floor 128 -> 32 in `firstpass.rs`; `links` starts `Vec::new()` in `parse.rs`) and documented in `PATCHES.md`; disabled unused default `html`/`getopts` features (lock drops `getopts`, `pulldown-cmark-escape`, `unicode-width`). Added `windows/crates/kern-core/tests/parser_capacity.rs` covering >32-node trees and 64 reference links, and documented the Windows/Rust dependency and vendoring policy in `docs/dependencies.md`. Deterministic 37.9 MB fixture probes (270,960 blocks / 547,440 lines, height `11095800.000`, checksum `053c2612e7444c7b` unchanged): `cache.parse_tree_with_source` 2,624,191 -> 2,512,471 allocs (-4.26%) and 4,410.3 -> 913.0 MB (-79.30%); `LayoutEngine::new` 3,963,772 -> 3,852,052 allocs (-2.82%) and 5,316.7 -> 1,819.4 MB (-65.78%); `parsealloc` `Parser::new_ext` 16,682 -> 2,252 B/blk (-86.51%). Workspace 1,406 passed / 0 failed / 4 ignored (including pinned `spec_conformance` 2 passed / 1 ignored); host+GNU clippy, GNU check and fmt clean; Windows MSVC release rebuilt and reinstalled (SHA-256 `9a03aef5d476fc81fcf69769c9f3bbecfc3f25b4a2201897857e399d6465cf69`).
* **Perf**: KU-win-057 decoration/display allocation cut (compact pieces, scratch reuse, output buffer threading)
  - Compact `DecorationPiece` (boxed widget payload), reusable `DecorationScratch` + public `decorate_into`/`decorate_block_with_source_into`, borrow-free `BlockLine`, in-place disjoint-claim merge and widget subtraction, stack-backed `visit_segments` (stable equal-range fallback), pre-sized owned `DisplayMap` entries and allocation-preserving math `collapse_whitespace`, with one reusable decoration output buffer threaded through `WrapScratch` -> `block_map` -> `DisplayMap`. Deterministic 37.9 MB fixture probes (270,960 blocks / 547,440 lines, height `11095800.000`, checksum `053c2612e7444c7b` unchanged): `LayoutEngine::new` 5,381,628 -> 3,963,772 allocs (-26.35%) and 6,474.6 -> 5,316.7 MB (-17.88%); decoration 4.63 -> 1.67 allocs/block (-63.9%), display map 6.362 -> 4.256 allocs/block (-33.1%); parse unchanged. Workspace 1,404 passed / 0 failed / 4 ignored; host+GNU clippy, GNU check and fmt clean; Windows MSVC release app rebuilt and reinstalled.
* **Perf**: KU-win-056 inline parse allocation cut (in-place single-slot storage, scratch frame reuse, ordered tree build)
  - Public single-slot `InlineChildren`/`InlineRanges` wrappers, in-place `shift_and_merge` with unsorted fallback, inline index/range stacks, in-place escape raw-region scanning, 0/1-child span fast paths, permutation-free ordered tree build and one reusable `Vec<Frame>` fold buffer per `InlineCache` cut deterministic allocations on the 37.9 MB fixture (270,960 blocks / 547,440 lines, height `11095800.000`, checksum `053c2612e7444c7b` unchanged): `InlineCache::parse_tree_with_source` 17.41 -> 9.68 allocs/block and 4,934.4 -> 4,410.3 MB (-44.4% allocs); `LayoutEngine::new` 27.59 -> 19.86 allocs/block and 6,998.7 -> 6,474.6 MB (-28.0% allocs). Reference-link callback returns empty borrowed strings and `link_target` uses `CowStr::into_string`/definition fields (no duplicate clones). New regression tests cover wrapper iteration/membership, sorted/unsorted/adjacent range merging, and scratch reuse equivalence. Host+GNU clippy `-D warnings`, GNU check and fmt clean; workspace 1,393 passed / 4 ignored with 1 pre-existing load-timing flake (`cli_contract` baseline compare threshold, passed standalone on rerun).

## 2026-12-24
* **Perf**: KU-win-055 cold open/build allocation cut (chunked scanner, definition prefilter, inline/decoration/display/cache pre-sizing)
  - Cold open/layout fixed costs at 37.9 MB (270,960 blocks / 547,440 lines) cut without changing output (height `11095800.000`, checksum `053c2612e7444c7b` identical): `BlockIndex::new` allocations 1,393,350 -> 557,594 (-60.0%) / 255.9 -> 165.4 MB via a reusable scanner line buffer and direct chunked FNV-1a hash + `]:` marker + bracket-depth scan (new chunk-straddling regression test). `DefinitionMap::from_index` now only triggers the whole-document pulldown parse when `]:` lives in a paragraph/reference-definition leaf, so code/heading/table markers no longer fire it: `definitions` 1,653.9 ms / 3,542 allocs / 983.3 MB -> 0.5-0.7 ms / 0 allocs (differential prefilter test added). `LayoutEngine::new` allocations 14,521,263 -> 7,476,193 (-48.5%) / 8,221 -> 6,998 MB via inline single-slot children/ranges, streaming decoration segments, paragraph-like `block_claims` fast path, pre-sized display/slot lines, and lazy `InlineCache` span slices (single lookup on span hits). Host+GNU clippy `-D warnings`, GNU check and fmt clean; workspace 1,390 passed, 4 ignored, 1 pre-existing load-timing flake (`fixture_line_perf` 15.37 ms vs 8 ms budget at load ~52-57; standalone rerun passes). `cli_contract` passed after review caught and fixed a double-lookup `InlineCache::parse` regression.
* **Perf**: KU-win-054 owned decode and chunk-streaming find
  - `decode_file_owned` reuses the file-read `Vec` as UTF-8 text for the common BOM-less LF path and `DecodedFile::round_trips` (computed during decode) removes the full-document `encode` comparison from open; paired 37.9 MB benchmark: decode+encode compare median 331.8 -> 13.5 ms (24.6x). `normalize_line_endings`/`encode_with_encoding` are single-pass and borrow LF input. Find bar caches a `TextBuffer` rope snapshot (O(1) clone) and scans chunks with byte/Unicode KMP (`FindState::set_query_in_buffer`, `refresh_in_buffer`, `replace_one_in_buffer` over a copy-on-write rope) instead of flattening 38 MB per query; paired find `"the"` median 116.3 -> 40.1 ms (-65.5%), `"alpha"` 263.9 -> 232.0 ms. End-to-end `shell-bench` open A/B was dominated by shared-host load (14.7-59.4 s; load 54-111) and not claimed; workspace 1,386 tests passed with 3 pre-existing load-timing flakes (`fixture_line_perf`, `cli_contract`), clippy host+GNU, GNU check and fmt clean.
* **Perf**: KU-win-053 single-copy block source and allocation-free open path
  - `DisplayMap` now owns each block's source once (removing `BlockSlot.text`/`BlockData.source`/`slot_text`); `decorate_block_with_source` and `InlineCache::*_with_source` thread the already-sliced block source + byte range instead of reslicing the rope and looking up `char_to_byte` per block. Mermaid fences check the true source (fixes diagrams after non-ASCII text); code/indented/rule blocks skip pulldown parse; `html_tag_name` requires a leading `<` (fixes `- [Table ...]` misclassification); `Block::definition_relevant` cached at construction; `TextMetrics` `*_into` hooks + reusable `WrapScratch` avoid per-line vector allocations. Open-time A/B on the 37.9 MB fixture: 29-39% faster across 3 alternating pairs (median 8,051.6 -> 5,097.4 ms, -36.7%); `command-bench` state-build median 24,780.1 -> 16,415.0 ms (-33.8%); edit latency flat. 1,379 per-crate tests passed (one pre-existing load-sensitive `fixture_line_perf` timing flake), clippy host+GNU, GNU check and fmt clean.

## 2026-12-22
* **Perf**: KU-win-052 in-place suffix splice in BlockIndex::apply_edit
  - `BlockIndex::apply_edit` no longer drains the suffix into three temporary vectors and pushes it back: it splices the replaced range in place (`Vec::splice`) and shifts the kept suffix in one pass, with zero suffix moves when the replaced block count matches. `command-bench` at 37.9 MB (270,960 blocks): insert p50 0.66-0.72 -> 0.139 ms, backspace 0.65-0.69 -> 0.128 ms, undo ~0.65 -> 0.110 ms, mixed 4,380 -> 20,390 commands/s. `shell-bench` 10 runs / 2 warmup: command_mix p50 126.445 -> 33.797 ms (CV 1.37%; 37x vs KU-win-049's 1,257 ms), variance gate passed on all rows; per-event text ~0.22 ms, backspace/redo ~0.59 ms. 1,373 workspace tests pass.
* **Perf**: KU-win-051 rope-snapshot dirty check
  - `App::saved_text` is now a `TextBuffer` rope snapshot; `TextBuffer::eq_buffer` compares rope chunks and proves shared chunks equal by address, so a cancelled edit returning to the save point is O(changed chunk), not a 38 MB scan. `shell-bench` command_mix p50 at 37.9 MB: 207.311 -> 126.445 ms (10 runs, variance gate passed); backspace/redo ~3.5 -> ~1.7 ms per event. Also gated shell-bench per-event attribution behind `KERN_BENCH_MIX_ATTRIBUTION` to restore the empty-stderr contract (fixes 3 `shell_bench` tests). 1,373 workspace tests pass.
* **Perf**: KU-win-050 lazy suffix shifts and Fenwick prefix counts
  - `LayoutEngine` no longer rewrites trailing slot ranges or flat line/display prefix arrays on same-count edits: `RangeShifts` Fenwick suffix-add trees record the delta lazily and `BlockCounts` Fenwick trees update one block in O(log n); caret/revealed blocks outside the reparse window are point-fixed. `RangeShifts::reset_at` cancels a slot's local shift before storing an absolute range (fixes a saturation bug at position 0 exposed by the randomized undo/redo suite). `shell-bench` command_mix p50 at 37.9 MB: 1,257 -> 207.311 ms; `command-bench` mixed 4,380 commands/s. 32 incremental layout tests pass.

## 2026-12-17
* **Perf**: KU-win-049 per-event attribution of the command mix
  - `shell-bench` now times each event class of its command mix. At 37.9 MB (20 steps, first run): text 205, backspace 272, undo 185, redo 271, down 59, up 56, left/right < 1 ms. Per event that is 10-16 ms per edit while the editor command itself is ~2.3 ms, so the residual linear cost is App-level per-edit bookkeeping spread across every edit - no single dominant phase remains. Backspace/redo are worst (same-length edits: the exact dirty comparison scans 38 MB). Next target: a content digest or incremental text mirror for the dirty check.
* **Perf**: KU-win-048 reveal-only sync is O(window)
  - Caret moves no longer audit every slot: when the index revision and the layout request are unchanged, the lineage contract says the blocks are unchanged, and only the blocks around either caret (plus previously revealed ones) are re-keyed and rebuilt. `command-bench` p50 at 37.9 MB: move-right 5.21 -> 0.008 ms, move-down 7.04 -> 0.485 ms, mixed 202 -> 1,092 cmd/s; at 3.8 MB mixed 2,679 -> 4,435 cmd/s. `shell-bench` command_mix: 5x 794 -> 348 ms, 10x 1,915 -> 1,163 ms (the remaining linear share is the edit path's deliberate audits and the exact dirty comparison). New regression test asserts a <= 5 block window, <= 3 rebuilt blocks and equality with a fresh full layout on a 10k+ block document.
* **Perf**: KU-win-047 exact rope comparison in the dirty check
  - The shell's dirty check no longer materializes the document on same-length edits: `TextBuffer::eq_str` compares the rope's chunks byte-wise against the saved text (exact, allocation-free, early exit). Headless attribution: the view engine is ~3 ms per edit and 5-7 ms per caret move at 37.9 MB, while shell-bench command_mix is linear (70 / 794 / 1,915 ms at 1x/5x/10x) - the shell event path, not the engine, carries the O(n) cost. The change removes a 38 MB transient allocation per same-length edit but did not move the 10x mix (1,885 ms, within noise); the dominant cost is the engine's O(n) reveal-only sync on caret moves, recorded as the next target.
* **Unit**: KU-win-046 native Mermaid flowchart renderer accepted
  - A fenced `mermaid` block that parses as a flowchart renders as one tall atomic widget: typed parser in `kern-core` (nodes/shapes/edges/labels/direction, caps 4 KiB / 64 nodes / 128 edges), deterministic cycle-tolerant layered layout in `kern-layout`, paint model with node rects, edge polylines, arrowheads and labels through GDI geometry and the DirectWrite text sink, five contrast-checked diagram roles. Anything invalid or unsupported falls back to the exact code block (A/B tests). Windows capture: 1,306 node-border + 482 edge pixels for a valid flowchart vs 1/21 artifact pixels for the fallback. 45 new tests; 1,366 Linux tests in the builder run, re-verified on the combined tree at 1,367 passed / 0 failed / 4 ignored with clippy (host + GNU), the GNU check and fmt clean.
* **Unit**: KU-win-045 math rendering accepted
  - Inline and block `$...$` / `$$...$$` math render as normalized Unicode text from a portable LaTeX normalizer (`\frac` -> `a/b`, `\sqrt` -> `√`, Greek/operators, `x^2` -> `x²`), atomic in the display map, source revealed on the caret's line, export unchanged. Approximation, not TeX: documented in LIMITATIONS.md. Windows capture: 556 math-hue pixels vs 0 in the escaped control.
* **Packaging**: Inno Setup definition committed
  - `windows/packaging/kern.iss` (per-user install under `%LOCALAPPDATA%\Programs\Kern`, docs, shortcuts, uninstaller) plus `README.md` covering the portable zip, the verified per-user scripts and the `signtool` steps. Compilation needs Inno Setup installed; signing needs a certificate - both manual/credential steps.

## 2026-12-13
* **Bench**: Claim-safe Windows packet achieved (KU-win-044)
  - 50 runs at 500 ms budget under the strict variance gate: PASS, worst CV 5.76%, median CIs <= 0.97%. A median-precision policy was added as an opt-in (`--gate-policy median`, 5% CI threshold) and documented. Caveat: the snapshot had no commit id, so re-pin provenance before publishing.
* **Unit**: KU-win-043 UIA accessibility accepted
  - UI Automation provider: "Kern document" fragment root with Value/Text patterns, normalized selection/caret ranges, and events delivered after the host borrow. Native Windows probe verified text, caret tracking, selection and undo. Re-entrancy S2 and range-conformance bugs fixed after review; snapshot generation fix completed by the orchestrator. Managed .NET client crash is a documented client bug. 1,275 tests.
* **Unit**: KU-win-042 image rendering accepted
  - Local PNG images render: widget-size hook, height reservation, hardened decode path (regular files, size/IHDR caps, no UNC/remote), byte-budgeted LRU, pinned paint snapshot, GDI blit. Validated on Windows by pixel evidence. Three S2s (unbounded read, FIFO hang, oversized frame) fixed and re-probed after review. 1,258 tests.
* **Unit**: KU-win-041 DirectWrite renderer accepted
  - DirectWrite metrics (cluster maps via `clusters_from_utf16`) and bitmap-target painting, coherent GDI fallback, style-carrying paint runs. Validated on the real Windows host; GDI-forced client area byte-identical to baseline. S2 style mismatch fixed after review. 1,218 Linux tests, 136 native Windows shell tests.
* **Eval**: OKF pilot run (4 tasks x 2 conditions)
  - Pre-registered rubric. Control 32/33 required facts (96.9%), treatment 33/33 (100%), no forbidden claims. Ceiling effect, n=1 per cell: a pilot, not evidence of benefit.
* **Bench**: Windows 50-run packet recorded (diagnostic)
  - 50 runs at a 500 ms batch budget on Windows 11/MSVC. Variance gate failed only on `edit_rope_ms` (CV 16.5%); all others 1.8-7.0%. Packet saved under `windows/benchmarks/runs/2026-12-13-windows-msvc-50runs/`. The batch budget is now overridable via `KERN_BENCH_MIN_BATCH_MS` (default 200 ms).

## 2026-12-12
* **Unit**: KU-win-040 bounded audit accepted
  - Reparse-bounded audit (`last_reparse_range`), overviewed by a 93,588-edit contract oracle. One-block sync 0.091 ms (3.8 MB) / 3.0 ms (37.9 MB), mixed 2,863 cmd/s, memory unchanged. View-path whole-document widening fixed after review (167 -> 4.2 ms). 1,205 tests.
* **Unit**: KU-win-039 optimization accepted with a documented partial
  - Checkpoint-resumed block reparse (`apply_edit` 16.6 -> ~0.4 ms), definition-marker guard, widget boxing, conservative in-place layout sync. Mixed throughput 4.0x baseline; memory -33% engine / -36% state. One-block sync target (<=2 ms) not met (3.68 ms) with the reason documented. Four review rounds fixed real S2s; 1,196 tests.
* **Bring-up**: First real Windows run
  - Built `kern-shell` with MSVC Rust 1.96 on Windows and launched it: 900x700 window, typing set the dirty title and changed pixels, five backspaces restored the frame exactly, clean exit 0, no panic log. The native `kern-shell` test suite passes on Windows. See [Windows Bring-Up Evidence](windows-bring-up.md).
* **Unit**: KU-win-038 new document accepted
  - Ctrl+N and a palette row for New, with a shared Save/Discard/Cancel prompt and a full reset (path, text, caret, history, scroll; recents untouched). Review found stale doc lines, prompt-identity and effect-ordering gaps; all fixed. 1,191 tests.
* **Unit**: KU-win-037 docs + panic visibility accepted
  - Panic hook with a complete record (version/pid/thread/time/backtrace) and a thread-safe message box, `Custom` theme fallback, rewritten USAGE/README/BRING-UP, Windows docs in the zip. Dead backtrace hint, palette invariant and re-entrancy risk fixed after review. 1,173 tests.
* **Unit**: KU-win-036 overlay mouse accepted
  - Mouse interaction for quick open, outline and command palette: shared row hit testing, select/accept/cancel, clamped wheel. Double-click wrong-target bug and click-sequence leaks fixed after review. 1,151 tests.
* **Unit**: KU-win-035 DirectWrite pure half accepted
  - Style-aware shape seam threaded from decoration into layout, UTF-16 cluster converter with error taxonomy and bidi level, v2 replay fixtures with provenance, fallback-family table. Defaults bitwise identical (1,008-pair A/B). Style seam not consumed end-to-end fixed after review. 1,124 tests.
* **Unit**: KU-win-034 bring-up packet accepted
  - Opt-in latency log, shell-bench rows with a variance gate, benchmark claims rules/template, rewritten BRING-UP. Major parallel test flake and latency-log honesty issues fixed after review. 1,079 tests; interactive Windows run still pending.
* **Unit**: KU-win-033 command palette accepted
  - Static command registry with context predicates, Ctrl+Shift+P picker page, and exhaustive dispatch reusing shortcut entry points. Chord-selection ranking and non-discriminating tests fixed after review. 1,045 tests.
* **Unit**: KU-win-032 outline overlay accepted
  - Outline picker (Ctrl+Shift+O) from block headings with marker-stripped text, level indentation, filtering and jump-to-heading. Marker-start jumps and a pid-dependent test fixed after review. 1,025 tests.

## 2026-12-11
* **Unit**: KU-win-031 quick open accepted
  - Reusable list overlay, Ctrl+P quick open, persisted MRU recent files, overlay painting (type-checked). Stale reopen selection and recents-clobbering saves fixed after review. 986 tests.
* **Unit**: KU-win-030 readable-width insets accepted
  - Centered readable column threaded through layout/engine/hit testing, logical-pixel units, single layout pass on open/settings. Inset 0 byte-identical to HEAD (independent A/B). Stale `desired_x` after inset change fixed. 942 tests.
* **Unit**: KU-win-029 links + status accepted
  - Enclosing-link resolution, Ctrl+click open with a URL policy table, status strip (path/dirty/line:col/selection/encoding/EOL) shrinking the viewport. Status-row click leak, missing save repaint and loose URL policy fixed after review; link/encoding scans cached. 909 tests.
* **Unit**: KU-win-028 settings sheet accepted
  - Painted in-window settings sheet with modal keys and runtime switching; palette-only changes no longer rebuild metrics, brushes refresh via `SetPalette`, saves coalesce on close. 865 tests; GDI overlay type-checked only.
* **Unit**: KU-win-027 settings + theme accepted
  - Versioned config with platform paths, atomic saves, per-field fallback and future-version read-only handling; light/dark/high-contrast/custom palettes; font size and tab width through the metrics seam. Overlay contrast (1.07:1) and app/host font duplication fixed after review. 834 tests.
* **Unit**: KU-win-026 renderer plumbing accepted
  - Shared caret-stop walk (layout/view/shell), per-line stop cache, CachingMetrics in the host, shaped paint golden, GDI fixes (type-checked only). Shaped-cluster hit-span and non-monotone-stop bugs fixed after review. 788 tests.

## 2026-12-10
* **Unit**: KU-win-025 shaping hooks accepted
  - `TextMetrics::shape` (clusters + run total) so kerning reaches line width, with defaults reproducing the old layout exactly (39 A/B entries). Replay/golden infrastructure, dev-only serde fixtures. Per-cluster run advance, text-keyed replay and a JSON panic fixed after review. 764 tests.
* **Unit**: KU-win-024 packaging accepted
  - Manifest (PerMonitorV2, long paths, common controls), multi-size ICO, single-sourced version resource, gated resource embedding, portable zip with version verification, CI artifact. Mutation-blind tests and resource-less artifact risk fixed after review (16/16 mutations now fail). Windows execution pending. 731 tests.
* **Unit**: KU-win-023 IME + DPI accepted
  - Composition overlay (never in the document), headless IME message state machine, DPI metrics seam with caret preservation. Empty-document composition and IME double-insert risk fixed after review. 700 tests; real IME order needs a Windows host.
* **Unit**: KU-win-022 replace accepted
  - Replace/replace-all with a replacement field, exact-range replace-one, and non-cascading replace-all as one undo step. Widget/CRLF corruption in replace-one and undo selection drift fixed after review. 653 tests.
* **Unit**: KU-win-021 find bar accepted
  - Smart-case matching, next/prev wrap, hit painting, viewport strip. Review found the case-insensitive path used ~92 MB per keystroke; a streaming KMP scan cut it to ~0.3-0.5 ms and +384 kB on the 3.8 MB fixture. 608 tests.
* **Unit**: KU-win-020 file fidelity accepted
  - Encoding detection and round-trip (UTF-8/BOM/UTF-16/Latin-1) plus line-ending preservation; unedited files save original bytes; lossy decodes warn before rewrite. Silent-repair-on-save and a false round-trip claim fixed after review. 578 tests.

## 2026-12-09
* **Unit**: KU-win-019 shell editing accepted
  - Selection painting, mouse selection with autoscroll, clipboard copy/cut/paste, focus caret, native scrollbar. High `select_line` coordinate bug and S2 widget-selection bug fixed after review. 547 tests; Win32 half type-checked only.
* **Unit**: KU-win-018 file lifecycle accepted
  - Dialogs, save-point dirty tracking, close/quit prompts (incl. WM_QUERYENDSESSION), atomic metadata-preserving writes, plus a Windows smoke script and CI workflow. S2 save/close/title races and metadata loss fixed after review. Windows-only paths type-checked, not run. 505 tests.
* **Unit**: KU-win-017 Win32 shell M0 accepted
  - `kern-shell`: headless App state machine + paint plan, pure keymap, Win32/GDI host with resize coalescing, dirty guard and open/save. Type-checks for `x86_64-pc-windows-gnu` (not run on Windows). Three S2s (save-title drift, empty-document caret, unsaved-work loss) fixed after review. 471 tests.
* **Unit**: KU-win-016 definition seam + view integration accepted
  - Caller-supplied definition maps/spans, `DefinitionMap::rebase`, `BlockIndex::last_edit`, and `LayoutEngine` inside `kern-view`. Mixed throughput 3.9 -> 123.8 cmd/s (31.6x); marker-block sync 31-35 -> 6.1 ms. Two S2 multi-line-definition stamp bugs and a constructor revision bug fixed after review. 447 tests.
* **Unit**: KU-win-015 incremental layout accepted
  - `LayoutEngine` reuses block slots by id/content hash/reveal/definitions stamp with block-relative storage and exact height summaries. One-block sync 4.16 ms vs 247.5 ms full build (59.5x); idle 0.07 ms. Three S2s (delta derivation, reveal key, zero-block definitions) fixed after review. Claimed blocks still await a kern-core seam. 426 tests.
* **Unit**: KU-win-014 view model accepted
  - `kern-view` M0: editor state, caret/selection with affinity, motions, edits, undo/redo, reveal-aware layout. S2 affinity bug in vertical motion and Home/End, non-atomic widget deletion, and test-independence gaps fixed after review. Commands still rebuild the full layout (~3.9 cmd/s on 3.8 MB); incremental layout is next. 411 tests.

## 2026-12-07
* **Unit**: KU-win-013 layout engine accepted
  - `kern-layout` M0: mock TextMetrics, wrapping into tiled line boxes, height summary, viewport, hit testing. S2 hit-test clamp bug and fractional-height/empty-line issues fixed after review. Full 3.8 MB build ~230 ms; incremental layout is next. 343 tests.
* **Unit**: KU-win-012 display map accepted
  - Source-byte <-> display-UTF-16 mapping with affinity, atomic widgets, surrogate clamping, line segmentation, range mapping and canonical display text. Invariants hold over all 1,322 spec examples (8,537 maps). CR/CRLF line bug, overflow and a map-trusting oracle found by review and fixed. 282 tests.
* **Unit**: KU-win-011 cached decoration accepted
  - Inline cache now stores the full `InlineParse`; `decorate_block_cached` is ~2x cheaper than uncached on a warm sweep. Stale `def_epoch` identity gap found by review and fixed with `DefinitionMap::identity()`. 263 tests.
* **Unit**: KU-win-010 conformance + mutation gate accepted
  - Spec-conformance lane over all 1,322 CommonMark/GFM examples with bidirectional marker oracles, document coverage, and 77 goldens; it found and fixed two block-scanner bugs. Scoped cargo-mutants gate (580 mutants), bounded cache.rs run 16/16. 254 tests.
* **Unit**: KU-win-009 block decoration accepted
  - Block-level decoration v2: heading/setext/quote/list/task/table/fence/definition/thematic-break roles, line-scoped reveal. Over-hiding, indentation/tab gaps, and two perf cliffs (definition scan 3.05 s -> 10.6 ms; table merge 39.1 ms -> 1.3 ms) fixed after review. 248 tests.
* **Unit**: KU-win-008 decoration model accepted
  - Ancestor-preserving inline tree, link/image targets, tiling Text/Hidden/Widget pieces, caret marker reveal. S1 escape leak and S2 span-path regression found by review and fixed; span output byte-identical to before, semantic oracle added. 224 tests.
* **Unit**: KU-win-007 inline cache accepted
  - Bounded `InlineCache` keyed by block content hash, byte start offset, definitions fingerprint, and parser version. Independent review found an S1 char-vs-byte key bug (fixed with a regression test) and test-strength gaps (fixed). Hit path ~16-20x cheaper than a cold inline parse after the byte-key fix.
* **Unit**: KU-win-006 reference definitions accepted
  - Document-scoped definition map + cross-block reference links, `unicase` label matching, cached map in the block index. Two S2 block-boundary bugs and a quadratic sweep path were fixed after review; 175 tests.
* **Unit**: KU-win-005 inline spans accepted
  - Block model v2 (leaf kind, content hash, container path) + inline spans with a tiling oracle. Blocking autolink frame bug found by review, fixed and re-verified. Deferred: cross-block reference links, ancestor-aware spans. Incremental reparse now ~0.051 ms (~0.2% of a full parse).
* **Unit**: KU-win-004 block index accepted
  - Block index + incremental Markdown reparser with a proven incremental==full invariant, pulldown-cmark differential oracle, and honest mid-document ratio (0.11 ms vs 28.3 ms, ~268x; worst case ~1x). Two S1 defects found by adversarial review were fixed and re-verified.
* **Unit**: KU-win-003 benchmark harness accepted
  - `kern-bench` v2: fixture SHA-256, environment record, R-7 percentiles, variance gate (n>=3, CV<=10%), noise-aware baseline regression, JSON schema v2, exit codes 0/1/2. 85 tests, clippy/fmt clean.
* **Unit**: KU-win-001 Rust core accepted
  - `windows/` Cargo workspace: rope `TextBuffer` on ropey's line tree, GFM parser baseline with offsets, bench binary. 29 tests, clippy/fmt clean. Structural rope edit speedup ~438x vs `Vec<char>` on the 3.8 MB fixture.
* **Bootstrap**: OKF knowledge base initialized
  - Seeded with seven pages from repo surveys, benchmark analysis, Windows stack research, swarm orchestration research, and the OKF/skills evaluation designs.
  - Decisions: wiki dir `wiki/`, full profile, git hooks via `core.hooksPath=.okf/githooks`; Claude/Codex hook files installed locally but kept untracked because the repo already gitignores `.claude/` and `.codex/`.
