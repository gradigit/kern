# KU-win-020 refinement ideas - after file fidelity M2

Advisory brainstorm for the unit after the one that made the Windows shell
encoding-faithful. Nothing here is committed scope. Tags: **Recommend** (do
this), **Option** (viable, decide later), **Reject** (do not do this), **Open**
(needs evidence or a product decision).

What landed in KU-win-020: `kern-shell/src/encoding.rs` (UTF-8, UTF-8 BOM,
UTF-16 LE/BE, Latin-1 fallback; LF/CRLF/CR), `Effect::Save` carrying the
encoded bytes, `App` remembering `FileMeta`, open normalizing to LF, save
restoring the file's convention, atomic byte writes, and a 22-test codec suite.

Still true after it:

- The Win32 host has **never run on a real Windows box**. CI builds and tests
  but never launches; `windows/scripts/smoke-windows.ps1` has a launch half
  nobody has executed.
- No find bar, IME, DPI-change handling, DirectWrite/D2D, menu, external-change
  watching or autosave.
- No "Open with encoding" UI, no Save As encoding choice, no status bar to show
  what was detected.
- Binary files still open as text (invalid UTF-8 always falls back), and
  BOM-less UTF-16 still opens as UTF-8 text with NULs (documented).
- `decode` repairs malformed input silently, and the repaired text becomes the
  save point.

---

## 0. What must not regress

1. **Round trip.** For every encoding x line ending pair,
   `decode(encode(text, meta)).0 == normalize_line_endings(text)`; and
   `encode(decode(bytes)) == bytes` whenever the file's endings are uniform and
   the encoding can represent every character. The 22 tests are the floor, not
   the ceiling.
2. **Only the two documented normalizations may change a file silently:**
   mixed line endings collapse to the dominant style, and Latin-1 upgrades to
   UTF-8 when the text no longer fits. Any *new* silent change (a repaired
   file rewritten, a BOM added/dropped, an upgrade with stale meta) is exactly
   the bug class this unit exists to prevent.
3. **The dirty flag stays `text != saved_text`.** Encoding, line endings, path
   and repair notes are metadata; they never make a document dirty by
   themselves.
4. **`Effect::Save` carries bytes.** `win32.rs` writes them and never re-reads
   or re-encodes the document; the host does not know what a BOM is.
5. **`App` decides, Win32 translates.** Fallback choice, upgrade policy, forced
   encodings and warnings are App/codec decisions, tested headlessly.
6. **The codec stays pure** (no IO inside `encoding.rs`) so it can be fuzzed on
   any host; `kern-view` stays `#![forbid(unsafe_code)]`.
7. **Both targets stay green:** `cargo check --workspace --target
   x86_64-pc-windows-gnu` and clippy `-D warnings` for host and GNU.

---

## 1. Encoding follow-ups (the direct continuation)

| Item | Impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Decode report + no silent repair rewrite (1.1) | High | S | Low | - | **Recommend now** |
| Windows-1252 fallback (1.2) | Med-High | S | Low | - | **Recommend now** |
| Meta refresh after a save-time upgrade (1.3) | Med | S | Low | - | **Recommend now** |
| Binary / UTF-32 guards at open (1.4) | Med | S | Low | - | **Recommend now** |
| Open/Save with encoding App API (1.5) | Med | M | Low | 1.2 | **App API now, UI with the menu** |
| Mixed-ending flag (1.7) | Low | S | Low | - | **Ride along** |
| Seeded round-trip fuzz + decode totality (1.7) | Med | S | Low | - | **Ride along** |
| BOM-less UTF-16 hint (1.7) | Low | S | Med | 1.4, 1.5 | **Option** |
| Status bar encoding label (1.7) | Low | S | Low | a chrome unit | **Option** |

### 1.1 A repaired decode must not rewrite the file on an unedited save

Current behavior: `App::open_path` decodes, and `open_decoded` sets
`saved_text` to the **repaired** text. Bytes `FF FE 41 00 00` (UTF-16 LE BOM,
odd trailing byte) open as `"A"`, the document is clean, and a bare Ctrl+S
emits `Effect::Save` with `FF FE 41 00`: a byte the user never saw is gone.
The same happens to a lone surrogate (becomes U+FFFD) and to invalid UTF-8
after a UTF-8 BOM. The report calls it "repaired silently"; the save makes it
real.

**Recommend:** make the repair visible and never write it back unasked.

```rust
// encoding.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecodeNotes {
    /// The bytes were not well-formed in the detected encoding.
    pub repaired: bool,
    /// U+FFFD units written for lone surrogates / invalid UTF-8.
    pub replacements: usize,
    /// A trailing half UTF-16 unit that was dropped.
    pub dropped_bytes: usize,
    /// Interior line endings differed from the dominant style.
    pub mixed_endings: bool,
}

pub fn decode_with_notes(bytes: &[u8]) -> (String, FileMeta, DecodeNotes);
pub fn decode(bytes: &[u8]) -> (String, FileMeta); // keeps today's callers
```

`App` keeps the original bytes for the session (`original: Option<Vec<u8>>`,
`Some` exactly when `notes.repaired`), and `begin_save` writes them back while
the document is unedited:

```rust
let contents = match (&self.original, self.dirty) {
    (Some(bytes), false) => bytes.clone(), // untouched: write what we read
    _ => encode(&self.text(), &self.file_meta),
};
```

Undo back to the save point is unedited again, so it also writes the original
bytes - key on `!dirty`, not on "has been edited". After a successful save the
file on disk is well-formed, so `original` is cleared. On open, emit a new
`Effect::ShowWarning(String)` once (the host uses `MB_ICONWARNING | MB_OK`):

> This file was not valid UTF-16 and opened with 3 repairs. Editing and saving
> will write the repaired text.

**Tests:** odd-length UTF-16 + Ctrl+S -> the exact original bytes; type a char
+ Ctrl+S -> well-formed UTF-16 with the edit; lone surrogate; UTF-8 BOM +
invalid UTF-8; edit, undo, Ctrl+S -> original bytes; the warning is emitted
once, not on every save; Save As of an unedited repaired file copies the
original bytes.

**Reject** marking the document dirty at open: it would prompt "discard
changes?" on close for a file the user never touched. The passthrough is the
"do no harm" rule.

### 1.2 Windows-1252 is the honest fallback on Windows

The no-BOM fallback is Latin-1, one char per byte. On Windows the common legacy
encoding is Windows-1252, which differs exactly in `0x80..=0x9F`:

| Bytes | Latin-1 shows | Windows-1252 means |
|---|---|---|
| `93 94` (Word quotes) | U+0093 U+0094 (C1 controls, no printable glyph) | " " |
| `92` | U+0092 | ' |
| `85` | U+0095 | ... |
| `80` | U+0080 | EUR |
| `96 97` | U+0096 U+0097 | - -- |

The file still round-trips today (encode maps U+0092 back to `0x92`), so this
is a **display** bug, not corruption - but it is the common case for old
Windows files and a status label saying "Latin-1" would be a lie.

**Recommend:** add `Encoding::Windows1252` (label "Windows-1252") as the
fallback, implemented as Latin-1 plus the 27-entry remap of `0x80..=0x9F`; the
five undefined bytes (`81 8D 8F 90 9D`) stay C1 controls so the mapping remains
a bijection over all 256 bytes and every file still round-trips. Encode
inverts it. Keep `Latin1` for a forced open ("Open with encoding...").

- No heuristic is needed: both encodings accept every byte and the choice is
  display-only. `caf\xE9` is "café" either way.
- Do not try to guess Latin-1 by "C1 controls present" - a mis-decoded CP1252
  file is exactly what produces them; the heuristic is circular.

**Tests:** every byte in `0x80..=0x9F` round-trips; the five undefined bytes
round-trip; a smart-quote sample decodes to the punctuation; the label; the
forced Latin-1 path once 1.5 exists.

**Reject** `encoding_rs` until the picker needs real code pages (Shift-JIS,
GBK, ...). A 32-entry table has no dependency and covers the Windows case.

### 1.3 A save-time upgrade must update the recorded meta

`encode` silently writes UTF-8 when the text no longer fits Latin-1, but
`file_meta` keeps saying Latin-1. Consequences: delete the emoji, save again ->
Latin-1 again (the file flip-flops); a status bar lies; any consumer of
`file_meta()` sees stale data.

**Recommend:** let encode report the encoding it actually used and apply it on
confirmation (not on request - the write can fail):

```rust
pub struct EncodeOutcome { pub bytes: Vec<u8>, pub encoding: Encoding }
pub fn encode_with_meta(text: &str, meta: &FileMeta) -> EncodeOutcome;
pub fn encode(text: &str, meta: &FileMeta) -> Vec<u8>; // wrapper
```

`PendingSave` carries the effective encoding; `Event::Saved` sets
`self.file_meta.encoding` before a queued `next_path` save starts. Surface it in
the future status bar ("Saved as UTF-8"), never as a modal.

**Tests:** Latin-1 file + emoji + save -> the next save is UTF-8 even after the
emoji is deleted; a failed save does not change the meta; a Save As queued
during the write uses the upgraded encoding; `can_represent` (today only used
by tests) is the pre-save check for a warning.

### 1.4 Binary and UTF-32 guards at open

Every byte sequence opens today. Two consequences:

- A binary file (NULs, invalid UTF-8) opens as Latin-1 garbage, and a save
  rewrites its line endings and can corrupt it.
- UTF-32 LE starts `FF FE 00 00`, so it is read as UTF-16 LE: a leading U+0000
  and interleaved NULs, then saved back as UTF-16 - silent corruption of a
  file we never understood.

**Recommend:** keep `decode` total and put the refusal in `App::open_path`,
before decoding:

```rust
fn unsupported(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00])
        || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF])
    {
        return Some("UTF-32 is not supported");
    }
    // NUL bytes are not text in any encoding we detect; a UTF-16 file was
    // already decided by its BOM. BOM-less UTF-16 is the known false positive.
    if !has_bom(bytes) && bytes[..bytes.len().min(8192)].contains(&0) {
        return Some("This looks like a binary file");
    }
    None
}
```

Return `ErrorKind::InvalidData`; the existing error box reports it and the
current document stays untouched (open failures are already safe). A later
"Open anyway" can be an `Event::OpenBinary` - do not add it now.

**Tests:** PE-like bytes (`MZ` + NULs) -> error, document unchanged; UTF-32
LE and BE BOMs -> an error naming UTF-32, not UTF-16; UTF-16 text with NULs
still opens; a UTF-8 file containing one U+0000 is refused (documented
trade-off); an empty file opens.

### 1.5 "Open with encoding" is an App API before it is UI

The user-facing picker needs a menu (or a custom dialog), but the policy can
land headlessly now:

```rust
pub enum Event {
    ...
    ReopenWithEncoding(Encoding),
    ReopenDiscarding(Encoding),
    SaveWithEncoding(Encoding),
}
pub enum Discard { Open(PathBuf), Reopen(Encoding) }
```

- `ReopenWithEncoding`: if there is no path, `ShowError`; if dirty,
  `ConfirmDiscard(Discard::Reopen(e))`; otherwise re-read the file and decode
  it as `e`.
- `decode_as(bytes, encoding) -> (String, FileMeta)`: no sniffing; strip a BOM
  only when it belongs to the forced encoding, otherwise decode everything
  (the picker is a power tool; document it). Line-ending detection still runs
  on the decoded text.
- `SaveWithEncoding`: set `file_meta.encoding` for the next save; warn when
  `!can_represent(text)` (it would upgrade again, 1.3).
- Optional host shortcut now: a `--encoding utf-16le` command-line flag, two
  lines in `run()`, useful for debugging without any UI.

**Tests:** open CP1252 bytes forced as Latin-1, save, compare bytes; force a
mismatched BOM; dirty guard; Save As keeps the forced meta; forcing UTF-16 on
UTF-8 text is garbage but documented and round-trips what it read.

### 1.6 External changes should ride on the codec when they land

The KU-win-019 ideas (4.2) still hold: a directory watcher posts a message,
the wndproc re-reads and dispatches `Event::DiskChanged`, and `App` decides
(clean -> reload, dirty -> confirm, deleted -> mark missing). What the codec
adds:

- On reload, `decode` the new bytes and **adopt the new `FileMeta`**: the
  external writer may have changed encoding or line endings (git autocrlf,
  another editor's save).
- The pre-save conflict check should compare the **decoded text** with
  `saved_text`, not raw bytes: an encoding-only or EOL-only rewrite by another
  tool is not a user-visible conflict, and a byte compare would prompt for it.
- Suppress our own save's watcher event by content, not by timestamp.
- A deleted file: mark missing; Save recreates it (`write_atomic` handles a
  missing target); Save As offered.
- Read-only target: `ReplaceFileW` fails. Catch `PermissionDenied` in the
  `SaveFailed` path and offer Save As after a confirm - this needs a `kind`
  (or the path) on the failure event, or a host pre-check.
- Long paths: Rust's std uses verbatim paths on Windows, but the process must
  be `longPathAware` (manifest, 4.1) for the dialog and the OS to cooperate.

### 1.7 Smaller ride-alongs

- **Mixed endings flag:** put `mixed_endings` in `DecodeNotes`; a status label
  reads `CRLF (mixed)`. A "Convert Line Endings" command is a later menu item.
  Per-line preservation stays **Reject**.
- **Fuzz:** `kern-core::rng::SplitMix64` already exists (used by the shell's
  randomized replay). Add seeded tests: `decode` never panics for arbitrary
  bytes (totality); for random text x meta,
  `decode(encode(t, m)) == (normalize_line_endings(t), m)` when the text is
  representable; and byte-identical round trip when endings are uniform. This
  is the cheap oracle the hand-written matrix cannot be exhaustive about.
- **BOM-less UTF-16 hint:** never guess, but the binary error (1.4) can say
  "or a BOM-less UTF-16 file - use Open with encoding" once 1.5 exists.
- **`can_represent`:** currently only exercised by tests; use it as the
  pre-save warning that the encoding will change (1.3).
- **Status bar:** when bottom chrome exists, show `UTF-16 LE - CRLF - Ln 1,
  Col 1`. `file_meta()` is already exposed; add a line/column accessor. Do not
  stuff it into the window title.
- **Keep the codec in `kern-shell`** until a second platform needs it; then
  move it to a shared crate instead of copying it.

---

## 2. Find bar next

The KU-win-019 ideas (1.1) are still the design. What I would add or decide
now:

### 2.1 Matching in `kern-view`

```rust
// kern-view/src/find.rs
pub struct FindOptions { pub case_sensitive: bool }
pub fn smart_case(query: &str) -> FindOptions; // sensitive iff any uppercase
pub struct FindMatches { pub ranges: Vec<Range<usize>>, pub truncated: bool }
pub fn find_matches(text: &str, query: &str, options: FindOptions, limit: usize)
    -> FindMatches;
```

- **Byte offsets.** Selections are source byte offsets; `match_indices` gives
  byte offsets. Never convert to char offsets.
- **Case-insensitive must keep offsets exact.** Fold char by char to a single
  char, keep the origin byte index per folded char, and map a match start/end
  back through it (end = origin of the char after the match, or text length).
  ASCII fast path: if the query is ASCII, compare windows with
  `eq_ignore_ascii_case` and use `memchr` on the first byte - no allocation.
- **Cap the list.** `"e"` in the 3.8 MB fixture is hundreds of thousands of
  matches; a Vec that size on every keystroke is a latency cliff. Cap at ~10k,
  set `truncated`, wrap within the cap, and say "10k+ matches" if a status
  line exists.
- **Source vs display.** Source text (`state.text()`) is simpler; a match
  inside a hidden marker selects invisible text - document it. Display-text
  search per block is cheaper than it was (maps are cached in the layout) but
  needs a display->source mapping per match. **Recommend** source for the
  first unit.

### 2.2 Policy in `App`

```rust
pub enum Event { ..., FindRequested, FindQuery(String), FindNext, FindPrevious, FindClose }
pub enum Effect { ..., FindBar(bool) }
struct FindState { query: String, matches: FindMatches, current: Option<usize> }
```

- Query change: recompute; select the first match **at or after the caret**
  (not match 0), wrapping; an empty query clears.
- Next/Previous wrap; each selects and reveals (`set_selection` already
  scrolls).
- Edit while open: recompute in `note_outcome` when the document changed, and
  keep the current match by "contains the caret, else first at/after, else
  last".
- Close: keep the current match selected and clear the hits. Never restore an
  old selection.
- Ctrl+F while open: focus the box and select its text (host behavior).

### 2.3 Paint

```rust
pub struct HitSpan { pub x: f32, pub width: f32, pub current: bool }
pub struct LinePaint { ..., pub hits: Vec<HitSpan> }
```

- Refactor `EditorState::selection_lines` into a shared
  `range_lines(range, lines) -> Vec<LineSelection>` and have selection and
  find both call it. The existing selection tests are the refactor's oracle.
- Draw order in the GDI painter: background -> hits -> selection -> text ->
  caret; the current hit gets a stronger color or an outline.
- A match across a soft wrap paints one span per line (the shared helper
  handles it); a match inside a hidden run paints nothing, which is fine
  because selecting it reveals the markers.

### 2.4 Host strip

- A child `EDIT` at the top of the client area (28-32 px at 96 DPI, scaled),
  created on `FindBar(true)`, hidden on false; `EN_CHANGE` -> `FindQuery`.
- Subclass the edit (or run `IsDialogMessage` in the loop) for Enter /
  Shift+Enter / Esc / Ctrl+F / Tab. While it has focus the main window gets no
  keys - this is the actual work, not the matching.
- Showing the strip **shrinks the editor viewport**: dispatch
  `Event::Resize { width, height: client_height - strip }` on show and the full
  height on hide; the scrollbar page follows.
- Focus the box on open, return focus to the editor on close. The box handles
  its own clipboard; do not route it through the app.

### 2.5 Tests and score

Headless: match lists and offsets, smart case, Unicode folding, the cap,
next/prev wrap, query starts at the caret, edit recompute, close keeps the
selection, a match across a soft wrap, empty query, no matches is a no-op.
Host focus routing is validated by the bring-up.

Impact 4 (5 once the editing surface is trusted), effort 3, risk 2.

---

## 3. IME, DPI, then the renderer

The KU-win-019 ideas (2.1, 2.2, 3.1) still stand; KU-win-020 changes none of
them. What to keep in mind:

### 3.1 IME (IMM32)

- Step 0 is still the bug: `Command::SetComposition` sets no repaint flag. Add
  `composition_changed` to `EditOutcome` and test it (set -> flag; edit clears
  + flag; the save point and dirty flag are untouched).
- Composition text is UTF-16, like the display map. Read it with
  `ImmGetCompositionStringW` (UTF-16 units), not through `WM_CHAR`; the host's
  existing surrogate assembly is for committed `WM_CHAR` text only.
- Paint: `LinePaint.composition` spans with the provisional text and an
  underline, caret after it; estimated width from `TextMetrics::advance`.
- Commit once: `GCS_RESULTSTR` -> `Event::Text` -> `Insert` clears the
  composition; guard `WM_CHAR`/`WM_IME_CHAR` while composing (which one fires
  is **Open** until a real IME is in front of it).
- Position the composition window at the caret minus scroll; reposition on
  scroll/resize/typing; `ISC_SHOWUICOMPOSITIONWINDOW` off once inline painting
  exists, candidate list stays.
- Steps 0-2 are headless-testable; IMM32 is Windows-only. TSF stays
  **Reject** for now.

### 3.2 DPI

- The seam, innermost first: `LayoutEngine::set_metrics` (invalidate slots) ->
  `EditorState::set_metrics` (keep caret/selection/scroll, settle, clamp) ->
  `App::set_metrics`. A full remeasure of the 3.8 MB fixture (~230 ms) is fine
  for a rare monitor change.
- Host: `WM_DPICHANGED` -> `SetWindowPos` to the suggested rect -> recreate
  `GdiFont` -> `set_metrics` -> invalidate; scale `WM_GETMINMAXINFO`; scale the
  find strip and any chrome; manifest PerMonitorV2 (4.1) so it applies before
  the first window.
- Headless test with a taller `MockMetrics`: text unchanged, caret keeps its
  source offset, selection survives, scroll re-clamps, paint heights change.

### 3.3 Renderer

- R1 first: the baseline rule (`text_y = line.y + line.baseline -
  metrics.ascent()`; `GdiPainter` today draws at `line.y`, correct only while
  line height == ascent + descent), an advance cache for non-ASCII, a cached
  back buffer instead of a bitmap per paint, and chrome (quote bars, bullets,
  code backgrounds) as plan data.
- Then shaping: a defaulted `TextMetrics::clusters` that reproduces today
  exactly; caret stops as grapheme boundaries regardless of shaping; font
  fallback and itemization happen in the shaping layer that builds the plan,
  never in the painter.
- The D2D/DXGI swap chain is last; do not build it before a Windows box judges
  the GDI output.

---

## 4. Packaging, benchmarks and the Windows smoke

### 4.1 Packaging

- `windows/crates/kern-shell/build.rs` embedding `kern.rc`: icon,
  `VERSIONINFO` from `CARGO_PKG_VERSION`, and `kern.manifest`.
- Manifest: `PerMonitorV2` dpiAwareness, `longPathAware`, Win10/11
  `supportedOS` GUIDs, and common-controls v6 if a later control needs it (a
  plain `EDIT` does not).
- No icon asset exists in the repo - export a `.ico` (16/32/48/256) from the
  macOS artwork. `WNDCLASSW.hIcon` is null today.
- **Build-script caveat:** this Linux box has no `windres`, so
  `cargo check --target x86_64-pc-windows-gnu` would fail if build.rs embeds
  resources for the GNU target. Embed only when `CARGO_CFG_TARGET_ENV ==
  "msvc"` (CI's release build on windows-latest is MSVC), or install mingw
  binutils; keep the GNU check resource-free.
- Release: portable zip (`Kern.exe` + README + LICENSE) with SHA-256 first;
  WinGet manifest after the first release; Inno Setup when associations/start
  menu matter; MSIX only when auto-update is real. Unsigned until there is a
  certificate - say "SmartScreen will warn" in the release notes.
- CI: upload the release exe/zip as an artifact; the workflow only builds
  today.

### 4.2 Benchmark harness

- `kern-bench` is one harness over the portable core (`--json`,
  `--save-baseline`, `--baseline`, variance gate), not subcommands; the shell
  has no benchmark of its own.
- Add `KERN_LATENCY_LOG=<path>` to the host: timestamp on input dispatch ->
  `EndPaint`, one CSV row (`input_to_paint_us, paint_us, lines, bytes`), off by
  default. That is the only user-visible number.
- `windows/scripts/bench-windows.ps1`: release build; `kern-bench --json
  --save-baseline`; `kern-bench --baseline` for the gate; record environment
  (OS build, CPU, RAM, DPI, power plan, VM/battery, session type); write
  `windows/benchmarks/<timestamp>-<host>/{MANIFEST.md, environment.json,
  core.json, console.log}`.
- Claim rules: never compare across machines/sessions/DPI; pin commit +
  fixture hash + release profile; p50/p95/p99 with N >= 50 for published
  numbers; no CI perf gating on shared runners; label RDP/VM/battery.
- `windows/README.md` does not exist: write it with the roster, the claim
  rules and the manual matrix.

### 4.3 Bring-up smoke

- Still never run. `smoke-windows.ps1` has a launch half but CI never runs it.
- First run: wait for `MainWindowHandle != 0` instead of a blind 3 s sleep and
  assert `MainWindowTitle` is `stress-test.md - Kern`; then close and expect
  exit 0.
- `-UiSmoke` (interactive, opt-in): copy the fixture to a temp file, launch,
  `AppActivate`, SendKeys `hello`, Shift+Left, Ctrl+C, assert `Get-Clipboard`,
  Ctrl+S, wait for the file, assert content and the clean title; save and
  restore the user's clipboard. Best effort, never CI.
- `-Matrix`: print the manual checklist (IME JP/CN/KR, DPI drag between
  monitors, click/drag/double/triple/4th, scrollbar, clipboard from Notepad
  with CRLF, paste into Word, dialog cancel, close prompt save/discard/cancel,
  external change, resize during drag) plus the new encoding rows: open a
  UTF-16 LE, a UTF-16 BE, a UTF-8 BOM and a CP1252 file, edit, save, reopen and
  compare.
- Keep `-SkipLaunch` for CI; add `-KeepArtifacts` for logs.

---

## 5. Next units ranked

Scores 1-5: impact = product value, effort = cost (5 = most), risk = chance of
subtle bugs or rework. Ratio = impact / (effort + risk). Ties by impact.

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Windows bring-up + smoke/UI smoke + manual matrix** | 5 | 1 | 1 | 2.50 | Still unexecuted; one session finds the real host bugs; needs a box |
| 2 | **Encoding follow-up bundle** (1.1-1.4, 1.7) | 4 | 2 | 1 | 1.33 | Fully headless; closes the silent-repair rewrite and the CP1252 display |
| 3 | **Packaging basics** - manifest, icon, version, zip + sums | 3 | 2 | 1 | 1.00 | Tiny; unlocks PerMonitorV2 and longPathAware |
| 4 | **DPI metrics seam** | 3 | 2 | 1 | 1.00 | Small cross-crate change; needs a second monitor to validate |
| 5 | **Find bar** | 4 | 3 | 2 | 0.80 | Next editor capability; host focus routing is the risk |
| 6 | **Renderer R1** - baseline, advance cache, back buffer, chrome | 4 | 3 | 2 | 0.80 | Needs a Windows screen to judge |
| 7 | **External change watch + conflict policy** | 3 | 2 | 2 | 0.75 | Now unblocked by the codec |
| 8 | **Background save + autosave/recovery** | 3 | 2 | 2 | 0.75 | One persistence scheduler unit |
| 9 | **Open with encoding UI** (menu + picker) | 2 | 2 | 1 | 0.67 | App API in #2; UI waits for the menu |
| 10 | **Multi-cursor** | 4 | 5 | 4 | 0.44 | A real `Selections` refactor |
| 11 | **IME IMM32** | 3 | 4 | 4 | 0.38 | Essential for CJK; needs a host with an IME |
| 12 | **Caret blink** | 1 | 1 | 1 | 0.33 | Ride along anywhere |

### Recommended next 2

1. **Windows bring-up** - unchanged from KU-win-019 and still the highest
   ratio. Nothing host-side has ever run, and every later host unit gets
   cheaper once one session has walked the matrix. If no Windows box is
   available, skip to #2 and say so.
2. **Encoding follow-up bundle** - the headless continuation of this unit. The
   silent-repair rewrite (1.1) is the one remaining data-loss path, CP1252
   (1.2) is the common Windows file, and the meta refresh (1.3) makes the
   encoding honest. One to two days, no Windows needed, and it keeps the
   codec's context in one place.

**Find bar is the next feature unit after those** - start it once the bring-up
has run so its child-edit focus routing is validated the first time rather
than type-checked for a third time.

---

## 6. Open questions

1. Windows-1252 as the default fallback now, or keep Latin-1 until the picker
   exists? (I recommend CP1252 now.)
2. Repaired files: original-bytes passthrough on an unedited save (my
   recommendation), mark dirty at open, or repair silently as today?
3. Binary files: refuse (recommend), prompt, or keep opening as text?
4. Save As: keep the source encoding (current) or default a new path to
   UTF-8/LF? (Keep, plus a picker later.)
5. Should a Latin-1 -> UTF-8 upgrade be visible (status bar) or silent?
   (Visible, not modal.)
6. Mixed line endings: normalize silently (current), warn, or add a convert
   command? (Normalize + label when a status bar exists.)
7. Find: source text or display text for the first unit? (Source.)
8. Find: cap the match list at ~10k, or search lazily from the caret?
