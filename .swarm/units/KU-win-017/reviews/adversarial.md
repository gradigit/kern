# KU-win-017 adversarial review - `kern-shell` M0

- **Reviewer:** adversarial reviewer (subagent)
- **Date:** 2026-12-09
- **Scope:** `windows/crates/kern-shell/**`, `windows/crates/kern-view/src/{input,lib}.rs`, `windows/Cargo.toml`, `windows/Cargo.lock` against `brief.md`, `plan.md` and `build/report.md`.
- **Method:** read every source and test file in the unit; re-ran the declared gates on this Linux host; wrote independent scratch probes at `.swarm/scratch/KU-win-017/adv-probe/` (7 probe files, ~30 adversarial tests) that drive the real `kern-shell` app through edge cases, a 10-seed x 400-event fuzz, a scroll sweep, metric-flavour matrices and timing runs. The Win32/GDI modules cannot run here, so findings about them are code-reading findings (marked runtime-unverified where the exact Windows behaviour matters). **No repository source file was modified.**
- **Severity scale:** S1 = crash / data loss or corruption / security / undefined behaviour; S2 = wrong user-visible behaviour in a normal path (including silent data loss); S3 = minor behaviour, rendering or performance defect; S4 = nit, documentation or test-hygiene.

## Gates re-run

| Gate | Result |
|---|---|
| `cargo build --release` (`windows/`) | pass |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| `cargo fmt --check` | pass |
| `cargo test -p kern-shell -p kern-view` | pass |
| `cargo test --workspace --exclude kern-bench` | pass |
| `cargo test --workspace` | **failed once** in `kern-bench::cli_contract::exit_0_on_a_stable_run` (variance gate: `n=2 < min_runs=3`, CV over 10% on several benches). This is a pre-existing timing-flaky benchmark gate in a crate outside this unit, not a KU-win-017 defect, but the report's "38 suites, 0 failures" is not reproducible on demand. |

## Findings

### F-AR-001 - A failed save leaves the window title clean while the document is dirty, and the drift persists
- **Severity:** S2
- **Confidence:** high (probed end-to-end through the real app + a host-effect simulation; no Windows needed)
- **Evidence:** `app.rs:251-264` (`save` pushes `Effect::Save` and clears `dirty`), `app.rs:220-224` (the title diff then appends the *clean* `SetTitle` to the same batch), `app.rs:213-217` (`SaveFailed` restores `dirty` and pushes the *dirty* `SetTitle`), `win32.rs:299-308` (the `Save` effect dispatches `SaveFailed` and its effects are applied recursively **before** the outer batch continues). Exact vectors from the probe: Ctrl+S -> `[Save(path), SetTitle("effects.md - Kern")]`; SaveFailed -> `[ShowError("disk full"), SetTitle("*effects.md - Kern")]`.
- **Repro:** scratch `probe3::title_drift_persists_after_a_failed_save`: type, Ctrl+S with a failing write, type more. Window title `"drift.md - Kern"`, `app.title()` `"*drift.md - Kern"`, `is_dirty() == true`. The probe2 variant fails at the first failed save already.
- **Expected:** after a failed write the title keeps the dirty marker, like the app state does.
- **Actual:** the outer (optimistic) clean `SetTitle` is applied last, so the window claims the document is saved while it is not; typing does not repair it (the app's `reported_title` is already the dirty title, so no new `SetTitle` is emitted). A user can close the window believing the file is saved.
- **Fix:** make dirty/title transitions authoritative after the write: e.g. leave `dirty` true when emitting `Save` and add `Event::Saved` that clears it and emits the clean title (one owner for the transition), or have the host apply the `SaveFailed` effects after the outer effect list. Add a regression test that simulates the host ordering.

### F-AR-002 - A failed save shows two identical modal error boxes
- **Severity:** S3
- **Confidence:** high
- **Evidence:** `win32.rs:299-308`: on write error the host calls `dispatch(hwnd, Event::SaveFailed(...))`, whose `ShowError` effect shows one `MessageBoxW` (recursively, via `apply_effects`), and then the same arm calls `message_box(hwnd, &message)` again.
- **Repro:** code path is deterministic; the app-side vectors are in F-AR-001. Trigger: Ctrl+S on a file whose directory is unwritable or whose disk is full.
- **Expected:** one error box per failure.
- **Actual:** two identical boxes, one after the other (and both are modal).
- **Fix:** drop the direct `message_box` in the `Save` arm - the app's `ShowError` effect already reports it - or drop `ShowError` from `SaveFailed` and keep the host's.

### F-AR-003 - An empty buffer paints no caret (and no line at all): startup, whitespace-only files, and after deleting everything
- **Severity:** S2
- **Confidence:** high (probed)
- **Evidence:** `app.rs:272-307` loops over `state.viewport().lines`; `kern-layout/src/hit.rs:35-37` returns `None` for `caret_rect_with` when the layout has no lines; an empty/whitespace-only document has no blocks, so no lines. Probe output: `""`, `"\n"`, `"\n\n"`, `" "`, `"\r\n"` all give `viewport.lines 0..0` and `caret None`. `probe5::delete_everything_then_the_caret_disappears`: Ctrl+A, Backspace -> `text() == ""`, plan lines `[]`, caret `None`.
- **Repro:** start `kern-shell` with no file (untitled empty buffer) or select all + delete in any document.
- **Expected:** a visible caret at the top-left of an empty buffer (an editor always shows where typing will go).
- **Actual:** a blank white window with no caret until the first character is typed.
- **Fix:** in `App::paint_plan`, synthesize one caret-only `LinePaint` at `y = 0` with `Rect::new(0.0, 0.0, 1.0, metrics.line_height())` when the viewport is non-empty but the layout has no lines (or fix `kern-layout` to emit one empty line for an empty document - outside this unit's scope). Add a paint-plan regression test for the empty document; the current `empty_viewport_paints_nothing` test only covers height 0.

### F-AR-004 - Opening another file (and closing the window) silently discards unsaved edits
- **Severity:** S2
- **Confidence:** high
- **Evidence:** `app.rs:121-130` (`open_text` replaces the state and resets `dirty = false`), `app.rs:202-212` (`Event::Open` goes straight there, with no check of `is_dirty`), `win32.rs:211-214` (`WM_CLOSE` just `DestroyWindow`).
- **Repro:** scratch `probe::open_while_dirty_silently_discards`: type into a document, `Event::Open(path)` -> text replaced, `is_dirty() == false`, no `ShowError`, no prompt.
- **Expected:** unsaved work is saved, confirmed away or refused before it is destroyed.
- **Actual:** it is destroyed without a word (the same at window close, where WM_CLOSE never asks the app).
- **Fix:** route `WM_CLOSE` through the app and refuse/confirm when dirty; at minimum have `Event::Open` return an error effect instead of replacing a dirty document (and add an explicit `Event::OpenDiscarding` for the caller that really means it). A `MessageBoxW` yes/no prompt is available in the host already.

### F-AR-005 - Every width-changing `WM_SIZE` does a synchronous full-document rewrap on the UI thread
- **Severity:** S3
- **Confidence:** high (measured; GDI metrics would be worse)
- **Evidence:** `win32.rs:124-129` forwards every `WM_SIZE`; `app.rs:182-196` applies `SetWidth` immediately; `kern-view` documents that a width change rewraps every block (`state.rs:26-34`, `445-448`). Measured in `probe6` (release, mock metrics, 3.79 MB benchmark fixture): cold `App::from_text` **447 ms**; five consecutive 1-pixel width resizes **61.1 / 62.7 / 64.1 / 67.6 / 64.1 ms**. `GdiMetrics::advance` adds a GDI call per character on top (F-AR-006 is only the paint side).
- **Repro:** `probe6::one_pixel_resize_rewraps_the_whole_document`.
- **Expected:** dragging a window edge stays interactive; at most one rewrap per painted frame.
- **Actual:** ~60 ms of blocking work per pixel of drag (several seconds for a normal drag), plus a half-second freeze on open, before any GDI measurement cost.
- **Fix:** coalesce in the host - remember the latest size and rewrap on `WM_EXITSIZEMOVE`, or when no newer `WM_SIZE` is queued - and add the combined `SetViewport { width, height }` view command later. Opening could also be moved off the UI thread.

### F-AR-006 - `paint_plan` rescans whole display entries for every visible line (O(block length x visible lines))
- **Severity:** S3
- **Confidence:** high (measured)
- **Evidence:** `app.rs:337-395`, especially `367-381`: for each visible line, `line_runs` walks every entry of the block, slices the **whole entry text** (`buffer.slice(chars)`, one `String` per entry per line) and iterates every char from the entry start, discarding those before `content_display.start`. Measured in `probe5` (release, mock metrics, one block, 6 visible lines): **0.071 ms** at 10k chars, **0.603 ms** at 100k, **2.749 ms** at 500k (linear in block length; ~20 ms for a 3.8 MB single block).
- **Repro:** `probe5::paint_plan_cost_grows_with_block_length_times_visible_lines`.
- **Expected:** per-frame paint cost proportional to the visible slice.
- **Actual:** quadratic-ish cost for long paragraphs/code blocks, paid on every frame (including every caret move that repaints).
- **Fix:** clip first - convert the clipped display range to char/byte offsets inside the entry (the display map already has the conversions), slice only that, and iterate it; keep the style merging.

### F-AR-007 - `WM_CHAR` ignores the modifier state, so the keymap's "Ctrl/Alt never insert" invariant is not enforced by the real host
- **Severity:** S3
- **Confidence:** medium (logic certain; the exact Windows `WM_CHAR` for Ctrl+Space/AltGr needs a Windows run)
- **Evidence:** `win32.rs:143-169` turns any printable `WM_CHAR` into `Event::Text` without consulting `GetKeyState`; `app.rs:178-181` inserts it unconditionally; the "Ctrl/Alt never insert" rule lives only in `kern-view/src/input.rs:121-150`. `Ctrl+Space` is translated by Windows to `WM_CHAR` 0x20, which passes the `(0x20..0x7F)` filter and inserts a space. AltGr (Ctrl+Alt) normally produces a composed printable `WM_CHAR`, which is inserted - the opposite of `build/report.md:198-200` ("WM_CHAR control filtering drops AltGr text") and of the keymap comment. `Key::Char(ch) => Command::Insert` (`input.rs:147`) is dead on this host.
- **Repro:** code path; on Windows press Ctrl+Space in the window (expected: no text; actual: a space is inserted), or type an AltGr character.
- **Expected:** one policy for text insertion, matching the documented keymap rules.
- **Actual:** two text paths with different policies, and the report describes neither correctly.
- **Fix:** carry modifiers on `Event::Text` and decide in `App` (or route `WM_CHAR` through `Key::Char` with the modifiers, dropping the direct insert), then correct the report/comment. Note that AltGr text is probably *wanted* - the bug is the unstated policy and Ctrl+Space, not AltGr insertion per se.

### F-AR-008 - The GDI painter renders strong/emphasis/strikethrough exactly like plain text
- **Severity:** S3
- **Confidence:** high (code)
- **Evidence:** `gdi.rs:187-195` (`Theme::style_color`): only `marker`, `link`, `code` and `widget` change the colour; `Style::Text { emphasis, strong, strikethrough, .. }` falls through to the plain text colour, and `GdiPainter::paint` (`gdi.rs:217-262`) only calls `SetTextColor` + `TextOutW` with one `FW_NORMAL` font. `build/report.md:181` promises "bold/code/link colors are visible".
- **Repro:** open `**bold** *em* ~~strike~~ plain` and compare runs - identical style output except the semantic enum.
- **Expected:** bold/italic/strike are visually distinguishable (the `Style` enum carries them; the report says they are visible).
- **Actual:** only code/link/marker/widget differ; bold, emphasis and strikethrough are invisible in M0.
- **Fix:** create bold/italic/underline fonts per style (cheap with `CreateFontW`) or explicitly document the limitation and remove the claim from the report.

### F-AR-009 - Tab and widget advances in the paint plan need not match what `TextOutW` actually draws (runtime-unverified)
- **Severity:** S3
- **Confidence:** medium (the mismatch is certain for tabs in principle; GDI's exact tab/glyph advances need a Windows run)
- **Evidence:** `app.rs:367-376` advances the plan x for a tab with `metrics.tab_advance(x)` (4-space stops) and for a widget with `metrics.widget_advance(widget)`; `gdi.rs:239-245` draws each run as one `TextOutW` string that may contain `'\t'`, and draws widgets as the `U+FFFC` glyph. GDI's `TextOut`/`ExtTextOut` does not use the layout's tab-stop arithmetic, and the `U+FFFC` glyph advance is not necessarily `widget_advance` (`gdi.rs:139-141` deliberately uses `max(glyph, 2 * char_width)`). Any char after a tab inside the same run, and any later run on the line, can be misplaced relative to the caret and to each other; the caret is placed at the plan x.
- **Repro:** needs Windows: type `a<TAB>b` with a style change after the tab, or an image widget followed by text, and compare glyph positions with the caret.
- **Expected:** painted glyph x positions equal the plan's x positions.
- **Actual:** likely drift after tabs and after widgets.
- **Fix:** split runs at tabs and draw each segment at its computed x (or draw tabs as explicit advances), and draw widgets as a rectangle or reserve exactly the glyph advance. Verify on Windows.

### F-AR-010 - Undoing back to the saved text keeps the dirty flag set
- **Severity:** S4
- **Confidence:** high (probed)
- **Evidence:** `app.rs:241-248` only ever sets `dirty = true` on `document_changed`; nothing compares against a savepoint. Probe `probe2::undo_back_to_the_saved_text_is_still_dirty`: type `x`, Ctrl+Z -> text back to `"abc"`, `is_dirty()` still true.
- **Repro:** as above.
- **Expected:** a document identical to the saved one is not dirty (the title star disappears).
- **Actual:** it stays dirty (the title keeps the star, and a close prompt would fire needlessly).
- **Fix:** remember the history position (or text) at save and clear dirty when undo/redo returns to it.

### F-AR-011 - `Resize { width: 200, height: 0 }` drops the width change entirely
- **Severity:** S4
- **Confidence:** high (probed)
- **Evidence:** `app.rs:182-196` requires both dimensions finite and `> 0` before applying either. Probe `probe2::resize_zero_width_ignores_height_change` (the mirror case) and `probe::resize_with_zero_height_ignores_the_width_change`: width stays 320.
- **Repro:** `Event::Resize { width: 200.0, height: 0.0 }`.
- **Expected:** a zero height means nothing is visible, but the width is still known and can be applied (or at least the other dimension should not be thrown away).
- **Actual:** both dimensions are ignored.
- **Fix:** sanitize each dimension independently (`width.max(0)` etc.), apply the width when it is finite and positive, and clamp the height.

### F-AR-012 - `SaveFailed` with no save in flight marks a clean document dirty
- **Severity:** S4
- **Confidence:** high (probed)
- **Evidence:** `app.rs:213-217` sets `dirty = true` unconditionally. Probe `probe::save_failed_without_a_pending_save_marks_dirty`: a fresh clean app, `Event::SaveFailed` -> `is_dirty() == true` and the title gains a star.
- **Repro:** as above (only reachable from a host bug or a stale effect today, since the host dispatches it synchronously).
- **Expected:** a failure only restores the dirty flag of the save it belongs to.
- **Fix:** track a pending save (path/generation) in the app and ignore or scope failures that do not match.

### F-AR-013 - The randomized suites' strongest oracle is the app's own edit trace; the independent model is narrow
- **Severity:** S4
- **Confidence:** high
- **Evidence:** `tests/randomized.rs:21-49` (`replay` takes `app.state().last_edits()`), `94-161` (the independent `Vec<char>` model is one plain line with insert/backspace/delete/left/right only), `163-215` (the soup never sends `Alt`, `Open`, `SaveFailed` or `Quit`, and only `a/z/y/s` as `Char`), `52-92` (`assert_plan` checks ordering and vertical intersection, not run text, run x or caret line membership). `build/report.md:117-126` describes the soup as covering "every event kind ... all keys and modifiers".
- **Repro:** reading the tests; e.g. a wrong `removed` text in an edit record is replayed from that same record, so the soup cannot catch it - only the final undo-to-original check is independent.
- **Expected:** the randomized invariants independently constrain the document, the caret and the paint plan.
- **Actual:** the soup is self-consistency plus structural invariants; the true reference model covers a small slice; the plan checks are thin.
- **Fix:** extend the independent model to multi-line text with Enter, vertical motions and Shift-selection (comparing caret bytes), add `Open`/`SaveFailed`/`Alt` to the soup, and assert in `assert_plan` that runs tile the line (`sum of advances == line.width`) and that the caret appears on exactly one line.

### F-AR-014 - Workspace MSRV metadata is inconsistent after adding `kern-shell`
- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/Cargo.toml:14` still declares `rust-version = "1.71.1"`, while `windows/crates/kern-shell/Cargo.toml:6` overrides it with `1.85` (only a comment explains why). `cargo metadata` reports `kern-shell 1.85` and every other member `1.71.1`.
- **Repro:** `cargo metadata --no-deps` in `windows/`.
- **Expected:** the workspace-level MSRV claim is true, or the bump is called out.
- **Actual:** the effective workspace MSRV is 1.85 without the workspace manifest saying so (the build report does not mention it either).
- **Fix:** bump the workspace `rust-version` (or document the per-crate exception in the report).

## What held up

- **Gates:** `cargo build --release`, host and GNU-target clippy `-D warnings`, `cargo fmt --check` and the GNU-target `cargo check` all pass; `kern-shell` + `kern-view` tests pass. The only workspace failure was the pre-existing `kern-bench` variance gate (see the gate table) - a timing flake, not this unit.
- **Paint-plan runs:** across 11 documents (Markdown, CRLF, tabs, wide/astral chars, widgets, repeated long wrapped text, a 560-char unbreakable word) x 4 widths with monospace metrics (and a separate proportional-metric matrix with tabs and widgets): runs are contiguous in x, the sum of run advances equals `LineBox::width` exactly, and the concatenated run text equals an independently rebuilt `kern_core::DisplayMap` text for every visible line. Widget placeholders never leak into text runs.
- **Caret placement:** for every char boundary of a wrapped Markdown document with a link and an emoji, `set_caret` followed by `paint_plan` puts the caret on exactly one line, matching `caret_rect` shifted by the viewport top (or none when off-screen). No duplicate or lost carets.
- **Fuzz:** 10 seeds x 400 events mixing text (Markdown/wide/tab/CR/emoji), every key with random modifiers, resize (including negative/zero), wheel, save, save-failure, open and quit: no panic, `plan.lines.len() == viewport.lines.len()`, finite geometry, caret inside the viewport when present, and `invariant_violations()` empty after every event. Extreme values (`f32::MAX/INFINITY/NAN` for resize and wheel, NUL text) do not panic.
- **Scroll sweep:** 60 wheel steps on a 200-line document keep the plan exactly on the viewport, ordered, vertically intersecting, and never paint a non-widget placeholder.
- **Keymap:** the pure table is correct for every documented binding; an exhaustive sweep over 18 keys x 8 modifier bits shows Ctrl/Alt never produce `Insert` and nothing panics; Alt always returns `None`; unknown keys are ignored.
- **Structure:** no `unwrap`/`expect`/`panic!` in the shell source; `unsafe` is confined to `gdi.rs`/`win32.rs` with safety comments; `kern-view` is `#![forbid(unsafe_code)]`; public items are documented and `missing_docs` is clean; GDI objects are restored/deleted in the right order and `Host`'s field order keeps the app from outliving the font; `WM_DESTROY` clears the user data before dropping; double buffering and `WM_ERASEBKGND` are correct; the report is honest about the untestable Win32 surface and gives concrete Windows instructions.

## Verdict

**pass-with-findings** - AC-1..AC-5 hold on this host and no S1 was found, but F-AR-001 (stale clean title after a failed save), F-AR-003 (no caret in an empty buffer) and F-AR-004 (silent discard of unsaved work) should be fixed before the first real Windows use; F-AR-005/F-AR-006 are the performance limits that will be hit first.
