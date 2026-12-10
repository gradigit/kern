# Adversarial review - KU-win-029 (link handling + status line)

- **Unit:** KU-win-029 - resolve the link under an offset, open it through a
  shell effect with a scheme allowlist, and paint a bottom status line.
- **Repository:** `~/Projects/kern` (working tree on top of
  `ed8cdda`, KU-win-028).
- **Reviewer:** adversarial subagent (read-only on repo sources).
- **Date:** 2026-12-11.
- **Severity scale:** S1 blocker/critical, S2 major, S3 minor, S4 nit.
- **Verdict:** **pass-with-findings** (no S1/S2 found).

## Method

Read `windows/crates/kern-view/src/{state,lib}.rs`, `tests/links.rs`,
`windows/crates/kern-shell/src/{app,status,paint,gdi,win32,lib}.rs` and
`tests/{links,status}.rs`, plus the unit brief/plan/build report. Built a
scratch probe crate at `.swarm/scratch/KU-win-029/probe/` (path dependencies on
the repo crates, target dir inside the scratch area) with 23 probes covering
every attack idea: offset sweeps over every byte, `usize::MAX`, non-boundary
offsets, widgets, soft wraps, reference forms, definition edits/undo/redo,
scheme matrices, modifier matrices, pending saves, sheets, NaN/infinite sizes,
tiny clients, CRLF buffers and multibyte elision. The probe log is
`.swarm/scratch/KU-win-029/probe-output-final.log` (23 passed).

I also re-ran the affected repo suites (`kern-shell`: 18 test binaries, all
pass; `kern-view`/`kern-shell` link and status suites: 27 pass), the Windows GNU
type check, clippy `-D warnings` and `cargo fmt --check` - all clean, matching
the build report.

## Findings

### F-AR-001 - S3 - confidence: high

**Status-bar clicks are routed into the document.**

- **Evidence:** `App::handle_mouse` (app.rs:1519) guards the find strip when it
  is open, but there is no guard for the always-on status strip. Hit testing
  (`offset_at`) clamps any y to the nearest line, so a click in the status row
  places the caret at the clamped offset; with Ctrl it runs the link gesture.
  The Win32 hand-cursor code does guard `y < viewport_height`, so the cursor
  and the click disagree about the status row.
- **Repro:** probe `clicks_outside_the_editor_viewport`:
  `[link](https://x.example)\nsecond\n` in a 400x200 app, mouse down at
  `(2, 195)`:
  - plain click -> `[Repaint]`, `caret=26` (start of the last line);
  - Ctrl+click with `[link](https://x.example)\n` on the last line ->
    `[OpenUrl("https://x.example")]`.
- **Expected:** the status row is chrome like the find strip; clicks there do
  nothing (or focus chrome), never move the caret or open a link.
- **Actual:** the caret jumps and a Ctrl+click can open a link from the last
  line.
- **Fix:** in `handle_mouse`, when the find strip is closed and
  `mouse.y >= self.state.viewport_height()`, return early (mirror the existing
  find-strip branch); add a regression test clicking the status row.

### F-AR-002 - S3 - confidence: high

**Ctrl+click in blank space opens the nearest link.**

- **Evidence:** the link gesture tests the caret offset produced by
  `caret_at`, which clamps an off-text point to the nearest visual line/offset.
  Nothing checks that the point is vertically inside a painted line or
  horizontally inside the link's painted span.
- **Repro:** probe `clicks_outside_the_editor_viewport`, text
  `para\n\n[link](https://x.example)\n`, Ctrl+click at `(2, 30)` (the blank gap
  between blocks) -> `[OpenUrl("https://x.example")]`; Ctrl+click at
  `(2, 150)` (below all text, inside the viewport) -> the same.
- **Expected:** only a click on the link's painted area opens it.
- **Actual:** any Ctrl+click whose clamped offset lands inside a link opens
  it.
- **Fix:** require the point to be inside a line box (and preferably inside the
  link's display span) before opening; use the display-space link span rather
  than a clamped source offset.

### F-AR-003 - S3 - confidence: high

**Widget (image) targeting is incomplete; the report's limitation is
inaccurate for nested images.**

- **Evidence:** a widget is one placeholder. Its left half maps to the caret
  stop before it, its right half to the stop after it. Because the link range
  is half-open, the after-stop equals the widget's end and is outside the
  image. For an image nested in a link, the before-stop is the hidden `[`
  marker start (the enclosing link's start), not the image start.
- **Repro:** probe `widget_halves_with_caret_away` (caret away from the image
  so it stays a widget), 24 px widget:
  - `![alt](pic.png)`: `x=0..12 -> offset 0 -> Some("pic.png")`,
    `x>=13 -> offset 15 -> None`;
  - `[![alt](pic.png)](https://outer.example)`:
    `x=0..12 -> offset 0 -> Some("https://outer.example")`,
    `x>=13 -> offset 16 -> Some("https://outer.example")`.
- **Expected:** clicking the image opens the image destination; the build
  report says image links are reachable "from their left half".
- **Actual:** standalone images are reachable only from the left half; a
  nested image is reachable from neither half - both halves open the
  enclosing link.
- **Fix:** when the hit offset is a widget boundary, probe the widget's source
  interior (e.g. prefer a link whose range contains `offset.saturating_sub(1)`
  when the boundary offset matches no link), or resolve clicks in display
  space. Add a nested-image click test.

### F-AR-004 - S3 - confidence: high

**A completed save does not repaint the status row.**

- **Evidence:** the `Event::Saved` arm (app.rs:1081) updates dirty, path,
  encoding and pending state, but never pushes `Effect::Repaint`;
  `report_state_changes` only emits `SetTitle`/`SetScrollInfo`. The Win32
  `SetTitle` handler is just `SetWindowTextW` (win32.rs:869-872) and does not
  invalidate the client. `file_lifecycle.rs:286-293` asserts the exact effect
  list `[SetTitle, Close]`, confirming no repaint is emitted.
- **Repro:** probe `saved_effects_and_repaint`: open a file, type, `Save`,
  `Saved` -> `Saved effects: [SetTitle("saved.md - Kern")]`, while
  `status_info().dirty` is already `false`.
- **Expected:** the status row (dirty `*`, path after Save As, upgraded
  encoding) repaints when it changes - AC-3 explicitly lists save.
- **Actual:** the row keeps the stale `*`/path/encoding until the next event
  that repaints.
- **Fix:** push `Effect::Repaint` in the `Saved` arm when the status-relevant
  state changed (or always), and update the exact-effect expectations.

### F-AR-005 - S3 - confidence: medium (hardening, no bypass shown)

**The scheme policy accepts degenerate URLs and control characters.**

- **Evidence:** `link_scheme` only validates the prefix before the first `:`.
  Accepted by `link_scheme_allowed` and handed to `ShellExecuteW`: `http:`,
  `http://`, `http:\\example.com`, `http:example.com`, `mailto:`,
  `mailto:?subject=x`, and `http://example.com\u{0}file:///c:/x`. `wide()`
  (gdi.rs:896) keeps interior NULs, so the Win32 API only sees the part before
  the NUL.
- **Repro:** probe `scheme_matrix` (full matrix in the log).
- **Expected:** a URL the OS can dispatch unambiguously; at least no control
  characters at the Win32 boundary.
- **Actual:** no *bypass* - `file:`, `javascript:`, `data:`, `vbscript:`,
  `ftp:` and bare/relative paths are all refused, and truncation at a NUL can
  only shorten an already-allowed scheme. But `http:\\...` and scheme-only
  strings reach the shell, and a crafted destination with newlines could
  spoof the multi-line "Could not open {url}" warning box if `ShellExecuteW`
  fails.
- **Fix (defense in depth, partly beyond the brief's scheme-only scope):**
  require `//` plus a non-empty host for http/https and a non-empty address for
  mailto; reject ASCII control characters (including NUL) in
  `open_url_for`.

### F-AR-006 - S4 - confidence: high

**Find strip and status strip overlap in a short client.**

- **Evidence:** both strips are bottom-anchored independently. With client
  height 20 (find strip 28, status height 24):
  `plan.height = 0`, `find.y = 0`, `status.rect.y = 0`. The GDI painter draws
  the find strip first and the status over it, so the find bar is invisible
  while "open".
- **Repro:** probe `viewport_extremes` (`tiny+find` line).
- **Expected:** the strips stack without overlap (as the normal-size test
  asserts), or the find strip is hidden when there is no room.
- **Actual:** full overlap; only a degenerate window is affected.
- **Fix:** clamp the find strip to the space above the status, or skip it when
  `client < status + find`.

### F-AR-007 - S4 - confidence: high

**The seeded randomized test cannot catch a "never opens" regression and
shares the parser with its oracle.**

- **Evidence:** `tests/status.rs:222-351` asserts only that any emitted
  `OpenUrl` is allowlisted; a `link_click` that silently stopped opening
  allowed links would still pass. The link oracle uses the same
  `parse_inline_tree`/`link_url` production code, so it validates block and
  definition selection, not parsing or URL extraction. The file/dirty/
  encoding/eol items are not checked after each event (only position and
  selection).
- **Repro:** read tests/status.rs; reason about deleting the
  `effects.push(Effect::OpenUrl(url))` line in `link_click` - the seeded test
  would still pass (the deterministic shell tests would fail, so the overall
  gate holds).
- **Expected:** the seeded test asserts the link gesture's positive outcome and
  more status fields.
- **Actual:** it asserts only "no disallowed URL was opened".
- **Fix:** when the oracle says the probed offset is inside a link whose
  scheme is allowed and modifiers are Ctrl, assert `OpenUrl` is present; add
  dirty/file-label/encoding/eol oracles.

### F-AR-008 - S4 - confidence: high (not reachable through `App`)

**`caret_line_column` on a raw CRLF buffer reports a column inside the line
break.**

- **Evidence:** `TextBuffer` keeps `\r` (ropey is `\n`-only). For
  `"a\r\nb"`, offsets 2 (between `\r` and `\n`) and 3 both are char
  boundaries: offset 2 -> `(1, 3)`, offset 3 -> `(2, 1)`.
- **Repro:** probe `elide_and_columns_with_multibyte`.
- **Expected:** an offset in the break is arguably `(2, 1)` (or at least the
  col is not past the visible line).
- **Actual:** `(1, 3)`.
- **Fix:** none required for this unit - `App` normalizes CRLF to LF on open
  and on text input, so the status line never sees this; document the caveat
  or map offsets inside a CRLF break to the next line.

## What held up

- **`link_at` range semantics:** a full byte-offset sweep of mixed documents
  shows exact half-open behavior (`start` resolves, `end` does not), across
  multibyte text, hidden markers, destinations, gaps and the document end;
  `usize::MAX` and non-char-boundary offsets return `None` or a link without
  panicking. Empty document: `None`.
- **Nearest enclosing construct:** emphasis inside a link resolves the link;
  an image inside a link resolves the image by range size.
- **Reference resolution:** full/collapsed/shortcut forms, case-insensitive
  and whitespace-normalized labels, missing references resolve nothing, a full
  reference does not fall back to a shortcut, duplicate definitions resolve
  the first in document order (CommonMark), and definitions in a later block
  resolve.
- **Definitions after edits:** an edit touching a definition invalidates the
  retained map (`rebase` refuses spanning edits) and `link_at` rebuilds from
  the index; undo/redo restore the original/edited URL correctly. An edit that
  breaks a definition (`abc [r]: ...`) correctly stops resolving.
- **Code contexts:** inline code spans and fenced code never resolve links.
- **Block prefixes:** list, blockquote, table cell and setext-heading links
  resolve; offsets are absolute source bytes.
- **Soft wraps:** clicking the continuation line of a wrapped link still
  resolves it.
- **Scheme allowlist:** `file:`, `FILE:`, `javascript:`, mixed-case
  `JavaScript:`, `java\tscript:` (refused as no scheme), `vbscript:`, `data:`,
  `ftp:`, `www.`, relative paths, empty strings, `1http:`, ` http :`,
  fullwidth-colon and leading NUL/ZWSP variants are all refused; only
  `http`/`https`/`mailto` (ASCII case-insensitive) open. `open_url_for` trims
  and only prepends `mailto:` for address-shaped destinations. No bypass found
  (see F-AR-005 for shape hardening).
- **Click policy:** the modifier matrix is exactly Ctrl-without-Alt/Shift
  (Shift, Ctrl+Shift, AltGr and Alt do not open); plain click places the caret;
  Ctrl+click on a link neither moves the caret nor disturbs an existing
  selection; click at `range.end` does nothing; Ctrl+click on non-link or
  undefined reference does nothing; opening works during a pending save; the
  settings sheet captures `LinkClick` while open.
- **Status content:** empty document and EOF give `(1,1)` and the expected last
  position; CRLF files (normalized) give LF-based positions; multibyte and
  astral text count one column/one selection char per scalar (documented
  convention; Windows editors often use UTF-16 units, but the choice is stated
  and consistent); dirty clears on undo to the save point; path middle
  elision never exceeds its budget and keeps the file name; theme changes
  reproject with the new palette.
- **Geometry:** the status strip is bottom-anchored (`y + height == client`),
  the viewport equals `client - status - find`, resize re-derives it, a zero
  height client plans a zero-height status, and NaN/infinite/negative resize
  values, NaN mouse points and NaN wheel deltas never panic.
- **Goldens:** the two golden diffs are exactly the intended viewport shrink
  (all line `y` values -4 in the scrolled showcase, two lines fall out of
  view), the added status rows and the find strip moving up; no run text,
  style or span changed. The status `Ln 20, Col 1` is the source position of
  the selection head at `Rich Markdown blocks` (fixture line 20), not a
  desync with visual line 18.
- **Gates:** all `kern-shell` suites pass on this host (253 tests across 18
  binaries), the new link/status suites pass (27), `cargo check`/`clippy -D
  warnings` for the Windows GNU target and the host pass, and `cargo fmt
  --check` is clean.
- **Not verifiable here:** `ShellExecuteW` dispatch, the hand cursor and GDI
  status painting (no Windows host) - the code reads sound (isize result check,
  live `hwnd`, NUL-terminated wide strings, clip restored), but they remain
  type-checked claims.
