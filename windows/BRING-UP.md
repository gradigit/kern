# Windows bring-up

Status: everything in `windows/` builds and is tested headlessly on Linux, and
the whole workspace type-checks for `x86_64-pc-windows-gnu`. A first real
Windows run happened on 2026-12-12 (see below); the remaining matrix still
needs a Windows machine.

## Bring-up evidence (2026-12-12)
- Environment: Windows-side Rust 1.96.0 MSVC + Visual Studio 2022 Community, workspace at `C:\kern-build`, driven through WSL interop.
- `cargo build --release -p kern-shell` succeeded (15.5 s). The app launched a 900x700 window titled `fixture.md - Kern` and was responsive.
- Typing `hello` (WM_CHAR) set the dirty title `*fixture.md - Kern` and changed 3,238 pixels; five backspaces restored the title and the frame pixel-for-pixel (0 differing pixels). Closing via WM_CLOSE exited 0 with no panic log.
- The `kern-shell` test suites pass natively on Windows (the encoding suite needs the repo fixture copied into the Windows tree; 30/30 after).
- Driven on Windows so far: launch/paint, typing, backspace, find, quick open, outline, command palette, settings sheet, mouse click, wheel scroll, and Ctrl+S save (verified in the file). Not yet driven: IME, DPI changes, native file dialogs, and packaging. Input was synthetic (posted messages and `keybd_event`), and no visual judgment was made; the checks were pixel-change and pixel-restore measurements.
- Full record: `wiki/windows-bring-up.md` in the repository knowledge base.

This document is the validation sequence for the next Windows session: what to
run, what to expect, what is a known limitation instead of a bug, and how to
capture evidence.

Read `windows/benchmarks/README.md` before writing down any performance number:
headless numbers are not Windows claims.

## What shipped (validate all of it)

- Native Win32 host: one window, GDI painting, vertical scrollbar, keyboard and
  mouse input, IME, per-monitor DPI.
- File lifecycle: open/save/save-as, new document (Ctrl+N, prompting to save,
  discard or cancel unsaved edits), atomic writes, save-point dirty flag,
  close prompts, recent files.
- File fidelity: UTF-8, UTF-8 with BOM, UTF-16 LE/BE and Latin-1; LF, CRLF and
  CR line endings preserved on save.
- Editing: caret/selection, motions, undo/redo, word-wise deletes, paste
  normalization, find bar with smart-case search, next/prev with wrap, replace
  one and replace all (one undo step).
- Settings: Ctrl+, opens a painted settings sheet (theme, font size, tab width,
  readable width), applied immediately and persisted on close to
  `%APPDATA%\Kern\config.json`.
- Navigation: quick open over recent files (Ctrl+P), outline (Ctrl+Shift+O),
  command palette (Ctrl+Shift+P), all one overlay slot, all three
  mouse-interactive (click to select, click again/double-click to accept,
  click away to close, wheel to scroll).
- Links and status line: Ctrl+click opens http/https/mailto; other schemes are
  refused with a message; the status row shows path, dirty marker, line:column,
  selection, encoding and line ending.
- Crash visibility: a panic hook records the message and location to
  `%LOCALAPPDATA%\Kern\panic.log` (`KERN_PANIC_LOG` overrides the path) and
  shows it in a message box - the release build is a GUI subsystem executable
  with no console to print to.
- Docs: `README.windows.md` and `USAGE.md` are tracked files shipped in the zip
  (not the repository's macOS README, not an inline heredoc).
- Packaging: portable zip with icon, version resource and SHA-256.

## 0. Prerequisites

- Windows 10/11 x64.
- Rust stable with the MSVC toolchain: `rustup default stable-msvc`.
- Visual Studio Build Tools with "Desktop development with C++" (linker and
  `rc.exe`; without `rc.exe` the exe has no icon/version resource and packaging
  refuses it).
- PowerShell 5.1+.
- Optional: the GNU target for the cross-check
  (`rustup target add x86_64-pc-windows-gnu`).
- Optional: CJK input methods for the IME section, and a second monitor with a
  different scaling for the DPI section.

## 1. Build, test, lint

From `windows/`:

```powershell
cargo build --release
cargo test --workspace --no-fail-fast
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

Cross-check (any host with the GNU target installed):

```powershell
cargo check --workspace --target x86_64-pc-windows-gnu
```

Expected: build and tests pass, clippy and fmt are clean. One known flake
under load, excluded from Windows CI and fixed by rerunning: `kern-bench
cli_contract` (timing-sensitive). The old pid-dependent quick-open test was
fixed in KU-win-032; the `shell_bench` fixture race was fixed in KU-win-034's
fix round - if either fails now, it is a bug: capture it (section 12) before
retrying.

The packaged smoke script runs the same sequence plus a launch check (from
`windows/`):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\smoke-windows.ps1
```

It builds, tests, launches `kern-shell.exe` with `stress-test.md`, expects the
window to stay up for 3 s, closes it through `WM_CLOSE` and expects exit code 0
(`-SkipLaunch` for a headless session). It ends with `SMOKE OK`.

## 2. Launch

From `windows/` (as in section 1):

```powershell
.\target\release\kern-shell.exe ..\test-fixtures\stress-test.md
.\target\release\kern-shell.exe ..\test-fixtures\native-editor-benchmark.md
```

(No argument starts an untitled document.)

Expected: a window opens, the Markdown is painted WYSIWYG-style (GDI
monospace for now; hidden Markdown markers revealed at the caret line), the
caret is visible, the status line is at the bottom, and the title is
`stress-test.md - Kern`. The 3.8 MB fixture must open without a visible stall
and scroll smoothly.

If the process exits without a window, read
`%LOCALAPPDATA%\Kern\panic.log` (or the `KERN_PANIC_LOG` path): a startup panic
is recorded there and shown in a message box instead of vanishing.

## 3. Editing matrix (keyboard)

In a scratch document:

- [ ] Type text, Enter, Backspace, Delete, Tab.
- [ ] Arrows, Home/End (soft line), Ctrl+Home/End (document), PageUp/PageDown.
- [ ] Ctrl+Left/Right (words), Ctrl+Backspace/Delete (delete words).
- [ ] Ctrl+A, then typing replaces the selection.
- [ ] Ctrl+Z undo, Ctrl+Y and Ctrl+Shift+Z redo; undo past the save point clears
      the dirty marker, redo sets it again.
- [ ] Undo across an open: the history belongs to the new document only.
- [ ] Edit a heading line: the markers (`#`, `**`, `` ` ``) appear on the caret
      line and hide again when it moves.
- [ ] Task list, table, quote and fenced code render as their block forms.

## 4. Mouse

- [ ] Click places the caret; drag selects; Shift+click extends; double-click
      selects a word; triple-click selects a line.
- [ ] Clicking the status row or find strip does not move the caret into the
      document.
- [ ] Wheel scrolls; the scrollbar thumb drags and tracks; PageUp/PageDown on
      the scrollbar match the keyboard.
- [ ] Drag past the viewport edge scrolls while selecting.

## 5. Clipboard

- [ ] Ctrl+C/Ctrl+X put plain text on the clipboard (paste into Notepad to
      verify); Ctrl+V inserts, with CRLF and CR normalized to LF.
- [ ] Copy with a collapsed selection does not wipe the clipboard.
- [ ] Paste a large block; undo is one step.

## 6. Find / replace

- [ ] Ctrl+F opens the strip and focuses the query; the viewport shrinks.
- [ ] Type a query: matches are counted, Enter/Shift+Enter walk them with wrap,
      the active match is highlighted and scrolled into view.
- [ ] Smart case: `Foo` is case-sensitive, `foo` is not.
- [ ] Ctrl+H shows the replacement row; Tab switches fields; Alt+R replaces
      one; Alt+A replaces all; one Ctrl+Z restores a replace-all.
- [ ] Replace-all on a capped match list is refused with a message.
- [ ] Editing while the bar is open refreshes the match count.
- [ ] Escape restores the selection from before the bar opened (when the
      document did not change) and restores the viewport height.
- [ ] Ctrl+Backspace edits the query word; Escape with focus in the editor
      still closes the bar.

## 7. Pickers: quick open, outline, command palette

- [ ] Ctrl+P lists the recent files (newest first, deduped). Type to filter;
      Up/Down/PageUp/PageDown move; Enter opens the selected file (dirty guard
      applies); Escape closes.
- [ ] Open a file: it becomes the first recent file. Open the same file again:
      no duplicate. Restart: the list persisted (`%APPDATA%\Kern\config.json`).
- [ ] Ctrl+Shift+O lists the document headings, indented; filtering; Enter jumps
      the caret to the heading and scrolls it into view.
- [ ] Ctrl+Shift+P opens the palette; every row's chord text matches the real
      shortcut; Enter runs the selected command exactly like its shortcut.
      Quit from the palette prompts when dirty.
- [ ] Page switching: with quick open showing, Ctrl+Shift+O replaces it (one
      list, query reset), and the reverse.
- [ ] Stacking: open the find bar, then a picker (find loses focus but stays
      open); open Ctrl+, above the picker; Escape unwinds one layer at a time.
- [ ] Ctrl+Shift+O is the outline, not an alias of Ctrl+O.
- [ ] Ctrl+O without Shift still opens the file dialog.
- [ ] Mouse in the overlay (KU-win-036): click a row selects it; clicking the
      selected row again (or double-clicking) accepts; clicking outside the
      list closes it; the wheel scrolls and clamps at both ends; a drag does
      nothing. The same for all three pages.
- [ ] The find fields are still keyboard-only (no caret placement in them,
      by mouse or keyboard) - that is a known limitation, not a regression.

## 8. Settings sheet

- [ ] Ctrl+, opens the sheet; Up/Down/Tab move; Left/Right and `-`/`+` change;
      Enter advances; Escape closes.
- [ ] Theme cycles Light/Dark/High Contrast and repaints immediately.
- [ ] Font size changes re-wrap the document immediately.
- [ ] Tab width changes tab stops.
- [ ] Readable width centers the column at 96 DPI and keeps its apparent width
      at 150% DPI.
- [ ] Changes persist after restart (config file written on close).
- [ ] Ctrl+S/Ctrl+Shift+S/Ctrl+O still work under the sheet; Ctrl+F and the
      pickers do not.
- [ ] A config written by a newer version shows the read-only warning and is
      never overwritten.
- [ ] Corrupt `config.json`: the app starts with defaults (and possibly a
      warning) instead of failing.

## 9. Links and status line

- [ ] Ctrl+click an `https://` link opens the default browser; `mailto:` opens
      the mail client.
- [ ] Ctrl+click a `file:` or `javascript:` link: refused, with a status
      message, nothing launched.
- [ ] Plain click on a link just places the caret.
- [ ] The status row updates line/column, selection count, encoding and line
      ending as you move and edit; the dirty `*` tracks the save point.
- [ ] Long paths are elided in the middle, not clipped at the right edge.

## 10. IME (CJK keyboard)

- [ ] Composition shows the provisional string (underline) and commits once -
      no doubled text.
- [ ] Escape cancels a composition; Enter commits it.
- [ ] Compose in an empty new document (the first composition must be
      visible).
- [ ] Switch IME in the middle of a composition.
- [ ] Composition while the settings sheet or a picker is open is dropped, not
      inserted into the document after the overlay closes.
- [ ] IME text in the find query field behaves (the fields are app-drawn).

## 11. DPI

- [ ] Run at 100%, 150% and 200%: text, caret, selection, find strip, status
      line and overlays stay aligned.
- [ ] Move the window between monitors with different scaling: the font and
      layout rescale, the caret stays visible.
- [ ] Set a readable width, then change DPI: the column keeps its apparent
      width.

## 12. Files, encodings, close prompts

Fixtures to create: UTF-8, UTF-8 with BOM, UTF-16 LE, UTF-16 BE, Latin-1, LF,
CRLF, CR, mixed endings, and a malformed/binary file.

- [ ] Open each; the status line shows the encoding and line ending.
- [ ] Save each **unmodified**: the bytes are unchanged
      (`certutil -hashfile <file> SHA256` before/after).
- [ ] Edit and save a UTF-16 file: it stays UTF-16. Edit and save a CRLF file:
      it stays CRLF.
- [ ] Latin-1 with a character outside Latin-1: the status shows UTF-8 and the
      save upgrades rather than loses it.
- [ ] Malformed/binary file: it opens repaired, and saving warns that the
      repaired text replaces the original bytes.
- [ ] Dirty lifecycle: edit -> `*` in the title; undo to the saved text -> no
      `*`; edit while a save is in flight -> stays dirty after the save
      completes.
- [ ] Close with unsaved edits: Save / Discard / Cancel all behave (Save closes
      only after the write succeeds; a failed write keeps the window open with
      an error).
- [ ] `WM_QUERYENDSESSION` (logoff/shutdown) shows the same prompt.
- [ ] Open another file while dirty: the discard prompt appears.
- [ ] Save As while a save is in flight: the path moves only after the second
      write succeeds.
- [ ] Open a path that does not exist / is unreadable: an error box, the
      previous document stays.

## 13. Packaging

From `windows/`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
```

- [ ] `target\package\Kern-<version>-windows-x64.zip` and its `.sha256` exist.
- [ ] The zip contains `kern-shell.exe`, `LICENSE`, `README.windows.md`,
      `USAGE.md` - and not the repository's macOS `README.md`.
- [ ] Explorer properties of the exe show the Kern icon and version info.
- [ ] Extract to a clean folder and run: the app starts, opens a file from the
      command line, and saves.
- [ ] SmartScreen warns on first run (unsigned - expected).

## 14. Benchmarks and the latency log

Headless rows (same numbers as on Linux, but record this machine):

```powershell
# PowerShell 5.1's `>` writes UTF-16: use cmd's redirection (or Out-File -Encoding utf8)
cmd /c "cargo run -p kern-bench --release -- --json > kern-bench.json"
cmd /c "cargo run -p kern-shell --bin shell-bench --release -- --json > shell-bench.json"
```

These are headless numbers even on Windows (MockMetrics, no GDI): useful for a
baseline on this machine, never for a Windows performance claim. `shell-bench`
prints `variance_gate` and `claim_safe`; it exits 1 when the gate fails (a
single run is never gate-safe) and reports `cv_pct: null` rather than a fake
zero. The host-side numbers come from the latency log:

```powershell
$env:KERN_LATENCY_LOG = "C:\kern-latency.csv"
.\target\release\kern-shell.exe ..\test-fixtures\native-editor-benchmark.md
# verify the probe actually captured something before trusting it:
Get-Item C:\kern-latency.csv | Select-Object Length, LastWriteTime
```

Format: a `# kern-latency v1` header, a `monotonic_us,event,phase,dur_us`
column line, a nesting note, then rows for the instrumented phases (`event`,
`open`, `edit`, `layout`, `find`, `decoration`, `save`). `monotonic_us` is the
end of a section in microseconds (start = value - `dur_us`), not wall clock, and
continues from the last timestamp in the file across sequential launches.
Rows are inclusive: the `event` row contains the phase rows of that event, so
never sum rows across phases. Fields are static names only (no path, query or
document text). The file is append-only and capped at 8 MiB: at the cap it
writes `# capped` and stops (it does not rotate under a running instance);
rename or truncate it to start a fresh log. Keep one logging instance at a
time. Unset the variable to turn it off.

An unopenable path (typo, missing directory, permissions) is reported on
stderr and the app runs without a log - which is why the `Get-Item` check
above matters. The host attaches the log at startup; the GDI paint and present
themselves are not instrumented yet (the paint-plan construction is, as
`decoration`).

To turn the log into a probe: exercise one scenario, note the wall-clock time
of each step in a scratch file, close the app, and copy the CSV next to your
notes. Rows are diagnostic unless the machine is quiet (see the packet's claim
rules).

## Known limitations (NOT regressions)

The authoritative v1 scope is `windows/LIMITATIONS.md`. Highlights:

- Renderer is DirectWrite (Segoe UI / Consolas) with a coherent GDI fallback;
  there is no font picker yet.
- Images, math and Mermaid are not rendered (widgets paint as a placeholder);
  some inline chrome (e.g. strikethrough) is not painted yet.
- One document per window: no tabs, no split view, no drag-and-drop open.
- The find fields are keyboard-only: the find strip is app-drawn (no native
  EDIT control) and has no caret placement or selection of its own. The
  picker rows are mouse-interactive.
- No menu bar; the command palette is the command surface.
- Custom palettes are not persisted (built-in themes are). A stored `custom`
  theme with no host-installed palette paints the Dark fallback, and the
  settings sheet labels it `Custom (not installed, using Dark)`.
- The panic log is append-only with no rotation: it grows by one record per
  crash.
- Bidi/RTL text is logical order only: no visual RTL caret movement.
- No accessibility tree (UIA) or screen-reader support.
- Portable zip only: no installer, no code signing.
- Latin-1 is a fallback decode: a save can upgrade it to UTF-8.
- Cross-editor numbers exist only for open-to-window on this machine (Kern 37 ms vs VS Code 315 ms / Notepad++ 337 ms, p50 of 5); the recorded benchmark packet is diagnostic because the variance gate fails on a busy desktop. Zed and Sublime are not installed here.

Anything outside this list that fails is a bring-up bug: capture it, do not
explain it away as "known".

## Capturing probe data

For every failure or surprise, record:

1. Windows build (`winver`), CPU/RAM/GPU, DPI scaling, monitor setup.
2. Keyboard layout and IME in use.
3. The exact command that launched the app, and the path + bytes of the file
   (or a minimal reproduction file).
4. What you did, step by step, and what you expected vs what happened.
5. A screenshot of the window (before and after if it changed).
6. The full console output, if any - start the exe from PowerShell so
   stderr is visible - and `%LOCALAPPDATA%\Kern\panic.log` after a crash
   (the release build has no console; the message box shows the same text).
7. The latency log CSV (section 14) and `%APPDATA%\Kern\config.json` if the
   issue involves timing or settings.
8. Whether it reproduces after a restart, and on a second DPI.

Keep the raw files together in one folder named after the issue.

## Filing issues

File one issue per distinct failure with: the title as the observable symptom,
the environment list from above, the reproduction steps, expected vs actual,
and the attached screenshot/log. If a headless test can express it, say so -
every reported bug should become a regression test.
