# KU-win-018 refinement ideas - after file lifecycle M1: what a Windows editor needs next

Advisory brainstorm. Nothing here is committed scope. Tags mean **Recommend**
(do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

What landed in KU-win-018: save-point dirty tracking, Open/Save As dialog round
trips, the save/discard/cancel close prompt, `write_atomic` (temp + fsync +
rename), `GetOpenFileNameW`/`GetSaveFileNameW` host wiring, the PowerShell smoke
script and the `windows.yml` CI job. Still true: the Win32 host is type-checked
on Linux only and has **never run on Windows**; there is no mouse, clipboard,
selection paint, menu, icon, manifest, encoding detection or file watching.

This document covers the six threads asked for: the rest of the file lifecycle,
shell editing M1, IME/DPI/renderer, the Windows benchmark harness, packaging,
and the ranked next units.

---

## 0. What must not regress

1. **`App` stays the brain.** Every new policy (mouse, clipboard, conflict,
   autosave, DPI) enters as an `Event` and leaves as an `Effect`; `win32.rs`
   only translates messages. If a decision can be tested on Linux, it does not
   belong in the wndproc.
2. **The save point is the dirty definition.** Never go back to an optimistic
   flag cleared when a save is *requested*. New file features (encoding,
   watching, autosave) must keep `dirty == document_text != saved_text` true.
3. **Atomic writes stay atomic.** Any change to `file.rs` keeps "the original
   is intact until the rename" as the invariant, and keeps the failed-rename
   temp file for inspection.
4. **`kern-view` stays `#![forbid(unsafe_code)]`**; all shell `unsafe` stays in
   the Win32/GDI modules.
5. **The `PaintPlan` stays the single frame description.** Selection,
   composition underline, find hits and chrome are plan data, not painter
   guesses; a backend that needs data the plan lacks is a plan bug.
6. **`shell_shortcut` + `keymap` are still the only shortcut tables.** No
   second VK switch in the host beyond VK -> `Key`.
7. **Randomized replay stays the shell oracle.** Every new event kind (mouse,
   clipboard, file conflict, timer) joins the seeded soup with a model
   invariant.
8. **No host borrow across a message-pumping call** (dialogs, message boxes,
   and now the clipboard, which can block).
9. **`cargo check --workspace --target x86_64-pc-windows-gnu` and clippy
   `-D warnings` stay green for both targets.**

---

## 1. File lifecycle: what M1 still misses

The M1 lifecycle is correct on the happy path. The remaining gaps, in the
order I would take them:

| Gap | User impact | Effort | Risk | Depends on | Call |
|---|---|---|---|---|---|
| Encoding/newline codec (BOM, UTF-16, ANSI, CRLF) | High - Windows files are often not UTF-8 | M | Med | byte writes | **Do next** |
| External change watch + conflict prompt | High trust - two editors, one file | M | Med | codec (re-read) | **Recommend** |
| Attribute/ACL-preserving replace, long paths | Med - read-only and network files | S | Low | - | **Cheap fix** |
| Menu bar + recent files + jump list | Med - discoverability | S-M | Low | settings store | **Recommend** |
| Drag-and-drop | Med - expected in 2026 | S | Low | - | **Cheap ride-along** |
| Background save + save generations | Low now, high at 50 MB | M | Med | - | **Option** |
| Autosave / crash recovery | Med - the app is still crash-prone | M | Med | background save | **Option** |
| Reopen/revert, read-only prompt, save-a-copy | Low-Med | S | Low | conflict policy | **Option** |

### 1.1 Codec fidelity: the remaining half of "file lifecycle"

Current behavior, all in `App::open_path` (`app.rs:189`) and
`write_atomic(&str)` (`file.rs:22`):

- `std::fs::read_to_string` **rejects non-UTF-8**: UTF-16 (Notepad's "Unicode",
  PowerShell 5 `Set-Content`, many corporate tools) and Windows-1252 files
  cannot be opened at all.
- A **UTF-8 BOM is not stripped**: it becomes U+FEFF, the first character of the
  document. It is invisible, counts in offsets, can be deleted with Backspace,
  and round-trips only by accident.
- **CRLF survives in the rope**, but Enter inserts a bare `\n`: after one edit a
  CRLF document is mixed, and the mix is written back. Lone `\r` (old Mac) is
  not a line break to the block index at all.
- Saves are `&str`; nothing can write UTF-16 or a BOM back.

**Recommend** a `codec` module in `kern-shell/src/file.rs`:

```rust
pub struct FileCodec {
    pub encoding: Encoding,   // Utf8, Utf8Bom, Utf16Le, Utf16Be, (Ansi(codepage) later)
    pub newline: Newline,      // Lf, CrLf, Cr, Mixed
}
pub struct DecodedDocument { pub text: String, pub codec: FileCodec }
pub fn decode(bytes: &[u8]) -> Result<DecodedDocument, DecodeError>;
pub fn encode(text: &str, codec: &FileCodec) -> Vec<u8>;
pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()>;
```

Decisions to make explicit:

- **Detection order:** BOM (UTF-8 `EF BB BF`, UTF-16 LE `FF FE`, UTF-16 BE
  `FE FF`) -> strict UTF-8 -> fail with a clear message. UTF-32 BOMs are
  recognized only to say "not supported" instead of decoding garbage.
- **Normalize on open, restore on save.** Newlines become `\n` internally
  (the rope and block index are `\n`-based), the original style is remembered,
  and save re-expands to the remembered convention. This is the macOS-port
  semantics and it makes the save point stable across reopen.
  The alternative (keep bytes verbatim, make Enter insert CRLF) preserves a
  mixed file byte-for-byte but keeps `\r` in every offset path - **Option**,
  not recommended.
- **Mixed endings:** remember the dominant style and normalize to it on save;
  show `CRLF (mixed)` in the status bar. Per-line preservation is not worth it.
- **BOM:** strip on open, remember, re-add on save.
- **UTF-16:** decode to UTF-8; lone surrogates are a decode error (refuse
  rather than silently corrupt on save). Re-encode on save.
- **ANSI (no BOM, invalid UTF-8):** M1 says "not UTF-8, cannot open" with the
  path and the byte offset of the first bad byte. A later unit adds an
  "Open as..." prompt (UTF-16 LE/BE, Windows-1252, Shift-JIS) backed by
  `encoding_rs` so it stays testable on Linux. **Option**, do not smuggle it
  in.
- **NUL bytes / binary:** refuse with a message.

**Where encoding lives.** The `App` owns the codec, because it owns the
document. Change the save effect to carry the exact bytes:

```rust
Effect::Save { path: PathBuf, contents: Vec<u8> },
```

The host then writes bytes with `write_atomic_bytes` and does not know what a
BOM is. This also makes the codec fully assertable headlessly: a test opens a
CRLF+BOM file, edits, saves, and compares the emitted bytes with the original
convention. The memory cost is one encoded copy, which the write already
materializes.

**Headless test corpus (all on Linux):**
- BOM matrix: no BOM / UTF-8 BOM / UTF-16 LE / UTF-16 BE x empty, ASCII, CJK,
  emoji (surrogate pair), text with a BOM-like char inside.
- Newline matrix: LF, CRLF, CR-only, mixed; open -> edit -> save keeps the
  remembered convention; Enter on CRLF yields `\r\n` after save.
- Round trip: `decode(encode(decode(bytes)))` is a fixed point for valid files.
- Invalid: truncated UTF-8 sequence, lone surrogate in UTF-16, binary NULs,
  a UTF-32 BOM - each a distinct error, none a panic.
- The dirty flag after open is false, and after an edit + undo back to the
  normalized text it is false again (the codec does not disturb the save point).

**Manual matrix on Windows:** open a Notepad "Unicode" (UTF-16 LE) file, a
CRLF file, a UTF-8 BOM file, a Windows-1252 file (expect the error), save each
and reopen in Notepad - the characters and the endings must be unchanged.

### 1.2 Atomic write, second pass

`write_atomic` is correct but loses target metadata: the renamed temp carries
its own (inherited) ACL and attributes, so a save replaces the original's
permissions, hidden/read-only flags, alternate data streams and compression
state with fresh defaults. On Windows, `ReplaceFileW` exists exactly for this
(keeps the target's identity when the target exists), with rename as the
fallback when it does not.

- **Recommend:** on Windows try `ReplaceFileW(target, temp, backup=null,
  REPLACEFILE_IGNORE_MERGE_ERRORS)` when the target exists, fall back to
  `rename` otherwise; on Unix set the temp file's mode from the target's
  metadata before the rename. Tests on Linux can only cover the Unix half; the
  Windows half joins the manual matrix.
- **Read-only target:** rename fails today with a generic error. Detect
  `FILE_ATTRIBUTE_READONLY` (or `PermissionDenied`) and emit a message that
  offers Save As instead of a dead end. **Recommend** with the codec unit.
- **Long paths:** the dialogs already have 32k buffers, but the `std::fs` calls
  hit `MAX_PATH` unless the process is long-path-aware. Add the app manifest
  (`longPathAware`, section 6.3) and use verbatim `\\?\` paths for fs calls
  when the path exceeds ~240 units. **Recommend** with the manifest, not as its
  own unit.
- **Failed rename over an open file:** already documented; the error path is
  fine. A "retry after the other app closes it" prompt is **Option**, not M1.

### 1.3 External changes: watching and conflict policy

Nothing watches the file today. Two editors (or a git checkout, or a sync
client) silently fight over the same path: the next save destroys the other
side's work.

**Host half (Windows only, thin):** a watcher thread on the file's directory
with `ReadDirectoryChangesW` (`FILE_NOTIFY_CHANGE_LAST_WRITE | _SIZE | _FILE_NAME`),
posting a coalesced `WM_APP` message after a ~250 ms quiet period, stopped by
an event on window destroy and joined. Bursts are normal (editors write via
temp+rename); never trust the event type, always re-read the content.

**Policy half (headless, in `App`):**

```rust
Event::DiskChanged { text: Option<String> }   // None = deleted
```

`App` compares `text` with `saved_text` and `document.text()`:

| State | Disk | Action |
|---|---|---|
| any | equals `saved_text` | ignore (this is our own save's event) |
| clean | differs | reload silently, clamp caret/scroll, status note |
| dirty | differs | `Effect::ConfirmReload` (Reload theirs / Keep mine / Cancel) |
| any | deleted | mark deleted; Save recreates, or offer Save As |

Details that matter:
- **Our own saves trigger the watcher.** The content comparison is the robust
  filter; a time-based suppression is a second, weaker guard.
- **Keep mine** must not silently overwrite theirs on the next Save: either
  keep a `conflict` flag that re-prompts on save, or rename the other version
  to `name.conflict-<timestamp>.md` before writing. Pick one and document it.
- **Reload** reuses `open_text` except it must not clear the history? It
  must: the document changed under the undo stack. Reload resets history and
  the save point, keeps the path and the caret source offset (clamped).
- The prompt must be one at a time: coalesce while a modal is open.

**Tests:** scripted sequences - clean reload; dirty + keep; dirty + reload;
dirty + cancel then save; own-save event ignored; delete then save recreates;
delete then Save As; burst coalescing; a change while the close prompt is up.

### 1.4 Background save and save generations

Today the host clones the whole document on the UI thread, writes and fsyncs
synchronously. Fine at 3.8 MB, visibly slow at 50 MB and on network shares.

Shape when it matters:

```rust
// App
save_generation: u64,
pending_save: Option<(u64, String)>,   // (generation, text)
Event::Saved { generation: u64 },
Event::SaveFailed { generation: u64, message: String },
```

- The host spawns a writer thread with the bytes; completion posts
  `WM_APP_SAVED`. A stale generation is ignored by the App (already the spirit
  of the current one-in-flight rule, now explicit).
- **Closing while saving:** the window must not be destroyed before the write
  finishes or the data is lost. `close_after_save` already exists; add a
  `closing` state that disables input, keeps the message loop alive until the
  completion arrives, then destroys. Never `PostQuitMessage` first.
- The writer thread must not outlive the HWND: `PostMessage` to a dead window
  is harmless (it just fails), but the join-on-destroy ordering should be
  documented.
- **Option** to also avoid the text clone: save from a rope snapshot (O(1)
  per the buffer design) and stream chunks to the file. That is a `kern-core`
  API addition (`TextBuffer::write_to`/chunks), bigger than the plumbing above.

**Recommendation:** do not do this alone. It pays off exactly when autosave
(section 1.5) exists, because autosave needs the same completion plumbing.
Bundle them as one "persistence scheduler" unit later.

### 1.5 Autosave and crash recovery

Two different products, often confused:

- **Auto-save in place** (write the user's file every N seconds): **Reject**
  for now. It fights external changes, surprises undo users, and makes the save
  point meaningless.
- **Crash-recovery autosave** (a shadow copy that never touches the user's
  file): **Recommend** as the autosave.

Design sketch:
- `App` gets a `backup_dir: Option<PathBuf>` (the host resolves
  `%LOCALAPPDATA%\Kern\backup`; tests pass a scratch dir) and a policy: a
  `Event::Tick` from a ~10 s host timer; if dirty and the document changed
  since the last backup, emit `Effect::WriteBackup { path, contents }`.
- Backup naming: one file per document path, keyed by a stable hash of the
  absolute path (plus a session id for untitled buffers), with a sidecar JSON
  `{ original_path, saved_at, saved_text_sha256, caret }`.
- On open of a path (or on startup for untitled), if a backup exists whose
  content differs from the file on disk, prompt: Recover / Discard. Recovered
  text opens dirty with the original path, so Save writes the real file.
- Delete the backup after a successful save, on explicit discard, and on a
  clean close.
- Failure to write a backup is never a modal error: log to a status slot.
- **Tests:** scripted ticks, backup written only when dirty, recovery prompt,
  stale backup ignored, backup removed on save, untitled recovery, backup
  write failure does not disturb the document.

### 1.6 Recent files, jump lists, and the menu they need

The app has **no menu bar at all**, so an MRU list would be invisible. Recent
files is therefore really "app shell UX, part 1":

- **Settings store (headless-testable):** `Settings { recent: Vec<PathBuf>,
  reopen_last: bool, theme: ..., }` serialized as JSON, loaded from a path the
  host supplies (`%APPDATA%\Kern\settings.json` on Windows). Pure model + IO in
  `kern-shell/src/settings.rs` (or a tiny `kern-settings` crate later). Tests
  use a scratch dir: load missing -> defaults, corrupt JSON -> defaults + one
  warning, round trip, MRU dedupe/cap/prune.
- **MRU update:** on every successful open and save-as; cap 10; dedupe by
  canonical path.
- **Menu:** classic Win32 menu (`CreateMenu`/`AppendMenuW` + `WM_COMMAND`) is
  the cheap path: File (New, Open, Recent submenu, Save, Save As, Exit), Edit
  (Undo, Redo, Cut, Copy, Paste, Select All), View, Help/About. It also gives
  users the commands they cannot discover today. The keymap stays the single
  shortcut table for editor keys; menu accelerators are for shell commands
  only, and the `WM_COMMAND` path must call the same `App::handle` events, not
  a parallel implementation.
- **Jump list / Explorer recents:** `SHAddToRecentDocs(SHARD_PATHW, path)` on
  open/save is one call and updates the taskbar jump list and Explorer's recent
  files. **Recommend** as a one-liner with the MRU.
- **Reopen last on launch:** the `reopen_last` setting; also the command line
  already takes a path.

### 1.7 Drag-and-drop

Cheap and expected: `DragAcceptFiles(hwnd, TRUE)` at window creation and a
`WM_DROPFILES` arm that calls `DragQueryFileW`, dispatches `Event::Open(path)`
(the dirty guard and error box already exist) and `DragFinish`. Multi-file
drop opens the first file and ignores the rest until tabs exist. Policy is
already tested; the host arm is ~20 lines. **Recommend** riding along with the
menu unit. OLE drop (`IDropTarget`) is only needed for drag between apps with
custom formats - **Reject** for now.

### 1.8 Small file items

- **Reopen / Revert from disk** (File menu) - reuses the reload policy of 1.3.
- **Save a Copy** (write to a new path, keep the document path) vs Save As
  (move the document) - `Effect::Save` is already path-carrying, so this is
  one new event.
- **New document** (Ctrl+N): currently impossible; needs the dirty guard.
- **Single instance / open in existing window:** `WM_COPYDATA` or a named
  pipe to route a second `kern-shell.exe file.md` into the running window.
  **Option**; multiple instances are acceptable until tabs exist.
- **File association + "Open with":** packaging (section 6).
- **Read-only file on open:** detect and show a non-blocking note; Save then
  goes through the read-only error path of 1.2, or offers Save As.

---

## 2. Shell editing M1: from a viewer with a caret to an editor

This is the unit that makes the app usable. Today: keyboard only, no selection
paint, no mouse, no clipboard, no focus/caret state, no scrollbar, no find.

| Gap | Impact | Effort | Risk | Call |
|---|---|---|---|---|
| Selection painting | High - invisible selection looks like lost text | S-M | Low-Med | **First** |
| Mouse click/drag/shift/double/triple | High - no mouse is unusable | S | Low | **Same unit** |
| Clipboard copy/cut/paste | High | S | Low | **Same unit** |
| Focus + caret blink | Low-Med polish | S | Low | **Ride-along** |
| Scrollbar | Med - no sense of position | S | Low | **Ride-along** |
| Find bar | Med-High | M | Med | **Next unit** |

### 2.1 Selection painting

`Selection` already exists (`caret.rs`), `LinePaint` already has `baseline` and
`TextRun` has `width`, so the plan change is small:

```rust
pub struct Span { pub x: f32, pub width: f32 }
pub struct LinePaint {
    // ... existing ...
    pub selection: Vec<Span>,    // filled before the runs
    pub composition: Vec<Span>,  // underlined after the runs (IME unit)
    // caret stays last
}
```

**Geometry (quick path, no `kern-layout` change).** For each visible line,
intersect the ordered selection range with the line's source range and derive
x from the existing public API (`caret_rect_with(offset, affinity)`):

- `x0 = if sel.start <= line.source.start { 0.0 } else { caret_x(sel.start) }`
- `x1 = if sel.end >= line.source.end { line.width } else { caret_x(sel.end) }`
- A fully covered line is `0..line.width`; an empty selected line still paints
  a sliver; a widget clamps to its edge; hidden runs collapse to one x (the
  highlight paints through them, no hole over `**`).

**Affinities:** the selection start uses `Affinity::After`, the end
`Affinity::Before`, so a selection crossing a soft wrap is split exactly once
at the boundary (the KU-win-017 reasoning still holds).

**Tests:** multi-line tiling exactly once and in order; wrap-boundary ownership;
no hole over hidden markers; half-widget; empty line; reverse == forward;
scrolled-away selection paints nothing; selection ending at a line break paints
to the line end.

**Option** (when find or IME needs display ranges): move the walk into
`LayoutView::source_range_rects`/`display_range_rects` so selection, composition
underline and find hits share one geometry.

### 2.2 Mouse: `Event::Mouse*` in `App`, `WM_*` only translates

```rust
Event::MouseDown { x: f32, y: f32, shift: bool, clicks: u8 },
Event::MouseMove { x: f32, y: f32 },
Event::MouseUp,
```

Policy in `App`:
- Convert client -> layout point: `Point::new(x, y + state.scroll())` (line x
  is 0 today).
- On down: `SetFocus` (host), hit-test `offset_at_point_with(point,
  Affinity::Before)`, then select by `clicks`: 1 = set caret (or extend from the
  anchor when Shift), 2 = word, 3 = hard line, 4 = all.
- Keep `drag_anchor: Option<Caret>`; on move with an anchor set:
  `set_selection(Selection::new(anchor, head))`; on up clear it.
- Shift-click uses the current selection's anchor, or the caret when collapsed.
- Drag past the top/bottom edge scrolls a fixed step per move event (**Option**:
  proportional autoscroll).
- Click past the last line clamps to the document end (hit testing already
  clamps).

Host:
- `CS_DBLCLKS` must be added to the window class (it is **not** set today).
- `WM_LBUTTONDOWN` (`SetCapture`, `MK_SHIFT`), `WM_MOUSEMOVE` while captured,
  `WM_LBUTTONUP` (`ReleaseCapture`), `WM_LBUTTONDBLCLK`.
- The double/triple-click counter: Windows sends `WM_LBUTTONDBLCLK` for the
  second click and again for the third; keep the counter in the host
  (reset by `GetDoubleClickTime` and a position tolerance) and pass `clicks` in
  the event. The *policy* (what 2 or 3 clicks select) stays in `App`.

**Word/line ranges belong in `kern-view`**, because the word class already
lives there (`is_word_at`, `word_left/right`): expose
`EditorState::word_range_at(offset)` and `hard_line_range_at(offset)`.
Double-click on whitespace selects the whitespace run (Windows convention).

**Tests:** click positions on wrapped lines and past line ends; shift-click
extension; double-click word (including CJK - the word class is
`is_alphanumeric`, so CJK chars are one run - and punctuation runs); triple
click; drag up vs down (reverse selection); drag past the edge; click clears
selection; double-click-drag (word-wise extension) as **Option**.

### 2.3 Clipboard

The view already has the payload (`copy_text(CopyFlavor::Plain|Markdown)`,
`selected_display_text`, `selected_source`); only the OS bridge and the key
bindings are missing.

- **Shortcuts:** add `ShellAction::{Copy, Cut, Paste}` to `shell_shortcut`
  (Ctrl+C/X/V) and `VK_C/V/X` to the host VK table. They are shell actions
  because they need the OS clipboard, exactly like Save needs the file dialog.
  Keep `keymap` free of them. (`Ctrl+Insert`/`Shift+Insert`/`Shift+Delete` are
  classic Windows aliases - **Option**, one line each.)
- **Events/effects:** `Event::Copy`, `Event::Cut`, `Event::Paste(String)`;
  `Effect::SetClipboard(String)`. Host: `OpenClipboard` (retry a few times on
  contention), `EmptyClipboard`, `GlobalAlloc` + `SetClipboardData(CF_UNICODETEXT)`;
  paste: `GetClipboardData(CF_UNICODETEXT)` + `GlobalLock`, then
  `Event::Paste`.
- **Cut** = payload + delete the selection. Add `Command::DeleteSelection` to
  `kern-view` (a real primitive; today only Backspace/Delete happen to delete
  the selection) instead of reusing Backspace.
- **Paste** = `Command::Insert(text)` (already replaces the selection).
- **Normalize pasted newlines** (`\r\n`, `\r` -> `\n`) at the paste boundary:
  the buffer is LF-based and a pasted `\r` would pollute source offsets. Same
  normalization for `Event::Text` (IME/automation) - cheap, one function, one
  test.
- **Flavors:** Copy is plain display text by default; "Copy as Markdown" via
  Ctrl+Shift+C or the Edit menu (**Option** now, product decision later).
  *Rich* clipboard output (CF_HTML/RTF so Word/Teams keep formatting) is a
  **later unit** - register formats and translate Markdown -> HTML on copy.
  Pasting HTML from browsers as Markdown is a much bigger unit; take
  CF_UNICODETEXT only for now.
- **Empty selection copy:** Windows editors often copy the whole line.
  **Option**, not M1.
- `WM_COPY`/`WM_CUT`/`WM_PASTE` messages should route to the same events once a
  menu exists (the Edit menu sends them).
- **Tests (headless):** copy payload of a multi-line selection is the display
  text; copy-as-markdown is the source; cut removes exactly the selection and
  emits one clipboard effect; paste replaces the selection and moves the save
  point; paste of CRLF text inserts LF; paste with no selection inserts at the
  caret; empty clipboard is a no-op.

### 2.4 Focus and caret blink

- `Event::Focus(bool)` from `WM_SETFOCUS`/`WM_KILLFOCUS` (the latter already
  seals history). `App` keeps `focused: bool`; the paint plan hides the caret
  when unfocused (or paints a hollow one), and the selection can use an
  inactive color later.
- `Event::Blink` from a `WM_TIMER` (`SetTimer(hwnd, 1, GetCaretBlinkTime(),
  None)`), toggling `blink_visible` in `App`; any key/mouse event resets it to
  visible. Keeping the toggle in `App` makes it testable and lets the plan
  decide whether to repaint (no repaint when the caret is off-screen).
- Kill the timer on `WM_DESTROY`; disable blink while an IME composition is
  active.
- **Tests:** blink toggles, input resets it, unfocused hides the caret, and the
  plan's caret is `None` when hidden.

### 2.5 Scrollbar

- Add `WS_VSCROLL` to the window style; after every layout/viewport change call
  `SetScrollInfo` with `(min 0, max document_height, page viewport_height,
  pos scroll)` and `SIF_DISABLENOSCROLL` (hide when the document fits).
  The host needs the document height from the app - expose
  `App::document_height()` (the layout already keeps the height summary).
- `WM_VSCROLL` (`SB_LINEUP/DOWN`, `SB_PAGEUP/DOWN`, `SB_THUMBTRACK` with
  `GetScrollInfo.nTrackPos`) -> `Event::ScrollTo(f32)`.
- `WM_MOUSEWHEEL` already scrolls; keep both consistent (wheel is 3 lines).
- Also add `WM_GETMINMAXINFO` so the window cannot collapse.
- **Option:** a custom-drawn scrollbar with the renderer (thinner, themed);
  the native one is 20 lines and correct now.

### 2.6 Find

A real unit, not a ride-along, but the next one after editing M1.

- **UI:** Ctrl+F opens a find bar. Pragmatic M1: a child `EDIT` control in a bar painted above/below the editor (the client layout shrinks by the bar height), `EN_CHANGE` -> `App::handle(Event::FindQuery(String))`, Enter = next, Shift+Enter = previous, Esc = close. The editor keeps its own key routing while the bar has focus; this is the focus complexity to get right.
- **Policy in `App`:** `find_query`, `find_matches: Vec<Range<usize>>` (or a cursor + next()), current match index; on query change recompute; on next/prev select the match (`set_selection`) and reveal it (`scroll_to`).
- **Search semantics:** over source text (`state.text()`) for M1, case-insensitive with a smart-case rule (case-sensitive when the query has an uppercase char). A hidden-marker match jumps to invisible text - **Open** whether to search display text instead (the display map can map back); note it, do not solve it in M1.
- **Performance:** `text()` + `to_lowercase()` per keystroke is ~ms at 3.8 MB - acceptable; the later optimization is chunked search over the rope without copying.
- **Paint:** find matches reuse the selection span list (a second highlight color later). `LinePaint` could get `hits: Vec<Span>` or the plan gets a generic `highlights: Vec<(Span, HighlightKind)>`.
- **Replace** is a later unit (needs a second input, match iteration, undo grouping).
- **Tests:** match list, next/prev wrap, select-and-reveal, smart case, empty query clears, changing the document invalidates, a match across a soft wrap paints on two lines.

### 2.7 Small editor niceties

- **Status bar** (line:col, encoding, newline, word count) - pairs naturally with the codec and find units. Later.
- **Smart Home** (first non-space, then column 0) - **Option**.
- **Ctrl+Backspace/Delete** already exist.
- **Scroll past end / typewriter mode** - **Reject** for now.
- **Auto-pair, smart quotes, list continuation on Enter** - product features for much later; the block model already knows list items, so continuation is a small `kern-view` command when wanted.

---

## 3. Input and composition: IME, DPI, AltGr

These are the KU-win-017 items that are still open, updated for what changed.

### 3.1 IME: IMM32 positioning first, inline composition second, TSF much later

Current state: no `WM_IME_*` arm exists at all. Committed text mostly works through `WM_CHAR` (surrogates are handled), but the composition window is not positioned and inline composition is invisible.

- **IME-0 (cheap, recommend early):** on `WM_IME_STARTCOMPOSITION` /
  `WM_IME_COMPOSITION`, `ImmGetContext(hwnd)`, set
  `COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: caret point }` via
  `ImmSetCompositionWindow`, set `CANDIDATEFORM` for the candidate list near the
  caret, `ImmReleaseContext`. This makes CJK input usable with the system
  composition UI and is ~40 lines. It needs a Windows host with a CJK IME to
  validate - a manual-matrix item.
- **IME-1 (inline composition):** handle `WM_IME_COMPOSITION`:
  `GCS_RESULTSTR` -> `ImmGetCompositionStringW` -> `Event::Text`, clear;
  `GCS_COMPSTR` -> `Event::Composition(Some(text))`;
  `WM_IME_ENDCOMPOSITION` -> clear; `WM_IME_SETCONTEXT` -> `DefWindowProc`
  first, then clear `ISC_SHOWUICOMPOSITIONWINDOW` once we paint inline (keep
  the candidate list). The App maps the composition to a display range at the
  caret and calls `Command::SetComposition`, which today sets **no**
  `EditOutcome` flag - fix `composition_changed` in `EditOutcome` first or the
  host will not even repaint (KU-win-017 §1.7).
- Paint the composition underline with the same span geometry as selection
  (`LinePaint.composition`).
- Guard `WM_CHAR` while composing so the result is not inserted twice; the
  `WM_IME_CHAR` message exists too - **Open** which IMEs send which.
- **TSF:** **Reject now.** It is a COM apartment, `ITfThreadMgr`, a document
  manager and an `ITextStoreACP` - a large unit only worth it when IMM32 hits a
  wall and there is a Windows host to validate.
- **Tests (headless):** composition set -> painted span at caret; any edit
  clears it; commit inserts exactly once; composition does not move the save
  point; composition across a wrap splits the underline.

### 3.2 DPI: a view seam, not a Win32 arm

`GdiFont` reads DPI once at creation; there is no `WM_DPICHANGED` arm; and
`EditorState` has no `set_metrics`. The seam:

- `LayoutEngine::set_metrics(M)` marks every block for re-layout (a DPI change is rare; ~230 ms full relayout of 3.8 MB is acceptable) or bumps a metrics generation in the reuse key.
- `EditorState::set_metrics` applies it, keeps caret/selection/scroll, settles.
- Host `WM_DPICHANGED`: recreate `GdiFont`, replace the app's metrics,
  `SetWindowPos` to the suggested `RECT` from lParam, repaint. `PerMonitorV2`
  is declared at startup already (and should also go in the manifest).
- Scale the `WM_GETMINMAXINFO` minimum size by DPI.
- **Test:** `MockMetrics::monospace().with_line_height(30.0)`: layout rebuilds, caret stays at the same source offset, scroll re-clamps, text unchanged.
- **Reject** rebuilding the whole `App` on DPI change: it loses undo history and the dirty flag.

### 3.3 AltGr and dead keys

Carry-over from KU-win-017 §1.6, still untested on a real layout: extract the
`WM_CHAR` filter into a pure `char_text(unit, &mut surrogate) -> Option<String>`
with unit tests; add `WM_UNICHAR`; test AltGr on German/French/Spanish/Polish
layouts; check whether AltGr text arrives as `WM_SYSCHAR` (unhandled today).
Needs a Windows host with multiple layouts; keep it a small, well-scoped unit.

---

## 4. Renderer: recap of the path to DirectWrite/D2D

The staged plan from KU-win-017 still stands; current state is R0 (GDI
monospace, per-char extents, bold/italic variants already selected by style,
colors by style, no selection/chrome, no back-buffer cache):

| Stage | Text | Paint | New risk |
|---|---|---|---|
| **R0 (landed)** | GDI monospace, per-char extents | GDI `TextOutW`, double buffer | none - type-checked only |
| **R1** | GDI + advance cache + styled fonts | GDI fills: selection, chrome, widgets | pixels on Windows |
| **R2** | DirectWrite metrics behind `TextMetrics` | still GDI | shaping vs wrap agreement |
| **R3** | DirectWrite | Direct2D on an HDC render target | run x vs layout x |
| **R4** | DirectWrite | DXGI swap chain, glyph atlas, dirty rects | device loss, present, latency |

**Recommend R1 after editing M1**, not instead of it: the visible wins are
selection color, code/link/marker styling that already exists in the plan,
block chrome (quote bar, task box, rule, bullet), and the advance cache for
non-ASCII (today every non-ASCII char per measurement calls
`GetTextExtentPoint32W`). Also in R1: cache the memory DC + bitmap instead of
allocating per `WM_PAINT` (KU-win-017 §2.2), and draw text at
`baseline - ascent` instead of the line top (the plan has `baseline` now, the
painter ignores it - a latent alignment bug DirectWrite would inherit).

The long pole is R2 (shaping hooks in `TextMetrics`, golden replay), which
needs a Windows golden host; the harness half is buildable here. Do not start
it before R1 has been seen on a real screen.

---

## 5. The Windows benchmark harness: making the numbers claim-safe

### 5.1 What exists

- `kern-bench`: 12 core-pipeline metrics over the fixture, `--runs/--warmup`,
  R-7 percentiles, CV gate, JSON report, `--save-baseline`/`--baseline`/
  `--threshold`, and an `EnvironmentRecord { os, arch, cpu_count, rustc, cargo,
  git_commit, git_dirty }` plus the fixture SHA-256.
- `command-bench` (`kern-view`) and `layout-bench` (`kern-layout`): take a
  fixture path, print their own tables.
- No Windows-specific orchestration, no app-level latency numbers, no
  `metrics-bench` (GDI chars/s), no README with the roster.

### 5.2 How to run the roster on a real Windows machine

Create `windows/scripts/bench-windows.ps1` and document it in a new
`windows/README.md` (which does not exist yet - **Recommend** writing it):

```powershell
# from windows/, on a real desktop session (not RDP, not a VM), on AC power:
powershell -ExecutionPolicy Bypass -File scripts\bench-windows.ps1 -Runs 50
# regression gate against a saved baseline from the same machine:
powershell -ExecutionPolicy Bypass -File scripts\bench-windows.ps1 -Runs 5 -Baseline benchmarks\baseline-<host>.json
```

What the script does:
1. Record environment (5.3) and verify the fixture hash.
2. `cargo build --release` (the benches must be the release profile).
3. Run, in order: `kern-bench --runs N --json --save-baseline out\core.json`,
   `command-bench ..\test-fixtures\native-editor-benchmark.md`,
   `layout-bench ..\test-fixtures\native-editor-benchmark.md`,
   `metrics-bench` (new, GDI/DirectWrite chars/s), and the app latency log
   (5.4) if a desktop session is available.
4. If `-Baseline` is given, re-run `kern-bench --baseline ...` (and compare the
   other suites' p50 by hand or a tiny JSON differ).
5. Write the artifact packet (5.6) and print a summary table.

### 5.3 Environment capture beyond `EnvironmentRecord`

`kern-bench`'s record is cross-platform and only knows "windows". Extend the
packet with a PowerShell sidecar `environment.ps.json` instead of growing the
Rust record with platform code:

```json
{
  "os": "Windows 11 Pro 23H2 (22631.4460)",
  "cpu": "AMD Ryzen 9 5900X (12C/24T)",
  "ram_gb": 32,
  "gpu": "RTX 4070 Ti SUPER, driver 566.x",
  "dpi": 144,
  "power_plan": "High performance",
  "battery": false,
  "session": "console",        // or rdp / vm
  "vm": false,
  "rustc": "rustc 1.85.0 ...",
  "commit": "...", "dirty": false,
  "fixture_sha256": "..."
}
```

Sources: `Get-CimInstance Win32_OperatingSystem/Processor/ComputerSystem`,
`powercfg /getactivescheme`, `$env:SESSIONNAME` (`RDP-*` = remote),
`GetDpiForSystem` via a tiny `Add-Type` P/Invoke, GPU via
`Win32_VideoController`.

### 5.4 App-level latency log: the only user-visible number

Add an opt-in `KERN_LATENCY_LOG=<path>` to the Win32 host:
- Timestamp on input (`WM_KEYDOWN`/`WM_CHAR`/mouse) and at `EndPaint`.
- Rows: `timestamp, kind, input_to_paint_end_us, paint_us, lines, bytes`.
- Also record cold open -> first paint and resize rewrap time.
- Write CSV, flush per row; off by default (zero cost when unset).
This is host-side timing, so it cannot be headless-tested - it belongs to the
Windows manual run. It also turns "feels slow" into a p50/p95/p99 number.

### 5.5 Claim-safety rules (the program non-negotiable)

1. **Never compare across machines, OS builds, DPI, or session types.** A
   baseline is per-(machine, session) - name the baseline file after the host.
   Extend `kern-bench --baseline` to warn loudly when `os/arch/cpu_count/rustc`
   differ from the baseline's environment (currently it only compares numbers).
2. **Pin the inputs:** fixture SHA-256, git commit + dirty flag, release
   profile, and the bench binary's own version.
3. **Report distributions, not means:** p50/p95/p99 + CV; N >= 50 for a
   published number, N >= 5 for the gate; the CV gate protects the rest.
4. **No CI perf gating on shared runners.** GitHub `windows-latest` is a noisy
   VM: CI runs correctness only. The gate runs on the real machine against a
   saved baseline.
5. **Label invalid conditions:** battery, power saver, RDP, VM, thermal
   throttling, other apps - the sidecar records what it can; the README says
   the rest.
6. **Separate harness numbers from app numbers.** `kern-bench` measures the
   core pipeline; the latency log measures the app. Never mix them in one
   claim.
7. **A claim names exactly one number and its file:** "keydown->paint p95 =
   4.2 ms on <host> (benchmarks/2026.../app-latency.csv)".

### 5.6 Artifact packet

`windows/benchmarks/<YYYYMMDD-HHMMSS>-<host>/` (commit it; it is small JSON/CSV):

```
MANIFEST.md        commit, fixture hash, command lines, summary table, caveats
environment.ps.json
core.json          kern-bench report (baseline format)
commands.txt       command-bench output
layout.txt         layout-bench output
metrics.txt        metrics-bench output
app-latency.csv    if a desktop session ran
console.log        full transcript
```

plus a zip of the same for attaching to a unit report/release. The MANIFEST is
the human entry point: a reader must be able to tell, without running anything,
what was measured, on what, and what is and is not claimed.

### 5.7 Caveats specific to Windows

- Antivirus (Defender) scans the fresh `kern-shell.exe` on first launch - warm up by running once before measuring.
- Windows Update, Search indexing and Superfetch add noise; record them, do not fight them.
- Laptops throttle; a "fastest editor" claim from a throttled laptop is exactly the dishonesty the program forbids.
- Debug builds and console-subsystem binaries are not comparable to release GUI ones.

---

## 6. Packaging and release

### 6.1 Distribution format

| Option | Pros | Cons | Effort |
|---|---|---|---|
| **Portable zip** | Trivial; no trust chain; runs anywhere | No associations, no updates, no start menu; SmartScreen on first run | S |
| **Inno Setup exe** | Classic install, per-user, associations, uninstaller | Needs signing eventually; no auto-update | S-M |
| **MSIX** | Clean install/update (App Installer), associations, Store-capable | Requires signing; package identity; `%APPDATA%`/`%LOCALAPPDATA%` are virtualized to the package store; more CI (makeappx/signtool) | M |
| **WinGet manifest** | Distribution channel over the zip; hash-pinned; `winget upgrade` | No associations; manifest PR to microsoft/winget-pkgs | S |

**Recommend:** portable zip now (attached to a GitHub release with SHA-256
checksums), WinGet when there is a first release, Inno Setup when file
associations/start-menu matter, MSIX only when an auto-update channel is a real
requirement. Note the MSIX AppData virtualization for settings and recovery
backups (they land in the package store, not the `%APPDATA%` the user sees in
Explorer).

### 6.2 Signing posture

- Today: unsigned. Consequence: SmartScreen "Windows protected your PC" on
  first run, and occasional AV false positives for a fresh unsigned Rust GUI
  exe.
- **Recommend:** stay unsigned while the audience is the developer, publish
  SHA-256 sums with every artifact, and never say "signed". Before any public
  release, use a real certificate - Azure Trusted Signing (identity validation
  required) or an EV certificate - and sign the exe and the installer/MSIX.
  A self-signed cert helps nobody but the build machine.
- The release notes must state the posture honestly: "unsigned, verify the
  SHA-256".

### 6.3 Manifest, icon, version resource (do these early - they are tiny)

- `windows/crates/kern-shell/build.rs` embedding (via `embed-resource` or
  `winresource`) an `.rc` with: the app icon, `VERSIONINFO` (from
  `CARGO_PKG_VERSION`), and an application manifest.
- Manifest contents: `<dpiAwareness>PerMonitorV2</dpiAwareness>` (the runtime
  call exists but the manifest is the documented mechanism and applies before
  the first window), `<longPathAware>true</longPathAware>`, and
  `<supportedOS>` GUIDs for Win10/11.
- Window icon: `LoadIconW(instance, id)` in `WNDCLASSW` (today `hIcon: null`).
- The release exe is already `windows_subsystem = "windows"` (no console).

### 6.4 Release workflow

`.github/workflows/release.yml`, on tags `v*` (and `workflow_dispatch`):
1. `windows-latest`: fmt/clippy/test as in `windows.yml`, then
   `cargo build --release`.
2. Stage `dist/Kern-<version>-windows-x64/` with `kern-shell.exe`,
   `README.txt`, `LICENSE`, and the sample fixture.
3. `Get-FileHash -Algorithm SHA256` -> `SHA256SUMS.txt`.
4. Upload the zip + sums to the GitHub release.
5. Later: a WinGet manifest PR job (needs a token) and an MSIX job (needs
   signing secrets).
Do **not** attach benchmark numbers to a release unless they were produced by
the claim-safe packet of section 5 on a real machine.

---

## 7. Next units ranked

Scores 1-5: impact = product value, effort = cost, risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **App shell UX** - menu bar, recent files + jump list, drag-drop, icon, manifest, settings store | 4 | 2 | 1 | 1.33 | Cheap, visible; drag-drop and the manifest are half-days; unlocks discoverability |
| 2 | **Shell editing M1** - selection paint, mouse, clipboard, focus/blink, scrollbar | 5 | 3 | 2 | 1.00 | The unit that makes it an editor; gates find and inline IME |
| 3 | **DPI + metrics seam** - `set_metrics`, `WM_DPICHANGED`, min-size, width debounce | 3 | 2 | 1 | 1.00 | Small cross-crate change; multi-monitor correctness |
| 4 | **Renderer R1** - selection/fills, chrome, advance cache, back-buffer cache, baseline draw | 4 | 3 | 2 | 0.80 | Visual quality; needs a Windows screen to judge |
| 5 | **File fidelity M2** - codec (BOM/UTF-16/CRLF/ANSI prompt), byte writes, attributes, long paths | 3 | 2 | 2 | 0.75 | Data-integrity; fully headless-testable; Windows files are often not UTF-8 |
| 6 | **External change watch + conflict policy** | 3 | 2 | 2 | 0.75 | Needs the codec to re-read safely |
| 7 | **Autosave/crash recovery + background save** | 3 | 2 | 2 | 0.75 | Bundle: same completion plumbing |
| 8 | **Packaging + release workflow + signing posture** | 3 | 2 | 2 | 0.75 | Release-time; manifest/icon can ride with #1 |
| 9 | **Windows benchmark harness** - bench script, latency log, README, env sidecar | 2 | 2 | 1 | 0.67 | Enabler for every perf claim; fold into whichever unit lands first |
| 10 | **Find bar** | 3 | 3 | 2 | 0.60 | Real unit; needs selection spans |
| 11 | **IME IMM32** - composition window + inline composition | 4 | 4 | 4 | 0.50 | CJK users; needs a Windows host with an IME |
| 12 | **DirectWrite R2 + golden replay** | 4 | 5 | 4 | 0.44 | Needs a Windows golden host; do after R1 ships |
| 13 | **AltGr/dead keys extraction + layout matrix** | 3 | 2 | 2 | 0.75 | Cheap code, expensive validation; fold into the Windows manual run |
| 14 | **Horizontal scroll** | 1 | 3 | 2 | 0.20 | Reject/defer |

### Recommended next 2

1. **Shell editing M1** (rank 2). Highest product impact: selection, mouse,
   clipboard, caret focus and a scrollbar are what separate a demo from an
   editor, and they gate find, inline IME and every menu Paste item. Most of
   the policy is headless-testable; the risky part is the selection geometry,
   which the quick path builds on the existing public layout API.
2. **File fidelity M2** (rank 5). It completes the lifecycle this unit
   started and targets the Windows population specifically - Notepad/PowerShell
   UTF-16 and legacy ANSI files are common there, and today they cannot be
   opened while a UTF-8 BOM silently pollutes the document. It is fully
   testable on Linux and prevents silent corruption, which is the one class of
   bug an editor must never ship.

**Runner-up:** App shell UX (rank 1). Its ratio is the best because a menu +
drag-drop + icon + manifest is cheap and visible; if the process wants a
"feels like a real Windows app" milestone, do it third - or let the icon,
manifest and drag-drop ride along with whichever of the two above lands first,
since they cost a day together.

**Sequencing note on Windows validation:** every unit above that touches the
host should extend `windows/scripts/smoke-windows.ps1` and the manual matrix in
`windows/README.md`, and the first real Windows run of the current code should
happen before more host code piles up (KU-win-018 delivered the script and CI,
which is exactly the right moment to use them).

---

## 8. Open questions for the user

1. Copy flavor default: plain display text or Markdown source? (Proposal:
   plain, with Copy-as-Markdown on Ctrl+Shift+C.)
2. On an external change while dirty: Keep mine should overwrite on the next
   save, or move the other version aside first? (Proposal: move aside.)
3. Encoding fallback: refuse non-UTF-8 without a BOM for now, or add the
   "Open as..." prompt in the same unit? (Proposal: refuse now, prompt next.)
4. Is a menu bar wanted in the editing unit, or is keyboard-only acceptable
   until after it?
5. Distribution target for the first release: zip only, WinGet, or an installer?
