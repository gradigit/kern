# Kern on Windows

Edit a rendered Markdown document and save the source back to a local file.
Use the **File**, **Edit**, **Format**, **View**, **Go** and **Window** menus or the shortcuts below.

## Running

```powershell
.\kern-shell.exe "C:\Notes\My document.md"
```

With no path, Kern starts with an empty **untitled** document. It does not
ask for a file to open. Use `Ctrl+O` or drop files onto the window.
By default, each launch opens a separate window. Multiple paths on the command line
open in tabs. Opening a file reuses a fresh, empty tab. If you already have
a document there, it stays open with its selection, scroll and undo history.

The **Window** menu lets you minimize, maximize or restore the current
window. `Alt+F4` closes the window. **File > Exit** checks unsaved
documents in every window before quitting. **Help > About Kern** shows
the current version and processor architecture.

### Installing

- **Setup** installs `Kern.exe` for your account, adds a Start menu shortcut
  and offers Kern in **Open with** for Markdown. The desktop shortcut is
  optional. Remove Kern through Windows Settings.
- **Portable ZIP** users can extract the folder and run `kern-shell.exe`.
- **Source checkout** users can run `.\scripts\install-windows.ps1` from
  `windows\` after a release build. This adds a Start menu shortcut and
  user PATH entry by default. `-NoShortcut -NoPath` skips both.
  `.\scripts\uninstall-windows.ps1` removes files recorded by the script
  and preserves edited files. Use the same `-Destination` on both commands
  for a custom directory.

Setup and the install script default to `%LOCALAPPDATA%\Programs\Kern`.
Upgrade using the same method. To switch methods, remove the previous
copy first or choose a separate folder. Setup will leave a script
installation and any conflicting personal files alone. The binaries are
unsigned and Windows may ask for confirmation on first run.

### Keeping Kern open at sign-in

**Settings > Startup > Keep running in background** is off by default.
When enabled, Windows starts Kern at sign-in with just a notification
area icon. Closing the last window leaves the icon available. Open it
to bring Kern back, or right-click and choose **Open Kern** or **Exit**.
Exit checks all windows for unsaved changes. Cancelling keeps them open.

A Start menu or Explorer launch now uses the running app. **Ctrl+N**
still opens a new window. Turn the option off to remove Kern's Startup
shortcut. Turn it off before moving a portable copy, and use **Exit**
before upgrading or removing Kern. Windows can hide the icon in the
notification area overflow or disable a Startup entry in Task Manager.

## Files

| Shortcut | Action |
|---|---|
| `Ctrl+N` | New window |
| `Ctrl+T` | New tab |
| `Ctrl+W` / `Ctrl+F4` | Close the active tab |
| `Ctrl+Shift+W` | Close other tabs |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Select the next or previous tab |
| `Ctrl+1` through `Ctrl+9` | Select a tab by position |
| `Ctrl+O` | Open a file (the system file dialog) |
| `Ctrl+S` | Save (asks for a path when the document is untitled) |
| `Ctrl+Shift+S` | Save as |
| `Ctrl+R` | Reload from disk |
| `Ctrl+Shift+A` | Toggle autosave |
| `Ctrl+Shift+E` | Show the active file in Explorer |
| `Ctrl+Shift+L` | Copy the full file path |
| `Ctrl+Shift+D` | Open the containing folder |

The **File** menu can copy the full path, open the containing folder,
or show the selected document in Explorer. These commands become
available after the first save.

Use **Window → Move Tab to New Window** to detach the active document.
Press `F11` to toggle full screen. Closing a window asks about each
unsaved document. Choose Save, Discard or Cancel in the prompt.

When you sign out, shut down or restart Windows, Kern asks Windows to
wait if any tab has unsaved changes. Cancel the shutdown to review and
save your work. Forcing Windows to continue can discard those changes.

Kern watches the file while it is open. If another app saves a new version
and you have no unsaved edits, Kern reloads it and restores your position.
Use **File → Reload from Disk** to reload manually, including when the
other app preserves the file's size and timestamps. A reload starts a new
undo history. Kern asks before discarding unsaved work.

**File → Autosave** is off by default. When enabled, it saves a named
document after a few idle seconds. Saving pauses for conflicts, deleted
files, non-round-tripping input, and changes requiring an encoding upgrade.
Use Save or Save As to resolve them.

Kern checks the current file against its last saved contents. If another
program changed or deleted it, the overwrite prompt defaults to **No**.
Decline to keep editing, then use **Save as** to write a separate copy.
Kern writes and syncs a temporary file in the same folder. Windows keeps
the original during replacement. If the replacement fails and Kern cannot
restore the original name, the error shows the recovery file's full path.
Open that file to read the old version. Use **Save As** to keep your edits
in a separate file.

Kern recognizes UTF-8 with or without a BOM, UTF-16 LE/BE with a BOM, and
Latin-1 as a fallback. Text outside Latin-1 upgrades that file to UTF-8.
Clean saves retain the original bytes. Edited files use the detected LF,
CRLF or CR line ending, so editing a mixed-ending file can normalize it.

Kern remembers full paths in `%APPDATA%\Kern\config.json`, including
files opened from a terminal with a relative path. Choose **Clear recent
files** from the command palette to forget them.

## Exporting a Markdown copy

Choose **File → Export Markdown** or search for **Export Markdown** in
the command palette. The suggested name adds ` - Export.md` to the
document's base name. Pick the format in the file dialog. Export uses a
snapshot, so you can keep typing. It leaves the original file, undo
history and unsaved edits alone.

Set defaults in **Settings → Markdown export**. The GFM options use
`-` for bullets and turn standalone checkboxes into task items.

| Format | Effect on Kern extensions |
|---|---|
| GFM with Kern extensions | Keeps checkboxes in headings and numbered lists, plus callout markers |
| Portable GFM | Replaces heading and numbered checkboxes with ☑ or ☐ and keeps the callout text in a quote |
| Lint GFM | Converts heading and numbered tasks to bullet tasks and keeps the callout text in a quote |
| Kern Markdown | Keeps bullet styles, marker spacing, standalone tasks and callouts |

Sequential numbering starts at the first number of each ordinary list.
A numbered task keeps its explicit number and ends that sequence.
Select **Keep typed numbers** to preserve irregular numbering.
Save, Save As and autosave always keep the original Markdown markers.

## Editing and navigation

| Shortcut | Action |
|---|---|
| `Ctrl+B` / `Ctrl+I` | Toggle bold / italic |
| `Ctrl+Shift+X` / `Ctrl+E` | Toggle strikethrough / inline code |
| `Ctrl+K` | Insert or edit a link |
| `Ctrl+Shift+I` | Insert a local image |
| `Ctrl+Shift+C` | Copy as Markdown, including hidden markers |
| `Ctrl+Shift+B` | Show or hide the heading sidebar |
| `F6` / `Shift+F6` | Move between the editor and the heading sidebar |
| `Ctrl+Shift+M` | Toggle Markdown source view |
| `Ctrl+Shift+R` | Reveal Markdown syntax at the caret or return to rendered editing |
| `Shift+Enter` | Start a new line in the same paragraph, list item or table cell |
| `Ctrl+Z` | Undo |
| `Ctrl+Y` / `Ctrl+Shift+Z` | Redo |
| `Ctrl+A` | Select all |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste |
| `Ctrl+Shift+V` | Paste as plain text |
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

Kern keeps Markdown hidden while you type. Choose **View → Reveal Syntax at
Caret** to inspect or edit the local Markdown. Kern remembers this preference
when you open another file. Select text on one or more lines and choose
**Format**. If the first selected text already has the style, Kern removes
that style across the selection. Otherwise it applies the style. Headings,
list markers, table separators and code blocks keep their structure.
One undo restores the whole selection. If Markdown can’t apply the style
without changing the text, Kern leaves the selection intact and briefly
shows “Text unchanged” in the status bar. With no selection, press a
shortcut before typing to start the style. Press it again to continue in
plain text.

Choose **View → Markdown Source** to see and edit every marker, link
destination and blank line in a monospaced font. In this view, Enter inserts
one newline, lists do not continue automatically and Copy includes the
selected Markdown. Switch back with the same shortcut. All three views share
one document and undo history. The view preference applies to open tabs and new sessions.

`Enter` starts a paragraph. The arrow keys cross each paragraph break in a
single step. Backspace at the start of a paragraph joins it to the preceding
one. In a list or quote, Enter continues the marker,
increments ordered numbers and starts new tasks unchecked. Press it on an
empty item to exit. In a code block it inserts one line break.

Use `Shift+Enter` to keep writing in the same paragraph. Kern saves a
backslash and a newline in rendered prose. In a list, it indents the next
line under the same item. A following `Enter` resumes the list. In a table,
`Shift+Enter` writes `<br>` and moves down inside that cell. Markdown apps
that disable inline HTML may show the tag. In code blocks and Markdown
Source, `Shift+Enter` inserts a literal newline.

In rendered lists, `Tab` nests the current or selected items under the
preceding item. `Shift+Tab` moves them back one level. At the top level
it removes the markers. Backspace at the start of an item works the same
way. Selecting prose along with list items leaves the prose alone.
To change a bullet to a number, type `1.` and a space at the start of
the item. Type a bullet such as `-` and a space to switch back.

Kern uses the parent's actual marker width. When a new numbered sublist
starts, its first number becomes 1. Other numbers stay as typed. With no
parent, Tab adds two spaces for bullets and tasks or three for numbers.
If the change would turn the list into code, Kern leaves it unchanged and
briefly explains why in the status bar. An empty nested marker with a
following space stays editable in Kern. Other Markdown readers can treat
it as text or a heading underline until you type the item body.

In Source view, Tab and Shift+Tab use the configured indentation width
across the selected lines. For Markdown structure, a tab advances to the
next multiple of four columns, including inside lists and quotes. A tab at
the beginning of a new block starts indented code. Saving preserves the
authored tabs.

In rendered view, word shortcuts skip hidden Markdown, including link
destinations. You can select a word even when only part of it is styled.
Images and formulas act as single objects. Word deletion stops at a cell
divider. Use Markdown Source to move through the underlying syntax.

Paragraphs beginning with a strong right-to-left character align to the
right. Arabic, Hebrew, numbers and Latin text can share a line. Left and
Right move the caret visually. Selection, copying, Backspace and Delete
follow the order of the text in the document. Table columns keep their
Markdown alignment.

Windows checks visible prose after you pause typing. Right-click an
underlined word, or put the caret in the word and press `Shift+F10`.
Choose a suggestion to apply it. `Ctrl+Z` undoes the change. Kern never
applies spelling corrections automatically. To turn off the underlines,
clear **Check spelling in prose (suggestions only)** under
**Settings → Editing**.

Kern uses installed Windows dictionaries and skips writing systems
without a matching dictionary. Checking pauses in Markdown Source,
during IME composition and when the selection starts in a code block.
Inline code, formulas, images and hidden link addresses are excluded.

In the rendered view, copying the entire document exports Markdown using
your export settings. For smaller selections, Copy and Cut offer visible
text and formatted HTML to other apps. Pasting into Kern keeps the
Markdown for images, diagrams, equations, links and inline formatting.
Cut and paste back at the same spot to restore the original source.
Each action has its own Undo step. Relative paths and reference links
still depend on the destination document.

Use **Copy as Markdown** for the exact selected source, including hidden
markers. A failed clipboard transfer leaves the selection in the document.

**Paste** uses Kern Markdown first. It can convert rich text (RTF) or HTML
from other apps into Markdown for bold, italics, strikethrough, inline code
and links. It falls back to Unicode text. Choose **Paste as Plain Text**
(`Ctrl+Shift+V`) to skip conversion. Both commands normalize line endings.
Find and Replace always use plain text.

Click a rendered task box or press Space at the checkbox to toggle it.
Kern recognizes standalone tasks
(`[ ] Pack`), list tasks (`- [x] Book` or `1. [ ] Call`) and heading tasks
(`## [ ] Trip`). A checked task appears dimmed and struck through. You can
start with `[] Pack`. The first check expands the shortcut to `[x] Pack`.
In hybrid mode the checkbox reappears as you leave the line.

Under **Settings → Editing**, choose between a checkbox alone (GFM) and
a bullet plus a checkbox (Kern). **Whole marker** lets you click the
bullet, number or intervening space as well as the box. You can turn off
checkboxes in headings and numbered lists independently. Their Markdown
will stay visible.

Start a quote with `> [!NOTE] Title` for a callout. Tip, Success, Warning,
Caution and Important work too. Continue the body with quoted lines.
Use a line containing just `>` between paragraphs in the same callout.
A blank line without the quote marker ends it. For a nested callout, keep
the same number of quote markers on the title, body and separator lines.

```markdown
> [!TIP] Before you start
> Save a copy.
>
> Keep it with your notes.
```

Kern preserves the original tag, capitalization and any `+` or `-` suffix in
your Markdown. It shows the entire body for either suffix.

Kern wraps long cells independently and aligns columns using the Markdown
delimiter row. In a rendered top-level table, Tab and Shift+Tab select the
next and previous cells. Home and End follow the current wrapped line.
Enter adds a row below the current one. Tab in the final cell adds a row at
the end. Switch to source view to edit column delimiters directly.

For wide tables, open **Settings** and choose **Editing**. Turn on **Scroll
wide tables horizontally** to keep the columns at their natural width.
Point at a table and use a horizontal wheel, a sideways touchpad gesture,
or hold Shift while scrolling vertically. You can also drag the bar under
the table. Each table scrolls independently. Moving the caret to another
cell brings it into view. Turn the setting off to wrap cells again.

### Code blocks

Add a language after the opening fence for syntax colors. Kern recognizes
common tags such as Rust, Swift, Python, JavaScript, TypeScript, C++, SQL,
SCSS, HTML and PowerShell. An unfamiliar tag gets basic colors for comments,
strings and numbers. Leave the tag blank for plain code.

Point at the block or place the caret inside it to show **Copy**. This
copies the whole code block as text, including lines outside the window.
Kern omits the fences, quote and list markers, and Markdown indentation.
It keeps indentation within the code. **Copied** appears for a second
after success. The selection stays where it was.

In a narrow window, hover over the shortened label or use `Shift+F10`
inside the code to read the full language name. Choose **Copy code** from
that menu to copy using the keyboard. To edit the fence itself, reveal
the Markdown or switch to Source view.

## Find and replace

| Shortcut | Action |
|---|---|
| `Ctrl+F` | Find (opens the strip and focuses the query) |
| `Ctrl+H` | Find and replace |
| `F3` / `Shift+F3` | Next / previous match, even after closing Find |
| `Ctrl+F3` / `Ctrl+Shift+F3` | Search forward / backward for the selected text |
| `Enter` / `Shift+Enter` | Next / previous match (wraps) - in the query field |
| `Enter` | In the replacement field: replace the current match |
| `Tab` | Switch between the query and replacement fields |
| `Alt+R` | Replace the current match |
| `Alt+A` | Replace all (one undo step) |

Select text before opening Find or Replace to use it as the query. Each tab
remembers its last query until you close the document.

The native Find and Replace fields support mouse selection, clipboard,
undo and IME input. Find ignores case and accents, so `cafe` also matches
`Café` and `CAFÉ`. The rendered view searches what you read, including phrases
across formatting. Switch to Markdown Source to search marker characters
or link destinations. The first match is selected as you type.
Use **Previous** and **Next** to visit
matches. **Replace** changes one match and **Replace all** changes all
matches in a single undo step. Narrow windows hide the buttons to keep
the text fields usable. The shortcuts still work.

Press `Escape` to close the strip. The current match stays selected so you
can edit it immediately. Press `F3` to continue from that selection.

### Heading sidebar

The left sidebar appears when your document has headings. Drag its edge
to resize it. Click a heading, or press `F6`, choose a row with the arrow
keys and press `Enter`. Kern moves the caret to the heading text. Press
`Esc` to return to the document without jumping. A screen reader can also
select a row in **Headings** to jump directly to it. If you insert a
heading above the selected one, the highlight follows the heading and
the caret stays at your edit. The sidebar works in rendered, caret-reveal
and source views. **View → Heading Sidebar** remembers your choice across
launches.

## Pickers: quick open, outline, command palette

| Shortcut | Action |
|---|---|
| `Ctrl+P` | Quick Open in the current file's folder |
| `Ctrl+Shift+O` | Outline: the document's headings |
| `Ctrl+Shift+P` | Command palette: the command registry with shortcuts |

**File → Quick Open** opens the Windows file chooser beside the active
document. For an untitled tab, Windows chooses the starting folder. Choose
one file to open it or press `Escape` to keep editing.

In the command palette, choose **Open recent file** to filter the files
Kern remembers by name or folder. The list skips unavailable paths.
Use **Clear recent files** to forget them.

In the outline, recent files and command palette, type to filter, move with `Up`/`Down`
or `PageUp`/`PageDown`, press `Enter` to accept or `Escape` to close.
Click a row to select it, click it again or double-click to accept,
click outside the list to close, or use the wheel to scroll.

When you use an input method (IME), the filter underlines text while you
compose. Results change when you confirm the text. Cancelling composition
keeps the previous filter. Switching lists or closing the filter discards
any unfinished input. Backspace removes one visible character. In a long
filter the ellipsis hides the beginning so the latest input stays visible.
Kern uses the full filter to match the results.

## Command palette

Use the palette for file, navigation, view and window commands, including
`Quit` and `Clear recent files`. Clipboard and formatting actions are available
through the **Edit** and **Format** menus and their shortcuts.

## Settings

| Shortcut | Action |
|---|---|
| `Ctrl+,` | Open Settings |
| `Ctrl+=` / `Ctrl+-` | Zoom in or out by one pixel |
| `Ctrl+0` | Reset zoom to 16 pixels |
| `Ctrl+Shift+F` | Choose a document font |
| `Tab` / `Shift+Tab` | Move through settings controls |
| `Escape` | Close Settings |

Zoom affects the document. The status bar, Find fields and pickers use
the Windows interface font at the current display scale.

Hold Ctrl and roll the mouse wheel to zoom. The plus and minus keys on
the numeric keypad also work with Ctrl. Choose Font uses the Windows font
dialog. Body text and headings use the selected family. Source view and
code keep their monospace font.

Under **Appearance**, select **System default** in Font family to use the
Font design setting. System uses Segoe UI. Serif and Monospaced prefer
Georgia and Consolas. Rounded tries installed rounded fonts and falls back
to Segoe UI if none are available. Choose or type a specific font family
to override the design. Kern remembers unavailable families and uses the
design until that font is available.

Choose **Centered** under Editor width to limit the text column.
The slider adjusts its maximum width from 560 to 1,400 logical pixels.
Kern remembers your preferred width when you switch to full width.

**Editing** includes the Markdown view, tab stops, task controls, table overflow,
spelling and autosave. The view setting applies to open documents and future sessions.
Changes apply immediately. Click **Done** or press Escape to close.
**Restore defaults** resets preferences and keeps the recent file list.

### Color themes

Open **View → Color Theme** to pick a theme by name. **System** follows
the Windows application colors, including contrast themes. There are
29 presets shared with Mac Kern and three original Windows choices.
Changing the theme in one document updates the other tabs and windows.

To use a custom theme, choose **Import Theme JSON…** and pick a UTF-8 file
of at most 64,000 bytes. Kern stores the settings locally. The file can
then move or be removed. Selecting **Custom** later restores the colors.
Font overrides apply once, on import. **Clear custom** removes the stored
theme and keeps your current font. If the imported theme is active,
clearing it also selects the System theme.

```json
{
  "name": "Cobalt",
  "appearance": "light",
  "textColor": "#183386",
  "linkColor": "#6760db",
  "codeBlockBackground": "#ddedff",
  "codeBlockStroke": "#18338655",
  "inlineCodeBackground": "#eef4ff",
  "fontFamily": "Segoe UI",
  "fontSize": 18
}
```

Include at least one color, font family or font size. Use six-digit RGB
or eight-digit RGBA colors. Choose `system`, `light` or `dark` for the
base appearance and a font size from 10 to 36.

## Links

Select text and press `Ctrl+K` to make a link. Inside a link you can
change the address or remove the link while keeping its label. Editing
a reference creates an inline link for that occurrence and leaves its
shared definition intact. Link edits work on one line.

Press `Ctrl+Shift+I` to choose a local image and edit its alternative
text. Kern uses a relative path for images inside the document folder.
You can use `Ctrl+K` on an image to edit its description or path.

Save the document before previewing local images. Use a relative path
to an image in the same folder or one of its subfolders. Absolute paths,
file URLs and links that lead outside the folder stay in the Markdown.
Kern shows their alternative text without loading the image.

Web previews are off by default. To display HTTPS images, open
**Settings → Attachments** and turn on **Load images from the web**.
This setting applies to every window. The image host receives a request
when the image comes into view. Kern skips HTTP images and redirects
to HTTP. Switch the setting off to remove downloaded images from the
editor and prevent further requests. The original links stay in the
Markdown.

`Ctrl+click` a table-of-contents link such as `[Plans](#travel-plans)` to jump
to the **Travel plans** heading. As on Mac, **Team_Notes — Plan** becomes
`#teamnotes-plan`. Duplicate headings use suffixes such as `-1` and `-2`.
If no Mac spelling matches, Kern tries the spelling used by older Windows
builds, including underscores and repeated hyphens. This keeps old links
working without rewriting them. A link to `#` jumps to the top. A missing
heading leaves the caret in place and shows a message.

In a saved document, `Ctrl+click` a relative Markdown or text link like
[Display limits](LIMITATIONS.md#markdown-display) to open it in a tab.
Kern uses the current
contents of a tab that’s already open, including unsaved edits. The file
must be inside the document’s folder or a subfolder. Supported endings
are `.md`, `.markdown`, `.mdown`, `.mkd`, `.txt` and `.text`.

`notes.md` is a local name. Kern opens `example.com` and
`example.com/guide.md` over HTTPS. Use `./example.com/guide.md` to name a
local folder with dots. If a bare name already exists beside the document,
use an explicit web address like `https://example.com` to visit the site.

Only `http`, `https` and `mailto` go to an external app. Kern leaves other
local files, absolute paths, `file:` and `javascript:` links unopened. A
plain click places the caret.

## Equations

Use `$x^2$` for inline math. For a centered equation, put each `$$` delimiter
on its own line. Use `\\` inside an expression to start another row.

```markdown
$$
\begin{aligned} a &= b + c \\ x &= \sqrt{y} \end{aligned}
$$
```

Kern displays common LaTeX commands as Unicode. Long equations wrap to fit
the text column, including inside tables. The caret steps over a rendered
formula as one object. Use Markdown Source or Reveal Syntax at Caret to
edit its LaTeX. Saving preserves the original expression.

In rendered view, Find looks for the symbols on screen. For example,
`\frac{a}{bc}` appears as `(a)⁄(bc)`. Replacing `bc` with `d` updates the
formula to `\frac{a}{d}`. To search for commands such as `\frac`, switch
to Markdown Source. Use that view if you want to change the operators or
parentheses that Kern adds for display.

## Diagrams

Use **Settings → Attachments → Mermaid diagrams** to switch renderers.
**Rich** draws native flowcharts and sequence diagrams. **ASCII** uses
monospace text. **Auto** chooses text for complex diagrams. Other Mermaid
families display their source. Choose **View → Markdown Source** to edit
the fence directly. All views keep the same file and undo history.

**Official External (cached)** keeps the native preview visible while
Mermaid CLI renders the diagram. Enter `mmdc` or a trusted command in
**CLI command**. Use double quotes around a path that includes spaces.
**Puppeteer JSON** accepts an optional configuration file path. With a
blank command, **Allow npx** lets Node download and run Mermaid CLI.
This option starts off unchecked. No external renderer runs in other modes.

Kern sends the diagram body to the configured program in a temporary
file. It reuses successful renders in
`%LOCALAPPDATA%\Kern\OfficialMermaidRenderer`. **Clear cache** removes
saved diagram PNGs. Open previews remain visible. The default renderer
timeout is 30 seconds. Use `KERN_OFFICIAL_MERMAID_RENDERER_COMMAND` to override the command,
`KERN_OFFICIAL_MERMAID_PUPPETEER_CONFIG_FILE` for the JSON file and
`KERN_OFFICIAL_MERMAID_CACHE_DIR` for the cache folder.

## Mouse

Click to place the caret, drag to select, or `Shift+click` to extend.
Double-click selects a word. Triple-click selects a whole line including
its wrapped rows. Drag or `Shift+click` after either gesture to extend
by whole words or lines. Hold the pointer above or below the editor
while dragging to keep scrolling.

Right-click for editing and formatting commands. Right-clicking inside
selected text keeps the selection. Use the wheel or drag the scrollbar
thumb to scroll. Kern follows the Windows mouse wheel settings for
lines, whole pages and horizontal character counts. A wheel over an open
picker moves through results. Click a picker row to select it. Click
inside either search field to edit at that position.

## When something goes wrong

The release build has no console, so a panic is reported instead of
disappearing: a message box shows it, and the details are appended to

- `%LOCALAPPDATA%\Kern\panic.log` (set `KERN_PANIC_LOG` to override the path).

Each record carries the Kern version, process id, thread and Unix time, so
several crashes can be told apart. Set `RUST_BACKTRACE=1` before launching to
include a backtrace in the record. Only panics are reported this way: an abort,
a stack overflow or an access violation still terminates the process without a
box. Include the log file (and what you did) in a bug report.

## Accessibility

The insertion point uses the Windows caret width. It stays steady as you
type and follows the Windows blink setting when you pause. The command,
heading and recent-file filters each show their own insertion point.

Windows UI Automation reads the Markdown source, including hidden syntax.
A screen reader or other client can query the caret and visible text,
select a range and scroll it into view. Selecting an empty range moves the
caret. Scrolling preserves the selection.

In rendered view, each visible task checkbox exposes its label, checked
state and the source range of its marker. A client can use **Toggle** to
check or uncheck it. The selection stays on the same text. Use **Ctrl+Z**
to undo. Scroll a task into view before requesting its checkbox. Source
mode exposes the literal Markdown.

When a code block's **Copy** button is visible, a client can read its
language, locate the block's source range and invoke the button. The
button reports **Copied** after a successful copy.

A client can also replace the entire document through the Value pattern.
Kern handles this as one edit. Use **Ctrl+Z** to undo or **Ctrl+Y** to redo.
The same Save and autosave settings apply as when you type.

With the command palette, outline or recent files open, the filter and
results appear as an edit control and a list. A client can read or set the
filter, select a result, scroll to it and invoke it with the same effect as
`Enter`. Headings expose their nesting level and commands expose their
shortcuts. The document stays readable while the picker owns input.

## Known limitations

Kern uses DirectWrite with a GDI fallback
and supports local and opt-in web images (PNG, JPEG, BMP, GIF and TIFF), Unicode math and native Mermaid diagrams.
Other image formats use placeholders. Unsupported diagrams remain editable
code. For rendering limits, keyboard layouts and testing scope, see
[Windows limitations](LIMITATIONS.md).
