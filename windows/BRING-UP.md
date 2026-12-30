# Kern for Windows validation

## Native checks on 2026-12-27

The x64 release application ran on Windows 11 with MSVC, DirectWrite and
the GDI fallback. The window test checks menus, list and heading task clicks, Markdown
formatting, switching between source and rendered views, Korean and
supplementary-plane text, file bytes after save
and undo, external-change protection, UI Automation and clean exit.
The test creates its own app profile and file. Both connected monitors
reported 96 DPI. Separate native tests delivered 96, 144 and 192 DPI
messages to an editor, verified word and line selection, inspected the
context menu and committed Korean text through a private IMM context.
The installer and script upgrade tests use isolated directories.

The checks below are repeatable acceptance steps. The unchecked boxes
are a manual checklist for a given machine. They do not record run
results. See [Windows evidence](../wiki/windows-bring-up.md) for previous
observations and [limitations](LIMITATIONS.md) for remaining manual work.

Read [benchmark methodology](benchmarks/README.md) before reporting
performance. Parser and layout measurements describe those layers only.

## What shipped (validate all of it)

- Native Win32 window with DirectWrite text, GDI fallback, native menus,
  a scrollbar, keyboard and mouse input, IME and per-monitor DPI handling.
- The rendered document and literal Markdown view (Ctrl+Shift+M) share one
  file, selection and undo history. A source-view Enter inserts one newline.
- Open, save, save as, new window (Ctrl+N), new tab (Ctrl+T), close (Ctrl+W),
  moving a tab to a new window, atomic writes, save-point dirty flag, close
  prompts and recent files.
- File fidelity: UTF-8, UTF-8 with BOM, UTF-16 LE/BE and Latin-1; LF, CRLF and
  CR line endings preserved on save.
- Editing: caret/selection, motions, undo/redo, word-wise deletes, paste
  normalization, case- and accent-insensitive Find, next/prev with wrap, replace
  one and replace all (one undo step).
- `Ctrl+,` opens a native Settings window. Changes apply across windows
  and persist in `%APPDATA%\Kern\config.json`.
- Quick Open (Ctrl+P) starts a native file chooser beside the current file.
  The outline (Ctrl+Shift+O) and command palette (Ctrl+Shift+P) share a
  filterable list with mouse and keyboard navigation.
- Ctrl+click follows same-document heading links and opens external
  http/https/mailto links. The status row reports refusals, path, dirty
  marker, line and column, selection, encoding and line ending.
- Crash visibility: a panic hook records the message and location to
  `%LOCALAPPDATA%\Kern\panic.log` (`KERN_PANIC_LOG` overrides the path) and
  shows it in a message box - the release build is a GUI subsystem executable
  with no console to print to.
- Document rendering includes document-relative and opt-in HTTPS images, wrapped table cells, code panels,
  Unicode math, [Mermaid diagrams](USAGE.md#diagrams) and task checkboxes.
- The portable ZIP and per-user Setup include the icon and version resource,
  `README.windows.md`, `USAGE.md`, `LIMITATIONS.md` and `LICENSE`. Each
  package has its own SHA-256 file.

## 0. Prerequisites

- Windows 10/11 x64.
- Run Cargo from `windows\` to pick up the [static MSVC runtime setting](.cargo/config.toml).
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
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --no-fail-fast
cargo check --locked -p kern-shell --no-default-features --all-targets
cargo build --locked --release -p kern-shell --bin kern-shell --example uia_probe
python scripts/gen-icon.py --check
```

From a host with the GNU target installed, also run
`cargo check --locked --workspace --target x86_64-pc-windows-gnu`.
The benchmark CLI tests validate exit codes against observed values.
A passing unit test run makes no performance claim.

On a Windows desktop, exercise both text paths. The script reports the
directory containing screenshots, probe output and the edited file.
For a build without UI Automation, omit both `-UiaProbe` and `-CheckPickers`.

```powershell
$probe = '.\target\release\examples\uia_probe.exe'
.\scripts\test-ui-windows.ps1 -UiaProbe $probe -IncludeFixtures -CheckGeometry -CheckCaret -CheckProduct -CheckPickers -CheckRich -CheckImages -CheckFiles -CheckLarge -CheckPreferences -CheckLinks -CheckTabs -CheckSidebar -CheckExport -CheckStartup
$previous = $env:KERN_TEXT_BACKEND
try {
    $env:KERN_TEXT_BACKEND = 'gdi'
    .\scripts\test-ui-windows.ps1 -UiaProbe $probe -CheckCaret
} finally {
    $env:KERN_TEXT_BACKEND = $previous
}
```

Use `-CheckCaret` to verify the Windows caret in the document, the command
filter and the native Find field. It records the client rectangles from
GetGUIThreadInfo in `caret.json`. The private window tests also check
system width, clipping, IME placement and the exact pixels during typing.

With `-UiaProbe`, run `-CheckProduct -CheckPreferences -CheckLinks` to
verify native field names, control types and bounds. `uia-*.txt` records
the names for Find, Replace, Settings, links and images. The probe also
reads back the editable values in the search and link dialogs. It checks
that a label keeps its identity when the field contains text.

`-CheckLinks` also reads each native field's input limit and saves,
reopens and undoes a link with over 32,000 UTF-16 units in each field.
The probe compares the full text, including a surrogate pair across
the former readback boundary.

The external UI Automation client also enumerates three rendered task
checkboxes and their Markdown marker ranges. Look in `uia-tasks.txt` for
the names, states and notifications. The test toggles the middle box,
saves, undoes, saves again and checks the original compact spelling.
It then uses a mouse click on the heading checkbox.

To repeat the picker tests, combine `-CheckPickers` with `-PickerRounds 20`.
Each pass uses fresh UI Automation clients for the command and heading
sequence and the recent file sequence. The output includes both elapsed
times. Each client writes cumulative `ElapsedMs` measurements for setup,
reading and invoking a result, list changes, document verification and COM shutdown. The script adds
`HostMs` timings for argument setup, process creation and completion. On
a timeout, check the last completed operation in the partial probe output
and the latency log in the reported UI artifact directory.

For a single command, run `.\scripts\smoke-windows.ps1`. It runs the Rust
checks and the desktop test with `-IncludeFixtures`. This opens copies of
eight Markdown documents, including `stress-test.md` and the 3.8 MB
`native-editor-benchmark.md`. It captures both ends, edits and undoes
in rendered view, then saves an edit in source view, undoes in rendered
view and checks the original bytes after a second save. Use
`-SkipLaunch` in headless sessions.
When using a custom Cargo output directory, pass the explicit path via
`-Executable` and `-UiaProbe` to the window test.

## 2. Launch

From `windows/` (as in section 1):

```powershell
.\target\release\kern-shell.exe ..\test-fixtures\stress-test.md
.\target\release\kern-shell.exe ..\test-fixtures\native-editor-benchmark.md
```

(No argument starts an untitled document.)

Check the title (`stress-test.md - Kern`), menus, styled text, visible caret
and status line. Move the caret into formatted text to reveal its Markdown
and away to hide it. Scroll through both fixtures.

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
- [ ] Place the caret in one code block and hover over another. Verify
  that Copy is visible on each and that a selection in prose survives
  copying code. Check the one-second Copied feedback. In a narrow window
  check the language tooltip and the keyboard menu with Shift+F10.
  `-CheckProduct` checks the narrow layout and native tooltip registration.
  Add `-UiaProbe` to check the complete language in the menu and button,
  the button's bounds, linked Markdown range and Invoke pattern.
  The script leaves the desktop clipboard alone. The native
  `code_headers` test checks clipboard bytes on a private test window.
- [ ] Apply bold, italic, strike and code with the Format menu. Include
      a selection across a heading, a task, a link and a table. Toggle each
      off, undo and redo. Verify the saved Markdown and selection direction.
- [ ] Select only `?` in `a?b` and press Ctrl+B. The selection stays
      in place, “Text unchanged” appears briefly and undo history stays intact.
- [ ] Enter continues tasks, ordered lists and quotes. Enter again on an
      empty item to exit.
- [ ] Press Shift+Enter after bold text. Type on the new line, undo,
      redo and reopen. Check the bold text, the backslash before the
      newline in Source and the absence of the backslash in rendered view.
- [ ] Shift+Enter after a checked task adds a continuation. Enter after
      more text starts an unchecked task. Backspace across a continuation
      removes its indentation and break together.
- [ ] Shift+Enter twice inside a table cell leaves a blank line in that cell
      and keeps the adjacent cells on their original baseline. Verify
      `<br><br>` in Source. Backspace removes one break at a time.
- [ ] Type `10. parent`, then Enter, Tab and `child`. Check for four
      spaces and `1. child` in Source. Enter continues at 2. Undo and redo.
- [ ] After a bullet, Enter then Tab keeps an empty nested bullet. Type
      `[x] task`, press Home then Space to toggle it. Backspace lifts the
      item first and removes the marker on the second press.
- [ ] In rendered mode, Tab on a lone bullet indented by two spaces leaves
      it unchanged and briefly explains why. In Source, Tab still indents.
- [ ] Insert three empty paragraphs. Navigate through them with all four
      arrows, type into the middle one and undo. Check the caret and scroll
      offset. Backspace removes one paragraph break.

## 4. Mouse

- [ ] Click places the caret; drag selects; Shift+click extends; double-click
      selects a word; triple-click selects a line.
- [ ] Clicking the status row or find strip does not move the caret into the
      document.
- [ ] Wheel scrolls; the scrollbar thumb drags and tracks; PageUp/PageDown on
      the scrollbar match the keyboard.
- [ ] Drag past the viewport edge scrolls while selecting.

- [ ] Right-click a selection and apply bold. Undo and confirm the selection.
- [ ] Click standalone, list and heading task boxes. Undo each and save.
- [ ] Drop a file into a dirty window. Cancel opening it and verify the edits.

## 5. Clipboard

The optional interprocess test runs `cargo test --locked -p kern-shell --test windows_clipboard -- --ignored`.
It requires permission to create a separate, noninteractive Windows
window station. It stops before opening a clipboard if isolation fails.
The in-process test `private_clipboard_and_editor_roundtrip` uses private
storage and exercises the native format conversions.

- [ ] Ctrl+C/Ctrl+X put plain text on the clipboard (paste into Notepad to
      verify); Ctrl+V inserts, with CRLF and CR normalized to LF.
- [ ] Copy a partial link label, image, equation and Mermaid flowchart.
      Paste in another tab and check the Markdown in Source mode. Check
      the visible text in Notepad and the link in an HTML-aware editor.
- [ ] Cut part of a bold word, paste in place and compare the source.
      Undo twice to recover the selection. Repeat with a whole attachment.
- [ ] Copy with a collapsed selection does not wipe the clipboard.
- [ ] Paste a large block and undo it in one step.
- [ ] Ctrl+Shift+C copies selected Markdown. A code header copies only the body.
- [ ] With the clipboard unavailable, Cut leaves the selected text intact.

## 6. Find / replace

- [ ] Ctrl+F opens the strip and focuses the query; the viewport shrinks.
- [ ] Type a query: matches are counted, Enter/Shift+Enter walk them with wrap,
      the active match is highlighted and scrolled into view.
- [ ] Search for `Cafe` and verify that both `Café` and `CAFÉ` match.
      Only Source mode should match a hidden link destination.
- [ ] Ctrl+H shows the replacement row; Tab switches fields; Alt+R replaces
      one; Alt+A replaces all; one Ctrl+Z restores a replace-all.
- [ ] Replace more than 10,000 results and undo the entire replacement.
- [ ] Editing while the bar is open refreshes the match count.
- [ ] Escape keeps the current match selected and restores the viewport
      height. F3 continues from the selected match.
- [ ] Ctrl+Backspace edits the query word; Escape with focus in the editor
      still closes the bar.

## 7. Pickers: quick open, outline, command palette

- [ ] Open two documents in different folders. Ctrl+P must start in the
      active document's folder each time. Pick a neighbor by name. Cancel
      once with unsaved edits and verify the current document stays dirty.
- [ ] Choose **Open recent file** from the palette, filter by folder and
      select a document already open in another tab. Check that the old
      tab kept its edits and caret. Open another file and confirm it is
      first in the list. Open the same file again and check that there is
      no duplicate. Restart and check the list in `%APPDATA%\Kern\config.json`.
- [ ] With a screen reader, filter the palette, scroll through results
      and activate Outline. Choose a heading and check the caret. Verify
      the empty-list announcement and that Escape returns to the editor.
- [ ] Ctrl+Shift+O lists the document headings, indented; filtering; Enter jumps
      the caret to the heading and scrolls it into view.
- [ ] Ctrl+Shift+P opens the palette; every row's chord text matches the real
      shortcut; Enter runs the selected command exactly like its shortcut.
      Quit from the palette prompts when dirty.
- [ ] Switch between the outline and the command palette. Only one list
      appears at a time and the new query starts empty.
- [ ] Stacking: open the find bar, then a picker (find loses focus but stays
      open); open Ctrl+, above the picker; Escape unwinds one layer at a time.
- [ ] Ctrl+Shift+O is the outline, not an alias of Ctrl+O.
- [ ] Ctrl+O without Shift still opens the file dialog.
- [ ] Mouse in the overlay (KU-win-036): click a row selects it; clicking the
      selected row again (or double-clicking) accepts; clicking outside the
      list closes it; the wheel scrolls and clamps at both ends; a drag does
      nothing. Repeat on each list.
- [ ] In the native Find and Replace fields, select and edit a substring.
      Verify Tab, Shift+Tab, mouse focus, clipboard and undo stay in the field.
      Make the window narrow, widen it again and verify the query survives.

## 8. Settings window

- [ ] Ctrl+, opens Settings. Arrow keys switch categories. Tab moves
      through visible controls. Escape and Done close the dialog.
- [ ] Choose a built-in theme and import a JSON file. Check the
      document and sidebar after a tab change and a restart.
- [ ] Switch between rendered, hybrid and source views and check
      the title, selection and saved view across windows.
- [ ] Test both task styles and click targets. Disable checkboxes in
      headings and ordered lists and verify their literal markers.
- [ ] Font size changes re-wrap the document immediately.
- [ ] Tab width changes tab stops.
- [ ] Readable width centers the column at 96 DPI and keeps its apparent width
      at 150% DPI.
- [ ] Changes persist after restart. With Settings open, return focus
      to the editor and test file dialogs, typing and search.
- [ ] A config written by a newer version shows the read-only warning and is
      never overwritten.
- [ ] Corrupt `config.json`: the app starts with defaults (and possibly a
      warning) instead of failing.

- [ ] Enable **Startup > Keep running in background**. Close the last
      window, open a document from Explorer, then try Exit from the
      notification icon with an unsaved edit. Cancel should preserve it.
      Check that sign-in starts only the icon. Turn the option off and
      check that the next sign-in leaves Kern closed. The automated
      `-CheckStartup` run exercises a redirected Startup folder, launch
      arguments and notification callbacks without signing out.

## 9. Links and status line

- [ ] Ctrl+click the contents links in `stress-test.md`. Verify that each
      scrolls to its heading without opening an external app.
- [ ] Ctrl+click an `https://` link opens the default browser; `mailto:` opens
      the mail client.
- [ ] Ctrl+click a `file:` or `javascript:` link: refused, with a status
      message, nothing launched.
- [ ] Plain click on a link just places the caret.
- [ ] The status row updates line/column, selection count, encoding and line
      ending as you move and edit; the dirty `*` tracks the save point.
- [ ] Long paths are elided in the middle, not clipped at the right edge.

### Spelling

With an English dictionary installed, run the private editor test.
The desktop test below opens a real menu and invokes its “spelling”
item through the native UI Automation probe. The separate timing test
exercises visible text in a large file, repeated misspellings and a page
of distinct words.

```powershell
cargo test --locked -p kern-shell --lib win32::tests::spelling -- --ignored --nocapture
.\scripts\test-ui-windows.ps1 -UiaProbe $probe -CheckSpelling -CheckProduct
cargo test --release --locked -p kern-shell --lib viewport_check_timing -- --ignored --nocapture
```

- [ ] Enter `**speling** 한글` in prose and the same words in a code fence.
      Pause in prose. Expect no automatic changes. With English alone,
      only the English word in prose should have a spelling underline.
- [ ] Try the mouse and Shift+F10. Choose “spelling” and undo once.
      Check that **bold** and the Markdown delimiters survive.
- [ ] Toggle **Check spelling in prose**. Confirm the change in an
      existing second window and after restarting.
- [ ] With more dictionaries installed, mix languages. Check text
      recognized by one dictionary and words in an unsupported script.

## 10. IME (CJK keyboard)

With the Korean IME active, exercise an isolated native window. This uses
the installed input method without sending keystrokes to other applications.

```powershell
cargo test --locked -p kern-shell --lib win32::tests::korean_imm_round_trip -- --ignored --nocapture
```

Also exercise the actual keyboard and candidate UI.

- [ ] Composition shows the provisional string (underline) and commits once -
      no doubled text.
- [ ] Escape cancels a composition; Enter commits it.
- [ ] Compose in an empty new document (the first composition must be
      visible).
- [ ] Switch IME in the middle of a composition.
- [ ] Opening Settings or a picker ends pending composition without
      inserting leftover characters after dismissal.
- [ ] Compose in the native query and replacement fields and check that
      the document stays unchanged until a replacement command.
- [ ] Open the outline, command palette and **Open recent file** in turn.
      Confirm that candidates appear by the underlined filter and the
      selection stays put until a result commits. Try a long filter and
      zoom the document before reopening the list. Cancel composition,
      then switch lists mid-composition and check for stray document edits.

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
- [ ] Sign-out or shutdown reports unsaved changes if any tab is dirty.
      Cancel and verify the active tab and selection. After saving every tab,
      the query should succeed. `-CheckTabs` tests the window messages
      directly without initiating a real shutdown.
- [ ] Open another file while dirty: the discard prompt appears.
- [ ] Save As while a save is in flight: the path moves only after the second
      write succeeds.
- [ ] Open a path that does not exist / is unreadable: an error box, the
      previous document stays.

- [ ] Change or delete a file externally, then save from Kern. Decline the
      overwrite and verify the external file and unsaved editor text survive.

## 13. Packaging

From `windows\`, set `$iscc` to the installed compiler path.

```powershell
.\scripts\package-windows.ps1 -SkipBuild -InstallerCompiler $iscc
.\scripts\test-install-windows.ps1
.\scripts\test-installer-windows.ps1 -InstallerCompiler $iscc
```

- [ ] Verify the SHA-256 companion for the ZIP and Setup in `target\package`.
- [ ] Extract and launch the portable `kern-shell.exe` with a scratch file.
- [ ] Verify Explorer shows Kern's product name, version and icon.
- [ ] From a Visual Studio developer prompt, run `dumpbin /dependents` on
      the extracted `kern-shell.exe` and verify that no `VCRUNTIME140.dll`
      dependency appears. Open the ZIP copy on a clean Windows profile.
- [ ] On a test profile, verify **Open with**, optional shortcuts and
      uninstall. Confirm setup leaves the existing default editor unchanged.

See [packaging instructions](packaging/README.md) for the ZIP-only build
and the isolated install test's scope.

## 14. Benchmarks and the latency log

`scripts\measure-windows.ps1` times messages to the running desktop app.
The default scroll action is Page Down. Add `-Wheel` to send a downward
wheel notch per sample. Compare measurements with the same fixture,
input, size, zoom, DPI and renderer. The output includes the raw sample series
and measured client area. Use `-WindowWidth 480 -WindowHeight 818` to test
a narrow window. Each positive dimension sets the outer size after the
open measurement. Omit either dimension to keep its starting value.
For wheel samples check the system setting in `wheelLines`. A zero means
wheel scrolling is disabled and 4294967295 selects a whole page.
`ScrollPrivateBytes` samples the process after the last scroll step,
before the jumps to the bottom and top.
`-PaintTiming` also records a latency CSV per launch in the output
directory. Use it to investigate delays, then repeat without that option
to measure performance without logging overhead.

To compare UI Automation reads against the actual document on disk, run
this check from the Windows workspace with the default features.

```powershell
cargo build --locked --release -p kern-shell --bin kern-shell --example uia_probe
.\scripts\measure-windows.ps1 -RangeProbe .\target\release\examples\uia_probe.exe -VerifyRanges -Repeat 10 -Rounds 1 -Steps 5
```

The probe compares the complete normalized text in chunks. Any mismatch
fails the run. `RangeVerification` in `runs.csv` also reports success or an
HRESULT for each prefix size in UTF-16 units, a whole-range read and the
Value property. See [Accessibility](LIMITATIONS.md#files-and-desktop-integration)
for an observed Windows transport error. Omit `-VerifyRanges` for timing
comparisons because verification performs additional reads.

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
`open`, `edit`, `layout`, `find`, `decoration`, `raster`, `present`, `save`).
`decoration` measures the paint plan. For a native paint, `raster` covers
drawing or reusing the retained bitmap. `present` covers the final copy
through EndPaint and restoration of the blinking caret. Desktop composition and display scanout
are outside this measurement. `monotonic_us` marks the end of a section
in microseconds (start = value - `dur_us`) on a monotonic clock and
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

## Known limitations

[Windows limitations](LIMITATIONS.md) lists rendering, file handling and
platform constraints. The panic log is append-only. Report any
unexpected behavior with the evidence below.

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
