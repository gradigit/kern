# Kern on Windows - usage

Kern is a native Windows Markdown editor: you edit the rendered document
directly and save deterministic Markdown back. This file describes the
Windows build (`kern-shell.exe`) as it behaves today.

## Running

```
kern-shell.exe [path\to\document.md]
```

- With a path, Kern opens that file at startup.
- With no path, Kern starts with an empty **untitled** document. It does not
  ask for a file to open; use `Ctrl+O` when you want one.
- A second instance is just another window; there is no single-instance
  hand-off.

### Installing

There are two ways to install Kern for the current user (no administrator
rights needed):

- **Portable zip:** unpack it anywhere and run `Kern.exe` (or
  `kern-shell.exe`).
- **Install script** (from a source checkout or the repo):

  ```powershell
  powershell -ExecutionPolicy Bypass -File windows\scripts\install-windows.ps1
  ```

  It copies `Kern.exe` and the docs into `%LOCALAPPDATA%\Programs\Kern`,
  creates a Start Menu shortcut, and adds the directory to your user `PATH`.
  Pass `-NoShortcut -NoPath` for a minimal copy, or `-Destination <dir>` to
  choose the location. `uninstall-windows.ps1` removes exactly what it made.

There is no compiled installer (MSI/MSIX) and the binaries are unsigned, so
SmartScreen may warn on first run.

## Files

| Shortcut | Action |
|---|---|
| `Ctrl+N` | New document (prompts when there are unsaved edits: save, discard or cancel) |
| `Ctrl+O` | Open a file (the system file dialog) |
| `Ctrl+S` | Save (asks for a path when the document is untitled) |
| `Ctrl+Shift+S` | Save as |

Saving is atomic: the new content is written and synced before it replaces the
old file, so a failed save leaves the original intact. Closing a dirty document
asks Save / Discard / Cancel. Encodings are detected on open and preserved on
save where possible: UTF-8 (with or without BOM), UTF-16 LE/BE, and Latin-1 as a
fallback (a Latin-1 file can be upgraded to UTF-8 on save if its text needs it).
LF, CRLF and CR line endings are preserved.

Recently opened files are remembered in `%APPDATA%\Kern\config.json` and shown
by quick open. `Clear recent files` in the command palette forgets them.

## Editing and navigation

| Shortcut | Action |
|---|---|
| `Ctrl+Z` | Undo |
| `Ctrl+Y` / `Ctrl+Shift+Z` | Redo |
| `Ctrl+A` | Select all |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste |
| `Ctrl+Left` / `Ctrl+Right` | Move by word |
| `Ctrl+Backspace` / `Ctrl+Delete` | Delete the previous / next word |
| `Ctrl+Home` / `Ctrl+End` | Start / end of the document |
| `Ctrl+Shift+Home` / `Ctrl+Shift+End` | Extend the selection to the document start / end |
| `Ctrl+Shift+Left` / `Ctrl+Shift+Right` | Extend the selection by word |
| `Home` / `End` | Start / end of the visual line |
| `Left`, `Right`, `Up`, `Down` | Move (hold `Shift` to extend the selection) |
| `PageUp` / `PageDown` | Move one page (hold `Shift` to extend) |
| `Tab` / `Shift+Tab` | Indent / outdent |
| `Enter`, `Backspace`, `Delete` | Insert a line break, delete before / after the caret |

Markdown markers (`#`, `**`, backticks, ...) on the caret's line are revealed
for editing and hidden again when the caret leaves.

Paste normalizes CRLF and CR to LF, so mixed clipboard content cannot smuggle
carriage returns into the document.

## Find and replace

| Shortcut | Action |
|---|---|
| `Ctrl+F` | Find (opens the strip and focuses the query) |
| `Ctrl+H` | Find and replace |
| `Enter` / `Shift+Enter` | Next / previous match (wraps) - in the query field |
| `Enter` | In the replacement field: replace the current match |
| `Tab` | Switch between the query and replacement fields |
| `Alt+R` | Replace the current match |
| `Alt+A` | Replace all (one undo step) |

Smart case: a query with an uppercase letter is case-sensitive, an all
lowercase one is not. `Escape` closes the strip and restores the selection and
the viewport from before it opened (when the document did not change).

## Pickers: quick open, outline, command palette

| Shortcut | Action |
|---|---|
| `Ctrl+P` | Quick open: recent files |
| `Ctrl+Shift+O` | Outline: the document's headings |
| `Ctrl+Shift+P` | Command palette: the command registry with shortcuts |

Type to filter, `Up`/`Down` and `PageUp`/`PageDown` to move, `Enter` to accept,
`Escape` to close. Mouse: click a row to select it, click the selected row again
(or double-click) to accept, click outside the list to close, wheel to scroll.
The three pages share one overlay: opening another replaces the current one.

## Command palette

The palette is the menu: it lists the command registry - file, edit,
navigation, view and window commands, including ones with no shortcut
(`Quit`, `Clear recent files`). `Close picker` has `Esc`. Undo, redo, cut,
copy, paste and select all are keyboard-only: they are not in the palette.
Running a command is exactly the same as pressing its shortcut.

## Settings

| Shortcut | Action |
|---|---|
| `Ctrl+,` | Open the settings sheet |
| `Up` / `Down` / `Tab` | Move between rows |
| `Left` / `Right` / `-` / `+` | Change the selected value |
| `Enter` | Advance the selected value |
| `Escape` | Close (changes are already applied) |

The sheet holds theme, font size, tab width and readable width. Changes apply
immediately and are saved when the sheet closes (or the window does). The
theme row cycles the built-in themes - Light, Dark and High Contrast.

A settings value of `Custom` (only possible by hand-editing the config) has no
theme editor behind it: when the host installed no custom palette, Kern paints
the **Dark** fallback and the sheet says
`Custom (not installed, using Dark)`.

## Links

`Ctrl+click` a link to open it. Only `http`, `https` and `mailto` are allowed;
`file:`, `javascript:` and other schemes are refused with a status message.
A plain click just places the caret.

## Mouse

Click to place the caret, drag to select, `Shift+click` to extend,
double-click to select a word, triple-click to select a line. The wheel
scrolls, and the scrollbar thumb can be dragged. Picker rows take clicks;
the find fields do not (see the limitations).

## When something goes wrong

The release build has no console, so a panic is reported instead of
disappearing: a message box shows it, and the details are appended to

- `%LOCALAPPDATA%\Kern\panic.log` (set `KERN_PANIC_LOG` to override the path).

Each record carries the Kern version, process id, thread and Unix time, so
several crashes can be told apart. Set `RUST_BACKTRACE=1` before launching to
include a backtrace in the record. Only panics are reported this way: an abort,
a stack overflow or an access violation still terminates the process without a
box. Include the log file (and what you did) in a bug report.

## Known limitations

This is the short version; `windows/LIMITATIONS.md` is the authoritative v1
scope, and anything not on it that fails is a bug.

- Rendering is DirectWrite (Segoe UI / Consolas) with a GDI fallback; no font
  picker.
- Images, math and Mermaid are not rendered (a placeholder is painted), and
  some inline chrome (e.g. strikethrough) is not painted.
- One document per window: no tabs, no split view, no drag-and-drop open.
- The find query and replacement fields are keyboard-only (no caret
  placement in them); the picker rows do take the mouse.
- Custom palettes are not persisted; a stored `Custom` theme without an
  installed palette paints the Dark fallback.
- Bidi/RTL text is logical order only; there is no accessibility tree.
- No installer or code signing: the portable zip is the artifact and
  SmartScreen warns on first run.
- No Windows performance numbers yet: headless benchmarks are not claims.
