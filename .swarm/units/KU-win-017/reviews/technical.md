# KU-win-017 technical review - `kern-shell` M0

- **Reviewer:** technical reviewer (subagent)
- **Date:** 2026-12-09
- **Scope:** `windows/crates/kern-shell/**`, `windows/crates/kern-view/src/input.rs`, `windows/crates/kern-view/src/lib.rs`, `windows/Cargo.toml`, `windows/Cargo.lock` against `brief.md`, `plan.md`, `build/report.md` and the KU-win-016 refinement ideas.
- **Method:** read every source and test file; re-ran all gates on this host; probed the headless layers with a scratch crate at `.swarm/scratch/KU-win-017/probe/` (not part of the repo). The Win32/GDI modules were only type-checked - no window can run on this Linux host, so findings about them are code-reading findings.

## Gates re-run (all pass, 2026-12-09)

| Gate | Result |
|---|---|
| `cargo test --workspace` | pass, 0 failures (38 test targets; `kern-shell` has 11 tests) |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| `cargo fmt --check` | pass |
| `cargo build --release` | pass |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| `cargo check --workspace --all-targets --target x86_64-pc-windows-gnu` | pass (also checked, includes tests) |

AC-1..AC-5 are met. Every tracked change is inside the OWN scope (`windows/Cargo.toml`, `windows/Cargo.lock`, `kern-view/src/{lib,input}.rs`, new `kern-shell/**`); the only other modified file is `.swarm/program.md`, which is orchestrator bookkeeping, not builder output.

## Findings

### F-TR-001 - A failed save shows two error boxes and leaves a clean title while the document is dirty
- **Severity:** Medium
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:299-308` (`Effect::Save` on `Err`: `dispatch(Event::SaveFailed)` *then* `message_box`), `windows/crates/kern-shell/src/app.rs:251-264` (save pushes `Effect::Save` and clears dirty, then the title diff at `app.rs:220-224` pushes the clean `SetTitle` into the same batch), `windows/crates/kern-shell/src/app.rs:213-217` (`SaveFailed` restores dirty and pushes `ShowError`).
- **Expected:** one error box; after the failure the window title shows `*<name> - Kern`.
- **Actual:** two boxes (the recursive `dispatch` applies `ShowError`, then the outer `Effect::Save` arm shows the same message again), and because the outer batch's `SetTitle(clean)` is applied *after* the recursive `SetTitle(dirty)`, the window ends with the clean title while `App::is_dirty()` is `true`. Probe output: `after failed save: window title "probe-save.md - Kern", dirty true, message boxes 2`.
- **Fix:** drop the direct `message_box` in the `Save` arm (the app's `ShowError` effect already reports it), and re-emit the title after a failure (or do not clear dirty/title until the write succeeds). The cleanest fix is F-TR-007: let the app own the write so the effect order is decided in one place.

### F-TR-002 - Every width-changing `WM_SIZE` does a synchronous full rewrap; no coalescing
- **Severity:** Medium
- **Confidence:** High (measured with mock metrics; GDI would be worse)
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:124-129` forwards every `WM_SIZE`; `windows/crates/kern-shell/src/app.rs:182-196` applies `SetWidth` immediately; `kern-view` documents that a width change rewraps every block (`windows/crates/kern-view/src/state.rs:26-34`). Probe on the 3.8 MB fixture: cold open **458 ms**, one-pixel width resize **57.6 ms per `WM_SIZE`** (release, mock metrics).
- **Expected:** a resize drag stays interactive; at most one rewrap per frame.
- **Actual:** one full-document rewrap per pixel of drag (tens of ms each), plus a synchronous ~0.5 s freeze on open, all on the UI thread. With `GdiMetrics` (F-TR-004) each rewrap also does one GDI call per character, multiplying this.
- **Fix:** coalesce resizes in the host (remember the latest size, rewrap on `WM_EXITSIZEMOVE` or on a short timer / when no newer `WM_SIZE` is queued), and consider `Event::Open` doing the read+layout off the UI thread later. The view-side `SetViewport { width, height }` from the ideas doc would halve the syncs but not remove the per-pixel rewrap.

### F-TR-003 - `paint_plan` rescans the whole display entry for every visible line
- **Severity:** Medium
- **Confidence:** High (measured)
- **Evidence:** `windows/crates/kern-shell/src/app.rs:337-395`, especially `app.rs:361-381`: for each visible line `line_runs` walks *all* entries of the block, slices the **whole entry text** (`buffer.slice(chars)`) and iterates every char from the entry start, discarding chars outside `content_display`. Cost is O(block length x visible lines) per frame, plus one full-entry `String` allocation per line.
- **Expected:** per-frame cost proportional to the visible slice.
- **Actual:** a 200 000-char single block (6 visible lines) costs **~1.0 ms per `paint_plan`** vs ~0.26 ms for the same screen of many small blocks; it grows linearly with block size (a 3.8 MB single block would be ~17 ms/frame). The 3.8 MB real fixture is fine today (66 us) only because its blocks are small; long code blocks/paragraphs are the risk.
- **Fix:** clip first - convert `start`/`end` (display units) to char/byte offsets within the entry (the display map already has the conversions), slice only the visible range, iterate that. Keep the run-merging, and consider reusing a scratch `Vec<TextRun>` between frames.

### F-TR-004 - `GdiMetrics::advance` is an uncached GDI call per character
- **Severity:** Medium
- **Confidence:** Medium-High (mechanism certain; magnitude untestable here)
- **Evidence:** `windows/crates/kern-shell/src/gdi.rs:122-137` calls `GetTextExtentPoint32W` for every `advance`; `char_width` from `tmAveCharWidth` (`gdi.rs:75-80`) is only used in `widget_advance`. The layout calls `advance` for every char on a full build and on every width change.
- **Expected:** measurement is cheap enough that a full layout stays near the view's mock-metric numbers (which is where the 111 commands/s and 238 ms cold-open claims come from).
- **Actual:** one GDI call per char per sync - millions on a 3.8 MB document, per resize pixel (F-TR-002) and per caret move in the caret's block. This is the main unmeasured latency risk of the M0 renderer.
- **Fix:** memoize per char (`HashMap<char, f32>` behind a `RefCell`, or a small array for ASCII plus a fallback map) - the font is monospace, so after the first measurement each distinct char is free. A full-document `advance` counter test with `CountingMetrics` on the shell side would make the cost visible in CI.

### F-TR-005 - The renderer seam is not sufficient for the DirectWrite unit
- **Severity:** Medium (API design; cheap now, breaking later)
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/paint.rs:86-109` (`TextRun { x, text, style }`, `LinePaint { line, y, height, runs, caret }`), `windows/crates/kern-layout/src/metrics.rs:17-43` (`TextMetrics` has no shaping or line-break hook), and `windows/crates/kern-shell/src/gdi.rs:234-258` (painter draws text at `line.y`, i.e. top-aligned). KU-win-016 ideas `refinement/ideas.md:296-355` identifies the same seam problem.
- **Expected:** a shaper-backed painter can (a) place glyphs on the baseline, (b) know how much horizontal space layout reserved for a run so it can detect/reconcile shaped-width differences, and (c) have the shaper decide line breaks.
- **Actual:** no width on `TextRun`, no baseline/ascent on `LinePaint`, no `line_breaks` on `TextMetrics`. A DirectWrite painter would shape runs whose real widths can disagree with the per-char-advance x positions and with the layout caret - exactly the drift the ideas doc warns about. Selection painting (`selection` rects on `LinePaint`), mouse events and IME composition events are all additive enum/struct extensions and are fine as-is (the view already has `Command::SetComposition`).
- **Fix (additive, do before the types spread to more tests):** add `width: f32` to `TextRun` (sum of advances while building), `baseline: f32` to `LinePaint`, and a defaulted `line_breaks` hook on `TextMetrics` when the DirectWrite unit starts. Consider `#[non_exhaustive]` on `Style`/`Event` or a style bitflags type so future bits (heading, quote) do not break matching code.

### F-TR-006 - The `WM_CHAR` path bypasses the keymap, so the "Ctrl/Alt never insert" invariant is not enforced on the real host
- **Severity:** Low
- **Confidence:** Medium (logic certain; exact Windows `WM_CHAR` for Ctrl+Space/AltGr needs a Windows run)
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:143-169` turns any printable `WM_CHAR` into `Event::Text` without consulting modifiers; `windows/crates/kern-shell/src/app.rs:178-181` inserts it unconditionally; the invariant lives only in `windows/crates/kern-view/src/input.rs:121-150`. Because of this, `Key::Char(ch) => Command::Insert` (`input.rs:147`) is dead on the Win32 host. The report's claim that "WM_CHAR control filtering drops AltGr (Ctrl+Alt) text" (`build/report.md:198-200`) is not what this code does: `WM_CHAR` is inserted regardless of Ctrl/Alt, and AltGr normally produces `WM_CHAR` with the composed character. `Ctrl+Space` produces `WM_CHAR` 0x20 and would insert a space.
- **Expected:** text insertion obeys one policy, enforced in one place.
- **Actual:** two text paths with different policies; the keymap's rule only holds for messages it sees.
- **Fix:** carry modifiers on the text event (`Event::Text { text, modifiers }`) and filter in `App`, or route `WM_CHAR` through `Key::Char` with the current modifiers and drop the direct `Insert`. Then correct the report/comment.

### F-TR-007 - File I/O ownership is split, and save is non-atomic with no encoding policy
- **Severity:** Low
- **Confidence:** High
- **Evidence:** open reads in the app (`windows/crates/kern-shell/src/app.rs:113-118`, `std::fs::read_to_string` - UTF-8 only), save writes in the host (`windows/crates/kern-shell/src/win32.rs:299-309`, `std::fs::write` - truncate then write, no temp+rename). `Event::Save` exists (`app.rs:40-41`) but the host never sends it.
- **Expected:** one owner for file lifecycle, an atomic save, and a stated encoding/newline policy.
- **Actual:** the read is in the app and the write in the host, which forces the `SaveFailed` round trip and causes F-TR-001; a crash mid-write can truncate the user's file; non-UTF-8 files cannot be opened and BOM/CRLF are only preserved by accident.
- **Fix:** move the write into `App` (it already reads), or move the read into the host for symmetry; use temp file + rename; decide and document UTF-8/BOM/CRLF handling (the next "save + clipboard" unit owns this per the ideas doc).

### F-TR-008 - GDI creation/selection failures are unchecked
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/gdi.rs:46-88` (`CreateCompatibleDC`, `CreateFontW`, `SelectObject`, `GetTextMetricsW` results ignored), `gdi.rs:217-262` (`SelectObject`, brush creation), `windows/crates/kern-shell/src/win32.rs:187-209` (`CreateCompatibleDC`/`CreateCompatibleBitmap`/`SelectObject`/`BitBlt`).
- **Expected:** a failed font/bitmap creation is detected and either falls back deliberately or reports.
- **Actual:** a failure silently yields zero metrics (invisible text) or a blank frame; the accidental fallback (null font -> default font) happens to be consistent but is not intentional.
- **Fix:** check handles; on failure fall back to a documented default or show an error and quit.

### F-TR-009 - `GdiMetrics` is `Copy` and holds a raw `HDC` owned by `GdiFont`
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/gdi.rs:113-120` (`#[derive(Debug, Clone, Copy)] pub struct GdiMetrics { dc: HDC, .. }`), `gdi.rs:33-38` and `gdi.rs:101-111` (`GdiFont` owns and deletes the DC), `windows/crates/kern-shell/src/win32.rs:43-50` (`Host { app, font, .. }` - field order is what keeps it alive today).
- **Expected:** the metrics cannot outlive the DC they measure on.
- **Actual:** any `GdiMetrics` copy (e.g. inside `EditorState`) can be used after `GdiFont` is dropped - a use-after-free that only field order prevents; `App::open_text` clones metrics around.
- **Fix:** tie them together (`GdiMetrics` holds `Rc<GdiDc>`/a shared owner, or a lifetime `GdiMetrics<'a>`), or at minimum a `debug_assert`/doc invariant plus a test that drop order is as assumed.

### F-TR-010 - `host()` hands out `&'static mut Host` from `GWLP_USERDATA`
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:252-269`.
- **Expected:** a borrow scoped to the message handling.
- **Actual:** an unbounded `'static` mutable borrow can be created twice and alias; no alias is live today (every call site finishes before the next), so it is a soundness footgun rather than a demonstrated bug.
- **Fix:** pass `&mut Host` down from the wndproc (resolve the pointer once per message) instead of re-deriving it in every helper.

### F-TR-011 - `WM_SYSKEYDOWN` is not handled, so `Modifiers.alt` can never be true from the real host
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:130-142` handles only `WM_KEYDOWN`; `modifiers()` (`win32.rs:333-342`) is only called there; `windows/crates/kern-view/src/input.rs:123-127` reserves Alt. Also `WM_CHAR`'s filter (`win32.rs:159`) drops 0x7F and 0x80-0x9F as well, while `build/report.md:58` says only `< 0x20` and `0x7F`.
- **Expected:** either Alt is handled (sys keys) or the dead path is documented as such.
- **Actual:** Alt-modified events never reach the keymap on Windows; the Alt branch is only reachable in tests. The report's WM_CHAR filter description is slightly incomplete.
- **Fix:** handle `WM_SYSKEYDOWN` (at least to set modifiers and swallow Alt+letter text), or note in the report that Alt is test-only in M0; correct the filter description.

### F-TR-012 - Startup failures are silent and the initial open error box has no visible parent
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:53-106` - `SetProcessDpiAwarenessContext` result ignored, `RegisterClassW == 0` and `hwnd.is_null()` just `return`; `win32.rs:95-97` dispatches `Event::Open` before `ShowWindow`, so an open failure's `MessageBoxW` is parented to an invisible window.
- **Expected:** a user-visible error when the app cannot start or open the file.
- **Actual:** in a `windows_subsystem = "windows"` release build a failed class/window creation exits with no message at all; an open error appears before the window does.
- **Fix:** show a message box on startup failure; defer the initial open until after `ShowWindow` (or parent the error box to the desktop).

### F-TR-013 - `KeyAction::Save` puts a shell/file action inside `kern-view`
- **Severity:** Low
- **Confidence:** High
- **Evidence:** `windows/crates/kern-view/src/input.rs:111-118` (`KeyAction::Command(Command) | Save`), `input.rs:164`, consumed at `windows/crates/kern-shell/src/app.rs:229-238`.
- **Expected:** the view crate maps keys to view commands only; the shell decides what Ctrl+S means.
- **Actual:** the view crate encodes a file-lifecycle concept; any other host of the keymap must now understand `Save`. It is documented and pragmatic, but it is the one real layering leak in an otherwise clean split.
- **Fix:** let the shell intercept Ctrl+S before calling `keymap`, or return a generic host action from the keymap (e.g. `KeyAction::Host(&'static str)`), keeping `Save` out of the view.

### F-TR-014 - Background color is duplicated and `Theme::background` is dead
- **Severity:** Info
- **Confidence:** High
- **Evidence:** `windows/crates/kern-shell/src/app.rs:22` (`BACKGROUND`), `paint.rs:118` (`PaintPlan.background`), `gdi.rs:152-183` (`Theme::background`), `gdi.rs:222-229` (fills with `plan.background`, never the theme's).
- **Expected:** one source for the theme.
- **Actual:** two, and the `Theme` one is never used - a settings unit that changes `Theme::background` would see no effect.
- **Fix:** have the host derive the plan's background from the theme (or delete the theme field).

### F-TR-015 - Test coverage gaps and a few overstated claims
- **Severity:** Low
- **Confidence:** High
- **Evidence:**
  - No paint test exercises a **wrapped** visual line: `windows/crates/kern-shell/tests/paint_plan.rs:24-72` uses short lines at width 400. The probe shows wrapped lines are currently correct (text and x match for all 4 continuation lines), but the x-reset logic at `app.rs:367-381` is untested.
  - `Painter` (`paint.rs:131-135`) has no test double - no `RecordingPainter` exists, so the abstraction is only consumed by untestable GDI code.
  - `windows/crates/kern-shell/tests/randomized.rs:154-158` compares `caret().offset` (a **byte** offset) with the model's **char** index; it passes only because the generated corpus is ASCII.
  - The "exhaustive" key sweep (`kern-view/src/input.rs:298-338`) is exhaustive over 8 modifier bits for 18 representative keys, not every `Key`; the event soup (`randomized.rs:164-215`) never sends Alt, `Open`, `SaveFailed` or `Quit`, while the report says "every event kind ... all keys and modifiers" (`build/report.md:117-126`).
  - The paint-plan test derives its expected line text from the same layout it paints (`paint_plan.rs:14-22`), so it is not independent of `kern-layout` (acceptable - layout has its own oracle - but worth stating).
- **Expected:** the report's coverage claims match the tests.
- **Actual:** most do; the wrapped-line case, the `Painter` seam and the modifier/event completeness are weaker than described.
- **Fix:** add a wrapped-continuation paint test (long line + tabs + a widget crossing the wrap), a `RecordingPainter` test, convert the reference-model caret to a byte offset (or compare chars), and either extend the soup with Alt/Open/SaveFailed or soften the report wording.

## Answers to the review questions

- **Architecture:** the split is right. `app.rs`/`paint.rs` are platform-neutral (no platform `cfg`, no `unsafe` - verified by grep), `unsafe` is confined to `gdi.rs`/`win32.rs`, and the only platform switch in the headless part is the deliberate `PlatformMetrics` alias (`lib.rs:27-33`). `App` doing file reads is the one impurity, but it is host-testable.
- **API design:** `Event`/`Effect` are a good seam and additive for mouse/IME/selection; `PaintPlan` is a good testable frame IR. The weak spot is the renderer seam for DirectWrite (F-TR-005), not M0 itself.
- **Keymap layering:** mostly right (pure, no state, table-tested); `KeyAction::Save` is a small leak (F-TR-013), and the host's `WM_CHAR` path bypasses it (F-TR-006).
- **Win32 host:** the wndproc is small and readable, every message is in the report's map, GDI objects are restored/deleted in the right order (font restored then deleted, bitmap deselected then deleted), double buffering is correct, and `WM_ERASEBKGND` is handled. Weak points: effect ordering (F-TR-001), resize storms (F-TR-002), unchecked failures (F-TR-008), lifetime patterns (F-TR-009/010), sys keys (F-TR-011), startup errors (F-TR-012).
- **GDI metrics:** measurement and painting use the same `HFONT` and both are monospace-driven, so they agree for Latin text; `advance` is correct but slow (F-TR-004), and the CJK/font-fallback agreement between `GetTextExtentPoint32W` and `TextOutW` is unverified on this host (report says so).
- **Tests:** good headless coverage of the state machine, keymap, paint plan and seeded randomness; the reference model is genuinely independent for plain text; the soup is self-consistency plus invariants. Gaps in F-TR-015.
- **Performance:** no full layout per frame (`paint_plan` takes `&self` and only walks the viewport - confirmed 66 us on the 3.8 MB fixture); the real risks are resize/open latency (F-TR-002, F-TR-004) and long-block paint scans (F-TR-003).
- **Docs/report honesty:** good. The "validated vs type-checked" split is explicit and matches what I could reproduce; no fake Wine evidence. Two inaccuracies: the AltGr claim (F-TR-006) and the WM_CHAR filter range (F-TR-011).

## Strengths

- The headless/thin-host split is the right call and is enforced structurally, not by convention: `app.rs` and `paint.rs` contain no platform `cfg` or `unsafe` at all; `kern-view` stays `#![forbid(unsafe_code)]`.
- `PaintPlan` is a genuinely testable frame representation: viewport-only lines, layout-derived y/height, semantic styles, caret in window coordinates - and the tests assert exactly those properties.
- The keymap is pure and state-free, with a binding table plus a modifier sweep; the `KeyAction` split at least documents why Save is special.
- The app state machine is exercised end-to-end by scripted scenarios and two seeded randomized sequences with invariants, and the reference-model replay is a real oracle for text/caret in plain text.
- GDI object ownership in `GdiFont`/`GdiPainter`/`WM_PAINT` is careful: previous objects restored, bitmap deselected before delete, DC deleted, app dropped before font.
- Double buffering and `WM_ERASEBKGND` are done properly; `WM_PAINT` uses the back buffer once per frame.
- No `unwrap`/`expect`/panic in the shell source; `#![warn(missing_docs)]` and fully documented public items.
- The report is honest about the untestable surface and gives a concrete Windows validation checklist; the gates are real and all reproduce.

## Verdict

**Accept with follow-ups.** AC-1..AC-5 are all verified on this host, the architecture is sound, and the headless layers are well tested. Before the first Windows run is trusted, fix F-TR-001 (double error box, stale clean title). Before the shell is used on real documents, address F-TR-002/F-TR-003/F-TR-004 (resize/open latency, long-block paint scan, uncached GDI measurement) - the M0 design is right, but those are the costs it will hit first. F-TR-005 should be settled before the DirectWrite unit starts, while the types are still cheap to change.
