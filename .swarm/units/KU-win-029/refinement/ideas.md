# KU-win-029 refinement ideas - after links and the status line

Advisory brainstorm for what follows KU-win-029. Nothing here is committed scope.
Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not
do this), **Open** (needs evidence or a product decision).

What landed in 029 (per the build report): `EditorState::link_at` + `link_url`,
`Event::LinkClick`/`Effect::OpenUrl` with a Ctrl+click policy and an
http/https/mailto allowlist, `StatusInfo`/`StatusPaint` with
path/dirty/position/selection/encoding/EOL/message, viewport math from a stored
client height (status line + find strip), a GDI status row, the hand cursor and
`ShellExecuteW`. The last three are type-checked only - there is still no Windows
host in this environment. 897 tests pass across 62 suites.

This is the file 028's ideas predicted: link handling and the status line were
its #1 pick and they shipped; readable width was #2 and is still unapplied.

---

## 0. Facts found while reading (they shape every section below)

Paths are relative to `windows/crates/`.

1. **`link_at` re-parses a block per call.** It builds a fresh one-entry
   `InlineCache` every time (`kern-view/src/state.rs:484-501`). The hand-cursor
   path calls it on every `WM_SETCURSOR` (`kern-shell/src/win32.rs:483-504`),
   which Win32 sends per mouse move. There is no hover cache and no
   `MouseKind::Move` (`kern-shell/src/app.rs:242-253`); `WM_MOUSEMOVE` only
   records the host's last position (`win32.rs:465-467`).
2. **The URL decision is spread over four functions**
   (`kern-shell/src/app.rs:2786-2862`): `ALLOWED_LINK_SCHEMES` is
   http/https/mailto; `link_scheme` is the extractor; `open_url_for` upgrades a
   bare email to `mailto:`; `link_scheme_allowed` is the case-insensitive gate.
   `link_scheme("C:\\notes.md")` reads a scheme of `C`, so a Windows path is
   refused with the misleading message `Cannot open this link (C)`.
3. **`link_at` is half-open and nearest-enclosing** (`state.rs:496-500`). A
   click on a widget's right edge maps to the offset after the widget and
   resolves nothing (also listed as a 029 limitation).
4. **The status line is always on.** `PaintPlan.status` is always `Some`
   (`app.rs:2524`), `StatusInfo` is derived on demand from live state
   (`app.rs:873-887`), the strip is full-width and bottom-anchored
   (`app.rs:890-897`), and `Config` has no status field
   (`kern-shell/src/config.rs:76-92`).
5. **Bottom chrome already has one owner.** `editor_viewport_height` is
   `client - status - find strip` (`app.rs:2140-2147`) and `set_client_height`
   is the only writer (`app.rs:2151-2159`). That is the right foundation for
   anything else that consumes the bottom.
6. **Mouse clicks are not guarded against chrome.** `handle_mouse` checks the
   find strip when it is open, but never the status row
   (`app.rs:1519-1552`). With no find strip, a click on the status row reaches
   `caret_at` and clamps to the last line; with the find strip open, the same
   click focuses the find field. A Ctrl+click there can even open a link at the
   end of the document.
7. **Path elision is a char budget, not a pixel budget.** `STATUS_PATH_BUDGET`
   is 64 chars (`kern-shell/src/status.rs:24,119-136`); the GDI row draws the
   left item and the right group with only the row clip as a backstop
   (`kern-shell/src/gdi.rs:732-777`), so a long path and a long message can
   overlap on a narrow window.
8. **`readable_width` is persisted but unapplied**
   (`config.rs:87-91`, marked "Reserved"). `kern-layout` has no margin or inset
   concept; `LineBox.x` is documented as `0` "until block indentation is
   modelled" (`kern-layout/src/layout.rs:29-30`); `Layout` and `LayoutEngine`
   hardcode `x: 0.0` (`layout.rs:191,531`; `kern-layout/src/engine.rs:1393`);
   and both hit-test clamps ignore `line.x` (`kern-layout/src/hit.rs:88-97`;
   `engine.rs:1665-1674`). Paint already adds `line.x`
   (`app.rs:2450,2464,2472,2676`).
9. **A readable-width change is deliberately treated as non-layout.**
   `apply_settings` calls it palette-only and skips the metrics/relayout path
   (`app.rs:1220,1254-1256`). After insets exist that assumption flips: it
   becomes a layout-owned setting.
10. **Two paint paths bypass `LineBox`.** The empty-document synthetic caret is
    hardcoded at `x: 0.0` (`app.rs:2485`) and the synthetic composition piece
    uses `piece.x` (`app.rs:2497`). Both need the inset once lines can start at
    `x > 0`.
11. **The shaping seam is style-blind.** `TextMetrics::shape(text)`
    (`kern-layout/src/metrics.rs:128-145`) receives no style or font, although
    `DisplayKind::Text` already carries a `StyleSet`
    (`kern-core/src/display.rs:98-100`). Bold/italic advances cannot be
    measured today.
12. **The plan carries no shaped clusters.** `TextRun` is
    `x,width,text,style` (`kern-shell/src/paint.rs:137-150`), so a shaping
    painter would have to re-shape and could disagree with layout.
13. **The `windows` crate is cheap to type-check here (measured today).** In a
    scratch spike (`/tmp/opencode/dwrite-spike`) with
    `windows = 0.61.3` and only `Win32_Graphics_DirectWrite` + `Win32_Foundation`,
    a cold `cargo check --target x86_64-pc-windows-gnu --offline` took ~4.2 s
    wall; a warm re-check took ~0.06 s; adding Direct2D, DXGI and
    WindowsAndMessaging features re-checked in ~2.7 s. The cold number includes
    syn/quote/windows-implement, which this workspace already builds for
    serde_derive, so the marginal workspace cost is the windows-core chain plus
    the feature-gated `windows` crate: seconds. A full GNU build could not be
    measured (no `x86_64-w64-mingw32-dlltool` here). `kern-shell` already
    declares `rust-version = "1.85"` (`kern-shell/Cargo.toml:5-6`), above
    windows 0.61.3's 1.74, so no MSRV bump is implied.
14. **There are no shell-level benchmark rows.** `kern-bench` depends only on
    `kern-core` (`kern-bench/Cargo.toml:9-14`); `windows/benchmarks/` does not
    exist.
15. **`BRING-UP.md` is stale.** It still says "No settings UI, theme/dark mode"
    (`windows/BRING-UP.md:72`) though the sheet landed in 028, never mentions
    links or the status line, and points at a `KERN_LATENCY_LOG`
    (`BRING-UP.md:68`) that exists nowhere in code.
16. **One document per app.** `App` owns a single `EditorState`
    (`app.rs:483-546`), the settings sheet is a settings-specific overlay
    (`paint.rs:240-266`), and `Config` has no recent-files list.

## 0.1 What must not regress

- **Link resolution stays source-offset based:** half-open ranges, nearest
  enclosing construct wins, reference links resolve through the definition map,
  an undefined reference resolves nothing.
- **The scheme allowlist never widens by accident:** no `javascript:`, `data:` or
  `file:` through any path, including hover hints and future keyboard open.
- **The click policy stays explicit:** plain click places the caret,
  Ctrl+click opens, Ctrl+Shift+click extends the selection, Ctrl+Alt is AltGr.
- **Status is derived, never stored:** no stale path, position, encoding or EOL.
- **One viewport source of truth:** find strip and status line compose through
  `editor_viewport_height`; no consumer subtracts chrome on its own.
- **Palette totality and contrast:** the status row reuses `find_bar`/`text`;
  any new role needs its pair tests.
- **Renderer neutrality:** `PaintPlan` carries no Win32 types; `kern-view`
  stays `#![forbid(unsafe_code)]`.
- **One geometry walk:** paint and hit testing read the same `line.x`/insets.
- **No claim without a run:** GDI status painting, the hand cursor and
  `ShellExecuteW` stay "type-checked" until a Windows session observes them.

---

## 1. Link and status follow-ups

### 1.1 One URL policy table instead of four functions (Recommend, small)

The current split works but makes every future scheme/relative-link decision a
four-site edit. Replace it with one pure function returning a decision, and keep
`Effect::OpenUrl` as the only OS hand-off:

```rust
pub enum LinkDecision {
    Open(String),          // ready for Effect::OpenUrl
    OpenDocument(PathBuf), // only if relative .md links are adopted (1.2)
    Refuse(LinkRefusal),
}
pub enum LinkRefusal { Empty, NoScheme, LocalPath, Unsupported(String) }
```

The table the tests should pin, one row per destination form:

| Destination | Scheme read | Today | Proposal |
|---|---|---|---|
| `https://example.com/x` | `https` | open | open |
| `HTTP://EXAMPLE.COM` | `HTTP` | open | open (case-insensitive) |
| `mailto:a@b.c` | `mailto` | open | open |
| `<user@example.com>` (destination `user@example.com`) | none -> `mailto` | open | open |
| `  https://x  ` | `https` | open | open (trimmed) |
| `http:` / `https:` (empty rest) | `http` | open, then a ShellExecute failure box | **Open:** refuse an empty target with a status message |
| `file:///C:/Windows/notepad.exe` | `file` | refuse | refuse (keep) |
| `javascript:alert(1)` | `javascript` | refuse | refuse |
| `data:text/html,...` | `data` | refuse | refuse |
| `ftp://host/x` | `ftp` | refuse | refuse, or open if the program wants it (Open) |
| `notes.md`, `./notes.md` | none | refuse | **Open:** document link (1.2) or keep refusing |
| `#heading` | none | refuse | **Open:** anchor jump once the outline exists |
| `C:\notes.md` | `C` (!) | refuse as "(C)" | refuse as `LocalPath`; fix the message (Recommend) |
| `\\server\share\x.md` | none | refuse | refuse as `LocalPath` |
| `www.example.com` | none | refuse | **Open:** auto-https is a guess; leave refused |
| `` (empty) | none | refuse | refuse |

The drive-letter row is the one small bug worth fixing in the table rewrite:
detect `X:\`/`X:/` and `\\` before scheme extraction so the message says "local
path", not a one-letter scheme.

### 1.2 Relative and local links: resolve or refuse deliberately (Open)

`file:` is refused for good reasons (it can launch anything), but a relative
link to a sibling Markdown file is the common case in a notes folder. Two
honest options:

| Option | Behavior | Cost | Verdict |
|---|---|---|---|
| A. Keep refusing every non-http(s)/mailto target | today | zero | defensible for v1 |
| B. Resolve relative links against the document directory: `.md`/`.markdown` open as a document through the existing dirty guard (`Event::Open`), everything else refused | useful | small in `kern-shell` (needs the document path), testable headlessly | **Option**, decide before the outline |
| C. Also open local images/documents through `ShellExecuteW` | convenient | widens the security surface | Reject |

If B is adopted, `#heading` becomes an anchor jump (needs the outline's heading
list) and the policy table grows one row. Do not adopt C without a product
decision: the allowlist is a security boundary, not a limitation to paper over.

### 1.3 Hover: cache the query, hint the destination (Recommend cache, Option hint)

The hand cursor is the only hover feedback and it costs one block parse per
`WM_SETCURSOR`. Two separable improvements:

- **Cache (Recommend, small).** In the host, remember
  `(source_offset, Option<LinkInfo>)` and recompute only when the offset
  changes; skip entirely while the settings sheet is open (today hovering a link
  hidden under the sheet still shows the hand). This is purely host-side and
  needs no app event.
- **Destination hint (Option).** Show the link destination in the status row
  while hovering: a deduplicated `Event::HoverLink(Option<String>)` (emit only
  when the URL changes, never per pixel), stored in a `hover: Option<String>`
  *separate* from `status_message` so a refusal is not clobbered, appended as a
  `link` item in `StatusInfo::items`. This gives link discovery without a
  tooltip window and is fully headless-testable.
- **Tooltip window (Reject for now).** A Win32 tooltip or a painted popup is
  host-only, unobservable here, and the status hint covers the need until
  bring-up.

The same cache also makes a future "caret inside a link shows its target"
(1.6) cheap.

### 1.4 Status-line toggle (Option, default on)

`PaintPlan::status` is already `Option`, so the model is ready. Adding
`status_line: bool` to `Config` plus a sheet row is small, and with default on
no existing golden changes (only the sheet's row list does). Two cautions:

- `editor_viewport_height` and `status_paint` must read the same predicate, or
  the viewport and the row disagree.
- The status row is currently the only place a refused link explains itself. If
  it can be hidden, refusals need another channel (find-strip message or a
  title flash), or the toggle must come after link feedback moves.

Recommend waiting for bring-up feedback before adding it; it is not a v1 need.

### 1.5 Path elision by pixels, and the left/right collision (Recommend, small)

`64 chars` is not a width budget: a CJK path or a 150% DPI font overflows while
a short ASCII path wastes space. Move the elision into the plan builder (where
metrics exist), compute the right group's width first, and give the file item
`rect.width - 2*padding - right_width - gap` pixels. Elide the directory part
first so the file name survives. Do the same for the message item, which is
currently unbounded.

Tests: 200 px window, 96/144 DPI, CJK path, long refusal message, empty path,
exactly-fitting budget. The GDI clip stays as a backstop, not the design.

### 1.6 Status content details (Option)

- `0 sel` is always shown. Hiding the selection item when collapsed saves the
  scarcest space; keeping it makes the right group stable. Pick one and test it.
- `Col` counts characters (a tab is one, an astral char is one). VS Code counts
  UTF-16 units. Document the choice; a visual column is a later option.
- The message currently survives caret moves. A transient message should
  probably clear on the next unrelated action (or Escape); no timer exists in
  the app, so an explicit clear rule is cheaper than a timeout.

### 1.7 Clicks on chrome must not reach the editor (Recommend, bug fix)

Guard the status row (and the find-strip region when closed) before
`caret_at` in `handle_mouse`. Today a click on the status bar moves the caret to
the last line and a Ctrl+click can open a link there; with the find strip open
it focuses the find field. Tests: click and Ctrl+click in the status rect leave
caret, selection, find focus and effects unchanged; the same at the find-strip
rect when closed.

### 1.8 A keyboard path to open a link (Recommend, small)

Ctrl+click is the only way to follow a link: mouse-only. `Ctrl+Enter` is free in
both the view keymap and the shell (`kern-view/src/input.rs:164-179` has no
Enter case). Route it to the same `link_click(caret.offset, ctrl, effects)`
handler and test: link at the caret opens, caret outside a link does nothing,
refused scheme messages, and no effect when the settings sheet is open.

### 1.9 Widget-edge link resolution (Recommend, small)

A click on an image widget's right edge maps past its source range. Probe the
hit offset and `offset.saturating_sub(1)`, or expose the widget's source range
from the layout. Test an image link clicked at both halves and at the boundary,
plus an image inside a link label (nearest enclosing still wins).

### 1.10 Paint links as links (Option, host-only)

`Style::Text { link: true }` maps to `Role::Link`, but GDI never underlines a
link run. Draw a one-pixel line under link runs (or an underlined font variant)
in the GDI painter. Type-checked only, like the rest of the GDI polish; add it
to the bring-up observation list rather than calling it done.

---

## 2. Readable width insets: yes, the next unit (Recommend)

This is the clearest headless follow-up: a setting the sheet exposes does
nothing. But it is not a one-line margin - it is a three-crate change whose core
is the hit-test coordinate fix.

### 2.1 The seam list

| Crate | Change |
|---|---|
| `kern-layout` | `LayoutInsets { left, right }` (or an `x_origin` + content width); `content_width = (width - left - right).max(0)` for wrapping; `LineBox.x = left` in `Layout` (`layout.rs:191,531`) and `LayoutEngine` (`engine.rs:1393`) |
| `kern-layout` hit testing | subtract `line.x` in **both** copies: `hit.rs:96` (`point.x.clamp(0.0, max_x)`) and `engine.rs:1673`; a shared helper would stop the next drift |
| `kern-view` | `Command::SetInsets { left, right }` (or fold both into a width command) + a state field; mark layout dirty once so a resize does not rewrap twice |
| `kern-shell` | pure `readable_insets(client_width, readable_width) -> LayoutInsets` (`left = right = ((width - readable)/2).max(0)` when readable < width, else 0); apply on `Event::Resize` and `Event::SettingsChanged` |
| `kern-shell` paint | the empty-document synthetic caret (`app.rs:2485`) and composition (`app.rs:2497`) must use the inset; chrome (find strip, status, sheet) stays full width and the sheet stays centered on the client |
| `kern-shell` settings | `apply_settings` must stop calling readable width "pure app state" (`app.rs:1220,1254-1256`); the settings-sheet test asserting it is not metric-owned changes meaning |

Paint already adds `line.x` for selections, runs, find spans and composition
(`app.rs:2450,2464,2472,2676`), and the caret rect goes through
`LayoutView::caret_rect_with` (`engine.rs:1650`). The missing pieces are exactly
the two clamps and the two synthetic paint paths - which is why the hit-test fix
is the unit, not a footnote.

### 2.2 Alternatives considered

| Option | Idea | Verdict |
|---|---|---|
| A. Shell-only translation: keep layout full width, add the margin in the shell for paint and input | no layout change | **Reject**: two coordinate systems, and every future consumer (find spans, IME, selection) must remember the translation |
| B. Width only: set the layout width to the readable width and leave `x = 0` | one-line-ish | **Reject**: the column is left-aligned, not centered, and the product asked for a centered readable column |
| C. Insets in layout (above) | one geometry owner | **Recommend** |
| D. Max-width with a per-block left offset only | simpler than C? | same as C in practice; keep the `{left, right}` shape for a future outline sidebar |

### 2.3 Semantics to decide while there

- **Pixels or ems?** `readable_width` is pixels today, so a font-size change re-wraps differently at the same column width. Pixels are defensible if documented; ems survive font changes better (Open).
- **Window narrower than the readable width:** insets become zero (full width), not a negative margin.
- **Scrollbar:** the native scrollbar is non-client, so `width` excludes it; no adjustment needed.
- **Find strip / status / sheet:** full client width; the sheet is centered on the client, not the column.
- **Composition and caret on an empty document:** use the inset.
- **Horizontal scroll:** none exists; a readable width larger than the window simply becomes full width.

### 2.4 Tests

Inset math (off, wider/narrower/equal window, NaN, infinity, negative), wrap
width shrinks, `line.x == left` for both `Layout` and `LayoutEngine`,
hit-test round trip `offset_at_point(line.x + k) == offset_at_point_uninset(k)`,
caret/selection/find spans/composition shift by the margin, empty-document
caret, resize re-centers, settings change re-centers, scrollbar height
unchanged, a non-zero-inset paint-plan golden.

### 2.5 Is it the next unit?

Yes. It completes a user-facing setting, exercises the layout/hit/paint seams
that every later feature (outline sidebar, images, DWrite) also needs, and is
fully testable here. It is medium effort, not small: treat it as a proper unit
with the two hit-test copies in scope.

---

## 3. Feature candidates

Scores 1-5: value = product value, effort = cost (5 = most), risk = chance of
subtle bugs or rework. "Headless" = buildable and fully testable on this host.

| Feature | Value | Effort | Risk | Headless now | Host needed | Call |
|---|---:|---:|---:|---|---|---|
| Quick open / recent files (Ctrl+P) | 3 | 2 | 1 | filter model, selection, open effect | recent list from config; optional dir scan | **Recommend** after the list overlay |
| Outline overlay | 2.5 | 1.5 | 1 | headings from the block index, jump | paint | **Option** |
| Tabs / multi-document | 4 | 4 | 2.5 | session model only | strip paint, window state | **Open** (product) |
| Images (local) | 3 | 3.5 | 2 | decode/size | draw | **Option** after a renderer |
| Math | 2 | 4 | 3 | no | no | **Reject for v1** |
| Mermaid | 1.5 | 4.5 | 3 | no | no | **Reject for v1** |
| R1b plan chrome (code bg, quote bars, table rules, task boxes, strikethrough) | 3 | 3 | 1 | yes, plan + goldens | GDI paint | **Recommend** before DWrite |

- **Quick open (Recommend, with prerequisites).** Daily value is high and the
  model is headless. It needs two things first: `recent: Vec<PathBuf>` (MRU,
  capped, deduped) in the config, and the second overlay. The settings sheet's
  `SheetPaint` is settings-specific (`paint.rs:240-266`); the second overlay is
  the moment to generalize to a `ListOverlay` (rows with id/label/value/
  selected, footer) instead of copying the sheet. Open through the existing
  dirty guard (`Event::Open`). Fuzzy subsequence filter, basename matches
  ranked first, empty query shows recents, missing files dropped.
- **Outline (Option).** Headings are a pure read of the block index; as a second
  `ListOverlay` page it is cheap after quick open, and `#heading` link anchors
  (1.2) reuse its list. A true sidebar is later: it consumes width and changes
  the layout/inset model.
- **Tabs (Open, product).** `App` owns one document, one find bar, one sheet.
  Multi-document means per-document undo/find/scroll and a session model - a
  large refactor. One document per window is a defensible v1; do not start
  before the product says tabs are in v1.
- **Images (Option).** The widget placeholder exists but the plan has no image
  payload and GDI has no renderer. Payoff arrives with the D2D path. Defer.
- **Math / Mermaid (Reject for v1).** No headless validation, heavy renderers,
  and a half-renderer is worse than the code block. Declare the limitation in
  the docs.
- **R1b plan chrome (Recommend before DWrite).** Not in the original list, but
  it is the largest visible WYSIWYG gap, fully backend-neutral, and testable
  here. A DWrite painter consumes the same plan; GDI benefits today.

---

## 4. DirectWrite backend

### 4.1 The binding decision, with the measured number (Recommend the `windows` crate)

| Path | Vtables to hand-write | Measured compile cost | Risk |
|---|---|---|---|
| `windows` crate, feature-scoped in `kern-shell`'s `cfg(windows)` deps | 0; COM callbacks via `#[implement]` | ~4.2 s cold GNU check (DWrite + Foundation, fresh target dir), ~2.7 s re-check with D2D + DXGI + WindowsAndMessaging, ~0.06 s warm | low unsafe surface; a second binding family beside `windows-sys` |
| Hand-rolled COM vtables over `dwrite.dll` | ~6+ (factory, font collection/family/font/face, analyzer, analysis source/sink, renderer) | ~0 s dependency | high: an unverifiable vtable layout on a platform we cannot run |

The number is seconds, and the workspace already builds syn/quote for
serde_derive, so the marginal cost is smaller than the cold spike. **Recommend
the `windows` crate.** Two counterpoints to record, not to block on:

- It means `kern-shell` links two binding families (`windows-sys` for the host,
  `windows` for DirectWrite). That is a policy smell but not a correctness issue; migrating the host to `windows` is a separate unit if the program wants one family.
- The version must be pinned in the workspace lock and revisited deliberately.

### 4.2 The pure shaper half (Recommend, fully testable here)

Everything that can be decided on Linux belongs in `kern-layout`, behind a
defaulted trait hook, with the DWrite adapter as one implementation:

```rust
// kern-layout, pure:
pub struct GlyphCluster { pub utf16: Range<usize>, pub advance: f32 }
pub fn clusters_from_glyph_runs(text: &str, glyphs: &[GlyphCluster]) -> ShapedRun
```

- Map UTF-16 cluster ranges to UTF-8 byte ranges (surrogate pairs, astral chars).
- Merge clusters that would split a code point or leave a gap; drop empty ones.
- Validate with `ShapedRun::is_valid_for`; on an invalid run fall back to the
  default shape (release) and assert (debug), exactly like the trait contract.
- Replay recorded DWrite output through the 025 fixture/replay path: emoji ZWJ,
  combining marks, `fi` ligature, kerning pair, CJK fallback, missing glyph.
- **Bidi is a declared limitation for v1.** DWrite reorders RTL visually; the
  display map is logical. Restrict the first shaper to LTR and test that RTL
  input is either shaped logically or rejected, not silently reordered. Full
  bidi is its own unit.

### 4.3 The adapter: two shapes, pick the smaller first

| Adapter | Interfaces to implement | Gives | Control | Verdict |
|---|---|---|---|---|
| `IDWriteTextLayout` + `IDWriteTextRenderer` | 1 callback (renderer) | glyph runs, cluster maps, fallback, bidi | less | **Recommend first cut** |
| `IDWriteTextAnalyzer` + `IDWriteTextAnalysisSource/Sink` + `GetGlyphs`/`GetGlyphPlacements` | 2 callbacks plus explicit glyph calls | per-run glyphs and advances | full | Option after the first cut |

Both need `IDWriteFactory`, a text format, and font metrics for
`line_height`/`ascent`. The layout path duplicates wrapping we do not want, so
create a layout with no wrap width for one line and read its glyph runs; it is
still the fewest hand-written COM objects. The analyzer path is where
per-cluster control lives if the layout path's cluster map proves too coarse.

### 4.4 Shaped painting: one source of truth (Recommend design now)

| Option | Idea | Verdict |
|---|---|---|
| A. Painter re-shapes with its own settings | `TextOut`-style remeasure | **Reject**: two sources of truth |
| B. Plan carries shaped clusters | `TextRun.clusters: Option<Vec<ClusterPaint>>` (byte range + advance) | **Recommend when goldens need it**; backend-neutral, no glyph ids |
| C. Painter shares the layout's shaper/format/cache | pass the same metrics instance to the painter | **Recommend first**: deterministic by construction, no plan change |

The plan must never carry glyph ids (font-specific). C plus a recording-painter
assertion `sum(cluster.advance) == run.width` proves paint and layout agree;
B is the durable artifact once a shaped golden exists. `CachingMetrics` already
keyed by run text makes C cheap.

### 4.5 Two seam gaps to close before the adapter

- **Style-aware shaping.** `shape(text)` cannot see bold/italic/code, so a
  DWrite backend would measure every run with one format while the painter draws
  bold with another font. Add a defaulted `shape_styled(text, style)` (the
  default delegates to `shape`), with a layout-owned `FontStyle` derived from
  `StyleSet`. The display map already carries the style
  (`kern-core/src/display.rs:98-100`).
- **Fallback.** The layout path does fallback internally (good); the analyzer
  path needs a codepoint-range table shared by metrics and painter, or wrap
  widths drift from painted glyphs. Pure table + recorded arrays here; the
  `GetGlyphIndicesW` probe only on Windows.

### 4.6 What Linux can validate

The UTF-16 map, cluster normalization, advance merging, fixture replay, styled
mock differentials, fallback table, and golden plans. It cannot validate real
glyph runs, baseline/antialiasing, font availability, hinting, bidi reorder, or
performance. Those stay claims for bring-up.

### 4.7 Order I would defend

Pure half + style seam -> shaped plan field -> first DWrite adapter (layout path)
after the first bring-up -> analyzer path only if needed. Do not write the COM
backend before a Windows session can observe it.

---

## 5. Benchmark packet and the first bring-up session

### 5.1 What is still missing

- Shell rows in `kern-bench` (it only depends on `kern-core` today).
- `windows/benchmarks/` packet directory and claim rules.
- `KERN_LATENCY_LOG` in the host: documented at `BRING-UP.md:68`, absent from code.
- The `cli_contract` timing flake fix (already in the program backlog).
- A current `BRING-UP.md` (fact 15).

### 5.2 Shell rows to add now (all headless)

`kern-bench` can depend on `kern-shell` without a cycle; on Linux `PlatformMetrics` is the mock, so the rows are honest for the state machine and plan, not for GDI.

| Row | What it answers |
|---|---|
| `app_open_ms` | open a fixture + first layout |
| `keystroke_to_plan_ms` p50/p95 | handle one text event + build the plan |
| `paint_plan_ms` | plan only |
| `status_info_ms` | status derivation (new in 029) |
| `link_at_ms` | hover resolution in a link (new in 029) |
| `find_query_ms`, `replace_all_ms` | find/replace regressions |
| `settings_open_ms`, `settings_step_palette_ms` | sheet cost |
| `font_change_relayout_ms` | answers the 028 font-debounce question over the 3.8 MB fixture |
| `sheet_paint_ms` | plan with the sheet open |

Host rows (latency log): paint, GDI text, open/save dialogs, `ShellExecuteW`, config save.

### 5.3 `KERN_LATENCY_LOG`

Opt-in env var naming a CSV path. One small module records `ts,event,kind,ms`
around message handling and paint with `Instant`, appends one line, flushes per
line, and never logs text or paths. The formatting and file lifecycle are pure
and testable here; the timing call sites are Windows-only. Fix `BRING-UP.md` if
the design differs from what it documents.

### 5.4 `BRING-UP.md` refresh (part of the packet)

It is stale in three ways: it says no settings UI/theme (028 landed), it does not
mention links or the status line (029), and it cites a latency mechanism that
does not exist. Rewrite it before the next host session so the checklist the
session uses is the checklist the code supports.

### 5.5 First bring-up session: what to validate after 029

1. Build + full tests (MSVC), launch `stress-test.md`, screenshot.
2. **Status line:** every field after move/edit/save/open/encoding change/CRLF;
   long path elision; theme switch; find strip + status together (viewport
   math); 100/150/200% DPI; empty document; a huge selection.
3. **Links:** Ctrl+click http/https/mailto; hand cursor; plain click places the
   caret; Ctrl+Shift+click extends; `file:`/`javascript:` refusal message and
   its clearing; image-link edges; click on the status row (observe the 1.7
   bug); hand cursor under the open settings sheet (observe).
4. **Settings sheet:** all rows; readable width still a no-op until insets
   land - record it as a known gap, not a bug; font-step latency against the
   new bench row.
5. **IME** near the bottom of the viewport with the status row present.
6. File matrix, packaging, smoke script (unchanged from the checklist).
7. **DWrite spike on MSVC:** `cargo check --timings` with the pinned `windows`
   features; record the number next to the Linux one (~4 s cold here).
8. **GDI probe:** `GetCharacterPlacementW` on CJK/emoji/kerning pairs to decide
   whether GDI shaping is worth a fallback path.
9. Run the latency log on open/typing/scrolling and archive the report.
10. Write `claims.md`: every host claim gets a screenshot or a command.

### 5.6 What must not be claimed from the plan

GDI status painting, the hand cursor, `ShellExecuteW`, dark OS chrome, DWrite,
IME ordering, or readable width. The build report already lists the first three as type-checked only; keep that list current.

---

## 6. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk =
chance of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Config follow-ups** (custom palette persist, recent files, migration/backup) | 3 | 1.5 | 0.5 | 1.5 | Highest raw ratio; unlocks quick open |
| 2 | **Bring-up readiness packet** (shell bench rows, latency log, BRING-UP refresh, claims template) | 4 | 2 | 1 | 1.33 | Multiplier for every host claim |
| 3 | **Link/status polish** (chrome click guard, pixel elision, keyboard open, hover cache) | 2 | 1 | 0.5 | 1.33 | Small; one of these is a real bug |
| 4 | **Readable-width insets** | 2.5 | 1.5 | 0.5 | 1.25 | Completes the one lying setting; core hit-test seam |
| 5 | **Quick open + list overlay** (+ recents) | 3 | 2 | 1 | 1.0 | First product feature after the plumbing |
| 6 | **Outline overlay** | 2.5 | 1.5 | 1 | 1.0 | Cheap after quick open |
| 7 | **R1b plan chrome** | 3 | 3 | 1 | 0.75 | Most visible WYSIWYG gap; headless |
| 8 | **DWrite pure half** (cluster map, style seam, fallback table) | 3 | 3 | 1.5 | 0.67 | De-risks the adapter |
| 9 | **Tabs / multi-document** | 4 | 4 | 2.5 | 0.62 | Product decision first |
| 10 | **Images** | 3 | 3.5 | 2 | 0.55 | Needs a renderer |
| 11 | **Math / Mermaid** | 1.5 | 4 | 2.5 | 0.23 | Declare limitations |
| - | **Bring-up session** (host) | 5 | 3 | 3 | 0.83 | Outranks everything when a Windows host exists |

The two I would actually pick:

1. **Readable-width insets** - the best headless feature unit: it makes the
   setting true, fixes the two hit-test clamps, and establishes the inset model
   the outline sidebar and images will reuse. It is not the highest raw ratio,
   but it is the highest-value unit that does not depend on a product decision
   or a host.
2. **Bring-up readiness packet** - the program's non-negotiable is claim-safe
   performance, and the first Windows session is the long pole: give it bench
   rows, a latency log, an honest checklist and a claims template before it
   happens. If no host is expected this cycle, swap this for **quick open**
   (after the config/recents and list-overlay prerequisites) or fold
   **link/status polish** into the readable-width unit's shell half.

If a Windows host appears, the bring-up session itself replaces #2; if data
fidelity is the priority, config follow-ups (#1 by ratio) pairs naturally with
quick open.

---

## 7. Open questions

1. Status line: always on, config toggle, or auto-hide? Where does refused-link feedback live if it can be hidden?
2. Status column: character column (today), UTF-16 column (VS Code), or visual column (tabs/astral)?
3. Path elision: chars or pixels; should the file name always win over the directory?
4. Relative links: keep refusing, open `.md` as a document, or add `#heading` anchors? All three can coexist, but decide before the outline.
5. Which schemes beyond http/https/mailto, if any (`file`, `ftp`, `tel`)? The allowlist is a security boundary.
6. Hover hint in the status row: yes/no; tooltip later?
7. Keyboard open chord: Ctrl+Enter or Alt+Enter?
8. Readable width: pixels or ems; inset or max-width?
9. Quick open and outline: one generic list overlay now, or two bespoke overlays?
10. Are tabs in v1? If yes, the session refactor should be planned before more per-document features.
11. DWrite binding: `windows` crate (measured acceptable) or a future migration to one binding family?
12. When is the first Windows host session? Every host-gated claim above waits on it.
