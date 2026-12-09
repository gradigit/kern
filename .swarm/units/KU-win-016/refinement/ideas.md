# KU-win-016 refinement ideas - after view integration: the O(n) remainder, shell M0, and the road to a real app

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed: the definition seam (`decorate_block_with_definitions`,
`InlineCache::parse_tree_with`, `DefinitionMap::rebase`, `BlockIndex::last_edit`)
and the view integration (`EditorState` now holds a `LayoutEngine`, a retained
`DefinitionMap` and rebases it per edit). Measured on the 3.8 MB fixture
(27,096 blocks, 56,454 lines): mixed throughput 3.9 -> 111 commands/s (~28x),
one-block sync 4.76 ms plain / 6.31 ms marker / 0.000 ms idle, and a claimed-block
edit no longer rebuilds the document's `DefinitionMap`.

The five open threads: the O(n) remainder of a sync (section 1), shell M0
(section 2), the DirectWrite adapter (section 3), app wiring order (section 4),
then the ranking (section 5).

## 0. What must not regress

1. **Differential equality with the M0 `Layout`** on every observable - it is
   the permanent oracle (`kern-view/tests/randomized.rs`,
   `kern-layout/tests/incremental.rs`). Never delete it.
2. **The exact numeric model**: `f64` local prefixes, `f64` block prefixes, one
   `f32` rounding on read, prefix comparisons that round the running sum to
   `f32` before testing (`engine.rs::BlockHeights::descent`).
3. **The reuse contract**: all four key components; reveal is the closed byte
   interval; the definitions stamp over-invalidates, never under-invalidates.
4. **`SyncStats` stays duration-independent.** Counters only - do not stuff
   timings into it for profiling (see 1.3).
5. **The 20x layout gate** and the "definitions stamp unchanged => no
   `DefinitionMap` rebuild" work proof (`index.cached_definitions()` stays
   `None`).
6. **`kern-view` stays `#![forbid(unsafe_code)]`**; every `unsafe` block of the
   shell lives in its Win32/GDI modules.
7. **The host suite stays host-runnable.** Windows code is `cfg(windows)` and
   the Linux tests exercise the platform-neutral layers, not a stub that
   drifts from the real one.

## 1. Remaining perf - what to measure, and what each measurement decides

### 1.1 The numbers do not yet add up; profile before optimizing

The command bench reports insert 23.8 ms, backspace 22.2 ms, undo 21.5 ms - but
a one-block sync is 4.76 ms and a move command (which also syncs) is 3.08 ms.
Roughly 17 ms of an edit command is **unattributed**. Candidate sinks, in
plausible order:

- `BlockIndex::apply_edit`: suffix drain + re-push of ~half the blocks, each
  `Block` carrying a `Vec<Container>`; rope remove/insert.
- `EditorState` allocations per command: `block_map()` builds
  `InlineCache::with_capacity(1)` on every call (`state.rs:692`), history
  records clone strings, `last_edits` grows.
- `rect_of` / `follow_caret` / `max_scroll` hit tests (should be microseconds).
- The engine's O(n) remainder (section 1.2), plus allocator churn from the
  five n-sized vectors.

**Recommend** one `samply record` (or `perf record`) of `command-bench` on a
quiet machine before writing any optimization. **Reject** optimizing by
intuition: the sync is not the whole command anymore.

### 1.2 The O(n) remainder inside `sync`

Per sync, even with one changed block (`engine.rs`, current lines):

| Work | Where | Shape |
|---|---|---|
| `mem::take(slots)` -> `Vec<Option<BlockSlot>>` -> drain -> new `Vec` | 684-687, 821-951 | every slot moved twice, ~n allocations |
| prefix/suffix id scan | 689-703 | O(n) compares |
| middle `HashMap<u64, usize>` | 704-714 | O(dirty region) inserts |
| `candidates` + `definition_flags` vectors | 716-726, 766-783 | 2n pushes |
| definitions stamp fold | 762-783 | n iterations + hash folds |
| `line_starts`/`display_starts` clear + re-push | 972-981 | 2n pushes |
| heights compare loop | 983-993 | n compares |
| `lines_after` recount | 960 | sum over n slots |

Idle is now O(1) thanks to the revision early-out, so this table only matters
for *real* edits and caret moves - exactly the interactive path.

### 1.3 Decision table: which measurement decides each cut

Measure with a profiler (symbol attribution) or, where a loop is too small to
attribute, a temporary `Instant` around that loop in a scratch branch of
`layout-bench` (never in `SyncStats`). Use **min**, not p50, on this shared
machine, and record the load average with every number.

| Candidate | Deciding measurement | Adopt when |
|---|---|---|
| **In-place slot permutation** (`splice` instead of take/drain/push; reuse the slots Vec) | share of sync samples in the Vec moves/allocator | moves+alloc >= ~30% of sync, or allocator calls per sync > a few |
| **Suffix patch of `line_starts`/`display_starts`** (constant deltas; skip when line delta is 0) | share in 972-981 | >= ~20% of sync, or the common typing case (line delta 0) still walks 2n |
| **`last_edit`-driven middle** (no prefix/suffix scan, no HashMap for the tail; only the dirty region gets candidates) | share in 689-760 | >= ~10% of sync, or the HashMap dominates the middle |
| **Incremental definitions stamp** (commutative aggregate, e.g. xor of a per-block mix, maintained as blocks change) | share in 762-783 | >= ~15% of sync |
| **Fenwick per array** (lines, display, height) with point updates | post-Tier-0/1 sync p50 | sync p50 > ~0.5 ms |
| **Implicit treap** over `BlockSlot` | sync p50 **and** read-path ns/op (`locate`, `line_at_y`, `line_at_source`, `caret_rect`, `offset_at_point`) | sync p50 > ~1.5 ms, or viewport-limited layout is scheduled (it needs O(log n) inserts anyway); must keep hit-test ns/op within ~10% of the flat arrays |
| **Viewport-limited layout** | cold-open `EditorState::new` vs the 100 ms first-paint budget, and width-change command time | cold open > 100 ms (today: index 69 ms + full layout 238 ms) or resize > ~50 ms |

The order matters: in-place + suffix patches + `last_edit` are cheap and decide
whether the order-statistic structure is ever needed. **Recommend** doing the
top four rows in one unit, then re-measuring before touching the treap.

### 1.4 Tier 0 leftovers, concretely

- **Recommend** in-place reconciliation: `slots.splice(prefix..old_len - suffix, new_middle)`
  and patch the prefix-array suffixes by `(line_delta, display_delta)`; when
  both are zero (the common typing case) the suffix arrays are untouched.
- **Recommend** update the height Fenwick only for blocks whose height changed
  (collect changed positions while building) - delete the n-wide compare loop.
- **Recommend** `lines_after = lines_before - lines_removed + lines_inserted`
  (the debug asserts already prove it).
- **Recommend** retain a scratch `InlineCache` in `EditorState` instead of one
  per `block_map()` call.
- **Option** cache the block's `f32` height on the slot: `LayoutView::block()`
  sums per-line `f32` differences today; the slot has the exact `f64` height,
  but the `f32` image must be verified equal in the differential.
- **Option** fuse `candidates` and `definition_flags` into the main loop (one
  less n-sized vector) - only worth it if 1.3 shows the allocations matter.

### 1.5 Tier 1 - the index already knows the answer

`last_edit` exposes the edit envelope but not the reparse range or suffix
split. `apply_edit` computes `from_idx`, `suffix_idx` and `delta`
(`block_index.rs:306-427`). **Option**: extend `Edit` with
`reparse: Range<usize>` (new coordinates) and `block_delta: isize`, then the
engine needs no prefix/suffix scan and no id map for the untouched tail. Only
do it if the profile shows that scan as a cost - it is one field, but it
changes a public struct.

Multi-edit batch syncs (build report limitation 1) stay a non-goal while the
view syncs per primitive edit. **Reject** optimizing for the 16-block bench
case; it is an artificial batch.

### 1.6 Tier 2 - order statistic, with an honest read-path warning

- **Recommend (a) Fenwick per array first** if sync p50 is still > 0.5 ms: O(log n)
  point updates, O(n) rebuild only when the block count changes, and reads keep
  the flat `Vec` random access.
- **Open (b) implicit treap/AVL** with subtree aggregates `(lines, display,
  height: f64)`. It removes `line_starts`, `display_starts` and `BlockHeights`,
  but turns O(1)-indexed binary searches into pointer chasing: the hit-test
  microbench (ns/op) is the guard, not just sync time. Only build it after a
  profile, and keep the current engine as the oracle.
- **Recommend** extracting one generic `f64` prefix structure shared by
  `BlockHeights` and `HeightSummary` while in there - they are near-duplicates
  with two numeric models that can drift.

### 1.7 Viewport-limited layout

The cold-open win, not the typing win. Today: ~300 ms to first paint (index +
full layout), budget 100 ms.

- **Recommend** an explicit request:
  `LayoutRequest { reveal, viewport: Option<(scroll, height)>, overscan }`;
  `None` keeps today's whole-document behavior and the differential keeps
  testing it.
- `BlockSlot` becomes `Exact { map, lines, .. } | Estimated { height }`. The
  exact set: every viewport line's block + overscan + the caret block +
  selection ends + composition range + the neighbour `Join` would touch.
- Estimation: a height cache keyed `(content_hash, width.to_bits())`, then
  `ceil(display_len_estimate * avg_advance / width) * line_height`; estimates
  must be finite and non-negative and only need to converge as blocks become
  exact.
- **Known cost**: `total_height` drifts as estimates become exact (scrollbar
  wobble). Pair with the existing anchor so the visible content does not jump.
- Tests: every line intersecting the viewport equals the oracle; the caret
  block is always exact; `line_at_y` inside the viewport equals the oracle;
  audit which motions call `line_at_source` on a possibly-estimated block
  (they should only need the caret block).
- Decided by the cold-open/resize measurement in 1.3, not by typing speed.

### 1.8 Small items seen while reading

- `has_no_block_claims` (`engine.rs:1065-1077`) duplicates the leaf list of
  `block_claims`. Keep it (it skips a real pass) but pin it with the existing
  differential, or expose one `kern_core::block_has_claims` so there is one
  source of truth.
- `block_claims` calls `buffer.char_to_line` per line (`decoration.rs:527`):
  O(lines log n) rope lookups per decorated block. Count `'\n'` in the source
  slice instead - only worth it if the profile shows decoration, not sync.
- `DefinitionMap::rebase` is O(definitions) with a conservative closed-interval
  test - correct and cheap. No change.
- `EditorState::rebuild_layout` clones the map twice when the engine reports
  `definitions_changed` (`state.rs:499-501`); harmless, but could take the
  engine's copy. Cosmetic.

## 2. Shell M0 - the smallest runnable Win32 app

### 2.1 Crate shape

```
windows/crates/kern-shell/
  Cargo.toml        # [[bin]] kern-shell; windows-sys target-gated
  src/main.rs       # cfg(windows): real entry; cfg(not(windows)): stub main so host builds pass
  src/app.rs        # platform-neutral App state machine + paint plan; host-tested
  src/win32.rs      # the only Win32 glue: class, wndproc, message loop
  src/gdi.rs        # GdiMetrics + GdiPainter (unsafe, cfg(windows))
```

plus `kern-view/src/input.rs` (pure key -> `Command` mapping, host-tested).

Design rules that make this unit verifiable on a Linux host:

- **`app.rs` is the brain.** `App::on_event(AppEvent) -> Vec<AppEffect>` where
  `AppEvent` is `Key { key, modifiers }`, `Text(String)`, `Wheel(f32)`,
  `Resize { width, height }`, `Focus(bool)`, `DpiChanged(u32)`, and
  `AppEffect` is `Invalidate`, `SetTitle(String)`, `SetCaretVisible(bool)`,
  `Scroll(f32)`, ... `win32.rs` only translates messages and executes effects.
  A synthetic event trace ("type hello", arrows, resize) runs as a host test.
- **`Painter` trait** so painting is testable headless:
  `fn text(&mut self, x: f32, y: f32, text: &str, style: Style)` and
  `fn caret(&mut self, rect: Rect)`. `GdiPainter` on Windows,
  `RecordingPainter` in tests. The paint plan (which runs, at which x, which
  line) is then asserted on Linux.
- **Metrics type alias**: `#[cfg(windows)] type PlatformMetrics = GdiMetrics;`
  `#[cfg(not(windows))] type PlatformMetrics = MockMetrics;` so
  `App { state: EditorState<PlatformMetrics> }` compiles and is testable
  everywhere.
- **`windows-sys 0.101` is already in the local cargo cache** (checked), so
  adding it needs no network. Features: `Win32_Foundation`,
  `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Gdi`,
  `Win32_UI_Input_KeyboardAndMouse`, `Win32_System_LibraryLoader`.

### 2.2 Message map

| Message | Translation | Notes |
|---|---|---|
| `WM_CREATE` | create `HFONT`, title from argv path | open the file here or in `main` |
| `WM_SIZE` | `AppEvent::Resize(LOWORD, HIWORD)` -> `SetWidth` + `SetViewportHeight` | **Recommend** adding one `Command::SetViewport { width, height }` so a resize drag does one sync, not two per pixel |
| `WM_PAINT` | double-buffered GDI: `BeginPaint` -> memory DC -> paint viewport lines + caret -> `BitBlt` -> `EndPaint` | only viewport lines; whole client for M0 |
| `WM_KEYDOWN` | VK -> `Key`; Shift -> `Command::Select`, Ctrl -> shortcuts (A/Z/Y in M0), arrows/Home/End/PageUp/Down/Backspace/Delete/Enter | ignore `VK_PROCESSKEY` (IME); return 0 for handled keys |
| `WM_CHAR` | printable -> `Command::Insert(String)` | filter `wParam < 0x20` and `0x7F`; Enter/Tab/Backspace are keydown-handled so their char events are swallowed |
| `WM_MOUSEWHEEL` | `Command::Scroll(-delta / WHEEL_DELTA * 3 * line_height)` | sign: positive delta scrolls up |
| `WM_DPICHANGED` | recreate `HFONT` at the new DPI, `state.set_metrics(new)`, `SetWidth`, repaint | needs a small `EditorState::set_metrics` (layout dirty); also declare PerMonitorV2 |
| `WM_SETFOCUS` / `WM_KILLFOCUS` | caret visible / `seal_history` | |
| `WM_ERASEBKGND` | return 1 | no flicker with the back buffer |
| `WM_CLOSE` / `WM_DESTROY` | `PostQuitMessage` | no save prompt in M0 |
| `WM_TIMER` | caret blink (optional) | M0 can ship a solid caret |

Entry: `RegisterClassW`, `CreateWindowExW(WS_OVERLAPPEDWINDOW)`, `GetMessageW`
loop, `SetWindowLongPtrW(GWLP_USERDATA, app)`. DPI awareness via
`SetProcessDpiAwarenessContext` (or a manifest) before creating the window.

### 2.3 GDI metrics and painting

- One `HFONT` (Consolas ~11pt scaled by DPI) used for **both**
  `GetTextExtentPoint32W` and `TextOutW`/`ExtTextOutW`. Monospace is the M0
  contract; `TextMetrics::advance(char)` is the measured char width,
  `line_height`/`ascent` come from `TEXTMETRICW`.
- Paint per visible line box (`state.viewport()` gives lines + blocks): iterate
  the block's `DisplayMap` entries intersecting the line's display range;
  `Text` -> draw the display slice at the cumulative x; `Hidden` -> skip;
  `Widget` -> placeholder glyph; styles -> color/weight (marker gray, code
  background, link blue, strong bold). Caret from `state.caret_rect()`.
- No horizontal scrolling in M0: wrap at the client width.
- Keep colors in one small `Theme` struct so the settings unit can own it later.

### 2.4 Input seam (host-tested)

```rust
// kern-view/src/input.rs
pub enum Key { Left, Right, Up, Down, Home, End, PageUp, PageDown,
               Backspace, Delete, Enter, Tab, Escape, Char(char) }
pub struct Modifiers { pub shift: bool, pub ctrl: bool, pub alt: bool }
pub fn commands_for(key: Key, modifiers: Modifiers,
                    state: &EditorState<impl TextMetrics>) -> Vec<Command>;
```

Exhaustive table test on Linux (every key x modifier combination), including
"a plain move with a live selection collapses it" and "Ctrl+A selects all"
(the view already owns these policies; the seam only dispatches). The
VK -> `Key` table stays in `win32.rs` - it is the untestable part.

### 2.5 What the unit can and cannot validate

**Can** (on this host): `cargo check --workspace --all-targets --target
x86_64-pc-windows-gnu`, clippy for that target, the host suite for the input
table, the paint plan and the synthetic app event trace, and `cargo build` of
the workspace on Linux (the stub main).

**Cannot**: real message ordering (WM_CHAR vs WM_KEYDOWN double-apply), IME,
DPI transitions, font metrics/fallback, actual pixels, latency, caret blink,
clipboard, window styles. Say all of it in the report; the design above keeps
`win32.rs` thin precisely because it is the untested surface.

**Gate**: `cargo check --target x86_64-pc-windows-gnu` only. **Reject**
`cargo build --target`: it fails at link (no MinGW linker) and buys nothing.
**Reject** Wine: not installed, and a fake run is not evidence.

### 2.6 Scope of the unit

**In**: open file from argv, paint visible lines + caret, type, arrows,
Home/End/PageUp/PageDown, Backspace/Delete/Enter, wheel, resize, Ctrl+A/Z/Y,
focus/title basics.
**Out (later units)**: save, clipboard, IME, mouse selection, settings,
DirectWrite, tabs/multiple documents.

## 3. DirectWrite adapter

### 3.1 The seam problem

`TextMetrics` is per-char advance + line height. Shaping is per-run: kerning,
ligatures, clusters, per-script fallback. If wrapping sums per-char advances
while painting shapes runs, line breaks and caret x disagree on any
proportional font.

### 3.2 Two designs

- **(a) Cluster-aware `advance(char)`**: 0 for non-cluster-start, cluster width
  at the start. Works only while breaks never split a cluster, and
  fallback-per-char depends on context, so it is fragile. **Reject** as the
  primary design.
- **(b) Extend the metrics seam with a wrap hook**:

  ```rust
  pub trait TextMetrics {
      // ... existing ...
      /// Display-text byte offsets at which lines may break within `width`.
      fn line_breaks(&self, display_text: &str, width: f32) -> Vec<usize> {
          // default: the current greedy accumulation
      }
  }
  ```

  `wrap_display_line` consumes the breaks and maps display -> source through
  the `DisplayMap`; `MockMetrics`/GDI keep the default and stay bit-identical.
  DirectWrite overrides it with `AnalyzeScript` + `GetLineBreak` (or
  `IDWriteTextLayout` line metrics) so the break decisions are the shaper's
  own. **Recommend (b).**

### 3.3 Runs, clusters, fallback

- Build visible runs from display entries - hidden markers never reach
  DirectWrite.
- `IDWriteFontFallback::MapCharacters` per run; one `IDWriteTextFormat` per
  resolved font/script. A line can hold several runs.
- Cluster maps are UTF-16 `textPosition` - exactly the display map's units, so
  they compose directly.
- Caret x: snap to the cluster start inside a multi-unit cluster (a ligature
  has no interior caret x); hit testing picks the nearest cluster boundary.
  Document the rule and test combining marks (base + mark is one cluster; the
  caret must not sit between them).

### 3.4 Golden replay

- Format: JSON per case
  `{ display_text, font, dpi, width, lines: [{ utf16: Range, width }],
     clusters: [{ utf16_start, x }] }`.
- A `golden-recorder` bin (Windows-only) writes them; a Linux replayer drives a
  `GoldenMetrics` that implements `TextMetrics` from the JSON. The test
  asserts the engine's line boxes equal the golden breaks and caret x equals
  the golden cluster x.
- Corpus: a fixture sample + CJK + emoji + combining marks + ligature pairs.
  Bidi/RTL is **Open** - the display map is logical order today.
- **Open**: without a Windows host, only the harness and hand-written mock
  goldens can be built here; real goldens need a Windows machine or Wine.
  Do not fake them.

## 4. App wiring order

Dependency-aware, each step a unit:

1. **Shell M0** (section 2) - a window that paints and accepts input. Prerequisite
   for everything below.
2. **Save + title/dirty + clipboard** (one unit) - Ctrl+S/O with atomic write
   (temp file + rename), encoding policy (UTF-8/BOM/CRLF), debounce, dirty
   marker in the title; Ctrl+C/X/V with `CF_UNICODETEXT` plus a Markdown custom
   format (`CopyFlavor` already exists). File lifecycle is platform-neutral and
   host-testable; the Win32 clipboard glue is thin. This makes the shell
   actually usable.
3. **Mouse selection + scrollbar-ish viewport** (M1) - `WM_LBUTTONDOWN` /
   `WM_MOUSEMOVE` / Shift+click -> `set_caret` / `set_selection`; the view
   already has `Selection`. Cheap, and copy becomes useful.
4. **IME via IMM32** - `WM_IME_STARTCOMPOSITION` / `WM_IME_COMPOSITION`
   (`GCS_COMPSTR`/`GCS_RESULTSTR`) / `WM_IME_ENDCOMPOSITION`, feeding
   `Command::SetComposition` and committing text as `Command::Insert`. The view
   has the composition policy stub already. CJK input is impossible before
   this; validation needs Windows.
5. **Settings** - JSON in `%APPDATA%`: font family/size, theme colors, wrap
   width, tab width; applied through `set_metrics` + `SetWidth`. Low risk,
   port the macOS settings semantics.
6. **TSF** - replaces IMM32 with the real Windows text-input stack
   (`ITextStoreACP` etc.). Large; only worth it with a Windows host.
7. **DirectWrite adapter** (section 3) - the renderer upgrade; needs goldens.
8. **Packaging** - MSIX or portable exe, icon, file association, signing.
   Release-time, last.

**Recommend** 2 immediately after 1 (best ratio, makes the app real), then 3
and 4.

## 5. Next units ranked

Scores 1-5: impact = product/architecture value, effort = cost, risk = chance
of subtle bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Perf Tier 0+1** - in-place slots, suffix patches, `last_edit`-driven middle, incremental stamp | 4 | 2 | 2 | 1.0 | Linux-testable, kern-layout only; produces the profile that decides treap vs viewport |
| 2 | **Shell M0 + input/painter seams** - Win32 window, GDI paint, `input.rs`, `set_metrics` | 5 | 3 | 2 | 1.0 | First runnable app; check-only on this host |
| 3 | **Save + clipboard + dirty title** | 4 | 1 | 1 | 2.0 | Best ratio, but needs the shell; makes it usable |
| 4 | **Settings** - JSON config, font/theme | 2 | 1 | 1 | 1.0 | Cheap, after the shell |
| 5 | **Viewport-limited layout** | 3 | 3 | 3 | 0.5 | Cold open/resize; total_height drift risk |
| 6 | **IME IMM32** | 3 | 3 | 3 | 0.5 | CJK input; Windows-only validation |
| 7 | **DirectWrite adapter** | 3 | 4 | 3 | 0.43 | Needs goldens from a Windows host |
| 8 | **Treap order-statistic engine** | 2 | 4 | 3 | 0.29 | Only after the Tier 0+1 profile says it is needed |

### Recommended next 2

1. **Perf Tier 0+1.** The O(n) remainder is the last measured typing cost in
   the engine, it is entirely Linux-testable, and the same unit produces the
   phase profile that decides whether the treap or viewport-limited layout is
   ever worth building. It also closes the 17 ms attribution gap in 1.1
   (profile first, then cut).
2. **Shell M0 + the input/painter seams.** The product milestone: with the
   view at 111 commands/s, the missing piece is a window. Keeping `app.rs`
   platform-neutral and the Win32 glue thin is what makes it reviewable on a
   host that cannot run it.

Runner-up: **Save + clipboard** right after the shell - the best ratio and the
first thing a person notices missing.
