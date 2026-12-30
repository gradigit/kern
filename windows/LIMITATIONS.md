# Kern for Windows — scope and limitations

The Windows editor opens local Markdown files in tabs and windows. It saves
source, including syntax hidden in the rendered view. See the
[usage guide](USAGE.md) for shortcuts, installation and file handling.

## Markdown display

- **Formatting and blocks.** Headings, quotes, list markers, task boxes,
  rules, tables and fenced code have native presentation. Tables with consistent
  separators wrap within columns by default. Large wrapped tables use
  equal widths across pages. With horizontal scrolling enabled, column
  widths can expand as more rows or images load. Irregular rows can fall
  back to editable Markdown. In wrap mode this can also happen for more
  than 64 separators or insufficient space for an indivisible character.
  Top-level grids support keyboard navigation and row insertion. Code
  colors use a lightweight lexer. Multiline comments and strings can
  continue across pages. A delimiter or identifier split within a very
  long line, or language-specific syntax, may receive the wrong color.
  Callouts can span quoted paragraphs and keep their fold markers
  without collapsing text. As with other block quotes, a line without a
  quote marker can continue the same paragraph. Standalone and heading
  checkboxes can appear literally in other editors. For single constructs longer than 32,768
  Unicode scalar values, layout works in pages that share Markdown syntax.
  A long physical line may wrap earlier at a page boundary. The saved
  Markdown and hard-line navigation keep their original line boundaries.
- **Images.** PNG, JPEG, GIF, BMP and TIFF previews require a relative
  path inside the document folder or an HTTPS URL. Web previews are
  off by default. See [Links and images](USAGE.md#links). GIF and TIFF
  show the first frame. The editor honors camera orientation in JPEG
  and TIFF files. UNC and device paths remain unsupported.
  Local files can be up to 64 MiB and web responses up to 20 MiB.
  Each source frame can be up to 40 million pixels and 12,000 pixels
  on either axis. Unsupported images show their alternative text.
  Images fit the column and a height of 420 logical pixels. The width
  limit is 760 logical pixels for local images and 560 for web images.
  Each document caches up to 128 MiB of decoded images. Windows can
  retain another 32 MiB of display pixels. A replaced file with identical
  metadata may need to be reopened.
- **Math.** Kern approximates common LaTeX using Unicode. For example,
  `\frac{a}{bc}` displays as `(a)⁄(bc)` and `\sqrt{xy}` as `√(xy)`. There are no
  stacked fractions or TeX typesetting. Standalone [equations](USAGE.md#equations)
  support multiple rows. Large formulas wrap without a length cutoff.
  Unknown commands remain literal. Glyph coverage depends on installed
  fonts. The Markdown retains the full formula.
- **Mermaid.** Native flowcharts support TD/TB, BT, LR and RL directions,
  basic shapes and labeled connectors. Sequence diagrams show participants,
  aliases, replies and self-messages. Rich diagrams draw at most 64 nodes and
  128 edges. Groups, notes and styles may be omitted. Other diagram families
  use source panels. Invalid flowcharts and very long fences can remain code.
  The ASCII and Auto views can use a list of connections when the diagram
  would not fit. Dense graphs can shorten labels. Use Markdown Source to
  edit the full original. Official External requires a configured command
  or opt-in npx and a working browser for Mermaid CLI. A failed render
  keeps the native preview. See [Diagrams](USAGE.md#diagrams).
- **Text direction.** The editor resolves direction for each hard line or
  table cell. A page boundary within an exceptionally long physical line
  starts a new direction context. Formatting changes can break cursive
  joining across runs. The interface and table column order stay left to right.

## Files and desktop integration

- **Windows.** Tabs can be detached into new windows. There are no
  split views. Opening a file again in one process selects the existing
  tab. Separate launches have independent documents by default. With
  background mode enabled, launches for the same profile open in the
  running instance. Moving a portable copy can leave an outdated sign-in
  shortcut. The outline is
  available in a resizable sidebar and a picker. DirectWrite supports the Windows font chooser for the body
  family and size. The GDI fallback keeps its fixed-width family.
  Themes apply to the document, sidebar and editor overlays. Windows
  supplies the menu, tab, scrollbar and common dialog styling.
- **Saving.** Background checks use file size and timestamps. Changes
  that preserve all three values can require a manual reload. The editor
  waits for two matching samples before reloading a clean document. Large
  replacements over 128 MiB, repaired text, and conflicting local edits
  require a decision. Autosave is optional. Both save paths compare the
  saved bytes with the file before replacing it. Another writer can still
  act between the check and replacement. Atomic replacement can break
  hard links. Use Save As to keep both versions. Windows replacements
  require permission to create a temporary recovery folder beside the
  file. A crash or a cleanup failure can leave this folder behind. If
  both replacement and restoration fail, Kern reports the original's
  recovery path. Windows may be unable to preserve all file permissions
  or attributes.
- **Encoding.** UTF-16 detection needs a BOM. Ambiguous bytes fall back
  to Latin-1. Open only text files. After an edit, mixed line endings can
  normalize, repaired text can replace invalid input and Latin-1 can upgrade
  to UTF-8. A clean save preserves the original bytes.
- **Accessibility.** UI Automation exposes the Markdown source in all
  views. A client can move the caret, select one range, scroll, query
  visible bounds, hit test or replace the full value in one undo step.
  Rendered task checkboxes and code Copy buttons are available while
  visible. Clients can scroll their source ranges into view first.
  The app-drawn pickers expose their filter and list through UI Automation.
  Settings uses native Windows controls. On Windows 11 build 22631 a
  separate client received `0x80040205` for both `GetText(-1)` and Value
  on a 38 MB document. The same client retrieved all 37,811,939 UTF-16
  units correctly by reading successive ranges of up to 1,048,576
  characters. For large files, clients should use bounded Text ranges.
  A client subscribed to Value changes requests full before and after
  values on each edit. Narrator and NVDA sessions still need testing.
- **Clipboard.** Kern transfers the selected Markdown for attachments.
  It does not copy image files or definitions outside the selection.
  Rich paste recognizes common inline attributes in RTF and HTML.
  HTML uses tags and inline styles. External stylesheets,
  embedded objects and page layout do not transfer. For unusual formatting
  or literal punctuation, use **Paste as Plain Text**.
- **Spelling.** Installed Windows dictionaries determine the available
  suggestions. Kern prefers the keyboard locale, then the user's locale,
  when Windows offers multiple dialects of a language. A word accepted by
  any checked language with the same writing system stays unmarked.
  Kern skips corrections spanning hidden Markdown delimiters. It checks
  the visible page and can skip partial words at its edges.
- **Input and DPI.** A Windows test composed and committed Korean text
  using a private input context. The native font and selection tests send
  DPI changes at 100%, 150% and 200%. The two physical displays tested
  both ran at 100%. Physical keyboard candidate selection, mid-composition
  keyboard switching and moving between displays at different scale factors
  still need manual testing.
- **Distribution.** The portable ZIP and per-user Setup builds are
  unsigned. Windows may ask for confirmation. There is no automatic
  updater or Microsoft Store package.

## Performance

Results from the layout and parser harnesses describe those layers.
They do not measure the Windows app's input-to-paint latency. Earlier
benchmark packets in the repository have different gate outcomes and
incomplete source provenance. This build makes no comparative speed claim.
For large documents, Kern lays out nearby pages as you scroll. Scrollbar
size and position can adjust as estimates become exact. Switching views
can retain a second layout until the next edit. In Source mode the heading
sidebar also keeps a Markdown index up to date as you type. Structural edits,
reference-definition changes and accessibility text snapshots can require
work across the whole document.
