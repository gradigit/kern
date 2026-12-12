# KU-win-037 refinement ideas - after panic visibility, docs truth and the Custom fallback

Advisory brainstorm for what follows the panic hook, the tracked Windows docs, the packaging
truth fix and the `ThemeChoice::Custom` fallback. Nothing here is committed scope. Line numbers
are from the tree at the time of reading, where `build/report.md` says KU-win-037 is complete
while `.swarm/program.md` still says "in progress" and the 037 files are uncommitted - the
program-state update and the commit are pending, exactly like 036 a unit ago.

Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

Paths are relative to the repository root.

---

## 0. Facts found while reading (they shape every section below)

1. **037 is finished but not landed.** `windows/` gates are green in
   `.swarm/units/KU-win-037/build/report.md` (1,165 tests), but `git status` shows the 037 files
   uncommitted, `.swarm/program.md:61` says "in progress", and `wiki/windows-rewrite.md` ends at
   KU-win-036 (line 117) with no 037 entry. Landing is pending, not done.
2. **The Win32 host has still never run on Windows** (`windows/BRING-UP.md:4-7`,
   `windows/README.windows.md:11-16`). Windows CI (`.github/workflows/windows.yml`) runs fmt,
   clippy, the headless tests, the GNU check, a release build and the packaging script on
   `windows-latest` - it never launches the GUI. CI green is not "it has run".
3. **Panic visibility is real in the code now**: `win32::run` installs the hook before creating
   the window (`windows/crates/kern-shell/src/win32.rs:110-127`), the display is `MessageBoxW`,
   the log is `%LOCALAPPDATA%\Kern\panic.log` with `KERN_PANIC_LOG` as override. Path selection,
   record format, append and idempotency are headless-tested; the message box and the actual log
   file are type-checked only (`build/report.md` "Headless vs type-checked").
4. **The latency log is still the only host timing instrument**: opt-in `KERN_LATENCY_LOG`,
   phases Event/Open/Edit/Layout/Find/Decoration/Save
   (`windows/crates/kern-shell/src/latency.rs:66-106`); GDI paint and present are not
   instrumented (`windows/BRING-UP.md:297-318`).
5. **New document is still missing**: no `Ctrl+N`, no `Action::New`, no `Event::New`, no
   `Discard::New` anywhere under `windows/crates/kern-shell` (grep), and
   `windows/BRING-UP.md:326` lists it as a limitation. It is the only remaining gap that changes
   the document lifecycle.
6. **The theme fallback is honest, the feature is still absent**: the sheet cycles three
   built-ins only (`windows/crates/kern-shell/src/settings_sheet.rs:35-39`); `Custom` can only
   come from a hand-edited config; no palette editor and no color persistence exist. With no
   host palette it paints Dark and says `Custom (not installed, using Dark)`
   (`settings_sheet.rs:186-190`, `windows/crates/kern-shell/src/theme.rs:201-227`).
7. **What 037 consolidated**: `windows/README.windows.md` (new), `windows/USAGE.md` (new tracked
   file), packaging stages both plus LICENSE and no macOS README, BRING-UP refreshed. **What it
   did not**: no separate known-limitations page, no release notes, no v1 checklist file - and
   `.github/workflows/windows.yml:57-59` still describes the zip as "LICENSE, README.md and
   USAGE.md" (stale name; the workflow is outside 037's scope).
8. **The rest of the limitation list is unchanged** (`windows/BRING-UP.md:320-343`): find fields
   keyboard-only, no hover, no UIA/accessibility tree, image/math/Mermaid placeholders, no
   installer or signing, one document per window, no menu bar.
9. **DirectWrite is still only the 035 pure half**: no `dwrite.rs`, no recorder.
   `.swarm/program.md:14` names DirectWrite/Direct2D as a non-negotiable, while BRING-UP declares
   GDI the v1 renderer (as a limitation). The contradiction is explicit and unresolved.
10. **The settings sheet still swallows every mouse event** (`windows/crates/kern-shell/src/app.rs:4464-4472`
    and `4482-4506`): sheet mouse is a gap, not a bug, and 037 changed nothing there.

---

## 1. What is genuinely left before v1

| Gap | State today | Call |
|---|---|---|
| New document command | Missing: no `Ctrl+N`, `Event::New`, `Discard::New`, palette row | **Recommend** - the one cheap lifecycle feature left |
| Settings-sheet mouse | The sheet captures all mouse/wheel; rows are not clickable | **Option** - after New; cheap with the 036 pattern |
| Custom palette editor | No editor, no color storage; `Custom` only by hand-editing config | **Reject for v1** - declare built-ins only; decide normalize vs keep |
| Hover highlight | No move events unless a button is captured; no hover state in paint | **Option** - defer until after bring-up |
| Find-strip mouse editing | Fields keyboard-only; there is no caret or selection even from the keyboard | **Option** - defer; it is a text-field unit, and the session should decide |
| DirectWrite COM adapter | Pure half only (035) | **Reject now** - wait for a session that can record (section 3) |
| Images / math / Mermaid | Painted as widget placeholders | **Reject for v1** - whole rendering subsystems, already declared |
| Accessibility (UIA) | None; everything is custom-painted | **Open** - requires an explicit product decision, see below |
| Installer / signing | Portable zip only; SmartScreen warns | **Reject for v1** - documented limitation |

The point of the 037 docs work is visible here: every row except New is already an honest,
documented limitation. Adding features now mostly adds unverified Windows surface - and the only
thing that can verify any of it is the first Windows session, which is not on this list because
it is not a unit.

### 1.1 New document - still the one to do

036's design (`KU-win-036/refinement/ideas.md` section 1.1) still applies unchanged; 036 and 037
touched none of its pieces. The short state:

- `ShellAction::New` + `Ctrl+N`, `Action::New` + a `COMMANDS` row (the palette is the menu).
- `Event::New`, a `Discard::New` answered by the host, and a document-install path that takes
  `Option<PathBuf>` so New never enters the recents list and keeps the title `Untitled`.
- The open decisions are the same and should be made with tests, not by accident: pending save
  when New replaces a document mid-write, recents, modal routing under the sheet/picker/find, and
  undo never reaching the old text.

### 1.2 Accessibility - the one item that needs a decision, not code

`windows/BRING-UP.md:337` says there is no UIA tree. For a fully custom-painted surface there is
no cheap partial: a screen reader sees a window with no text. Either the program accepts that
for v1 (and says so in the README, not only the developer checklist) or accessibility becomes a
large unit. **Recommend**: accept post-v1 explicitly, because nothing in the current architecture
gets there cheaply, and do not let it sit as an unowned "maybe".

---

## 2. Consolidate or keep building?

**Verdict: 037 was the consolidation. More documents now would be motion, not progress.**
**Recommend** - with one small artifact and the pending housekeeping.

Checked against the four named items:

- **Final Windows app README** - done: `windows/README.windows.md` exists and is packaged.
- **Release notes** - **Reject until a release exists**. There is no tagged Windows release;
  `.swarm/program.md`'s unit table is the changelog until then (036 said the same). A
  `windows/RELEASE-NOTES.md` at the first tag is a one-hour job later.
- **Known-limitations page** - **Reject a second copy**. BRING-UP is the v1 contract and
  `windows/USAGE.md:128-133` already links to it. Two lists drift; if discoverability is the
  worry, add an anchor and link, not a new file.
- **v1 checklist** - **Recommend the missing half**: a triage table, one row per BRING-UP
  limitation, each either "accepted for v1" with a reason or "fix before v1". The checklist
  already exists implicitly in BRING-UP's "What shipped" + "Known limitations"; what no file says
  is which limitations v1 accepts. That is the decision the session needs.

Actually pending, and cheaper than any new doc: land 036/037 (commit, `program.md` state), add the
036 and 037 lines to `wiki/windows-rewrite.md`, and fix the stale CI comment
(`.github/workflows/windows.yml:57-59`). Those are errands, not a unit.

### 2.1 What "finished" means honestly, given the host constraint

CI on `windows-latest` runs the headless suite and packages the exe; it never opens a window.
So no amount of Linux or CI work can turn "the host has never run" into "v1". Proposed definition:

1. Every "What shipped" bullet in BRING-UP observed working on a real Windows 10/11 x64
   machine, or fixed and re-observed.
2. Every known limitation triaged: accepted for v1 with a reason, or removed by a unit.
3. The portable zip launches, edits and saves on a clean machine; the smoke script passes there.
4. The docs match the binary (README, USAGE, BRING-UP; release notes at the first release).
5. No open P0/P1 from the session.
6. Explicitly **not** required: DirectWrite/D2D, images/math/Mermaid, tabs or split view, UIA,
   an installer or signing, and Windows performance claims.

"Finished" is a claim about a machine nobody here has touched. Until then, the honest word is
"bring-up ready", which is what the README already says.

---

## 3. The DirectWrite COM adapter: now or after recorded goldens?

**Verdict: wait for a session that can record.** **Recommend**. Nothing changed since 036:
there is still no `dwrite.rs` and no recorder, and 037 did not touch this area.

- Writing a large block of unsafe COM now bakes unverified guesses (cluster order, RTL levels,
  trailing clusters, fallback families, HRESULT paths) into code that looks finished - and it
  would be debugged on top of a Win32 host that has never run.
- The session's scarce hours belong to the host, not a new renderer; GDI is the declared v1
  renderer in BRING-UP.
- The `program.md` non-negotiable ("DirectWrite shaping, Direct2D/D3D rendering") and BRING-UP's
  GDI v1 need an **explicit program decision** before a DWrite unit exists. Do not resolve it by
  writing code.

**The middle path, if anything is done now** (unchanged from 036 but still the right order):

1. `RecordingMetrics<M>` in the layout testkit, recording `(style, text)`, clusters, breaks,
   families, verticals.
2. A v3 replay schema keyed by `(style, text)`, with provenance (`recorded | synthetic`), font
   metadata and a raw-on-error slot.
3. The capture corpus list (kerning, ligatures, combining, emoji, CJK, RTL, tabs, NBSP, empty,
   long ASCII in each style).
4. "Record metrics" as a bring-up checklist step.

**The inversion still holds**: the recorder's first Windows consumer should be `GdiMetrics`, not
DWrite. Recording Consolas at 96 and 144 DPI gives the first true golden, validates the recorder
end to end, and checks the mock assumptions behind every headless test - with no COM. The DWrite
adapter is then written *during* a session, where it can run and be recorded immediately.

---

## 4. The first Windows session: what the panic hook and latency log unlock

### 4.1 New since 036

**Panic hook - probe it first, before any real work.** **Recommend**. The hook exists, but there
is no way to trigger a panic on purpose, so today the first real crash is the test. Add an opt-in
probe (e.g. `KERN_PANIC_PROBE=1`, or a hidden `--panic-probe`) that panics once after the first
paint. One minute then verifies:

- the message box shows the location, the message and the log path;
- `%LOCALAPPDATA%\Kern\panic.log` gains exactly one record; a second probe appends (no truncate);
- `KERN_PANIC_LOG` redirects the file;
- pointing `KERN_PANIC_LOG` at an unwritable path shows the write error in the box, not silence.

**Decide the automation hazard before CI ever launches the exe.** The box is modal: in a scripted
or CI smoke run a panic becomes a *hang*, not a failure. Either add a non-interactive mode
(`KERN_PANIC_NO_UI=1`, log only - **Recommend**), or have automation kill the process after N
seconds and fail if the panic log grew. This is cheap now and painful to discover later.

**Open behavior**: the hook shows the report but does not terminate. On the UI thread the
`extern "system"` boundary aborts the process anyway; a panic on another thread would show the
box and keep running. Decide whether the hook should abort after display, or document that it
does not.

**Latency log - use it, do not benchmark with it.** During the editing matrix (not as a number
for a claim), run with `KERN_LATENCY_LOG` set and verify the header/columns/phases appear, that
`Get-Item` shows bytes before trusting it, and that the `event` rows enclose the phase rows. One
open of the 3.8 MB fixture, one find query, one save is enough to prove the probe works; keep the
CSV in each issue folder. Headless benchmark numbers from this machine are still not Windows
claims (`windows/benchmarks/README.md`).

### 4.2 Order

036's risk-ordered table stands. The only insertions:

1. Build, link, launch, first paint - **then immediately the panic probe** (4.1), before any
   editing, so every later surprise is captured instead of vanishing.
2. Basic editing, with the latency log on for the open and a couple of edits.
3. Mouse in the editor, then 036's overlay mouse on all three pages.
4. Record GdiMetrics at 96 and 144 DPI (if the recorder unit landed).
5. File lifecycle (hashes before/after), find/replace, pickers, settings, links, DPI, IME,
   packaging, benchmarks - as in BRING-UP.

### 4.3 What not to validate there

Performance claims, Markdown conformance (the headless spec lane covers it), DirectWrite/D2D,
and IME if no CJK input method is available - mark it unvalidated, not passed.

---

## 5. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **New document** | 3 | 1 | 1 | 1.5 | Last cheap feature; fully testable headless; removes a limitation |
| 2 | **Panic probe + automation policy** (probe trigger, no-UI mode, smoke-in-CI decision) | 2.5 | 1 | 0.75 | 1.43 | Makes 037's hook verifiable and shortens the session |
| 3 | **Recorder + replay v3** (pure DWrite prep) | 2 | 1.5 | 0.5 | 1.0 | Turns the first session into golden capture |
| 4 | **Settings-sheet mouse** | 1.5 | 1 | 0.5 | 1.0 | 036's pattern; `SheetPaint` has the geometry |
| 5 | **Hover highlight** | 1 | 1.5 | 0.5 | 0.5 | Host plumbing dominates |
| 6 | **Find/overlay text-field model** (caret, selection, scroll) | 2 | 2.5 | 1.5 | 0.5 | Bigger than "mouse editing"; defer |
| 7 | **DWrite COM adapter** (type-checked only) | 3 | 3 | 2.5 | 0.55 | Better written during a recorded session |
| 8 | **Custom palette editor + persistence** | 1.5 | 3 | 1.5 | 0.33 | Declare built-ins instead |
| - | **First Windows session** (host) | 5 | 3 | 3 | 0.83 | **#1 whenever a host exists** |

The two I would pick now:

1. **New document** - the only remaining feature that removes a limitation instead of adding
   one, and it is fully verifiable on this host.
2. **Panic probe + automation policy** - it is small, it directly cashes in 037's work, and it
   decides whether CI can ever launch the GUI. Without it the panic hook stays unverified until
   something crashes.

Swap rules: a Windows session within the horizon -> **session prep** (probe, recorder, checklist)
replaces both; a DWrite mandate -> **recorder + replay v3** replaces #2; a user asking for mouse
in the find fields -> the text-field unit moves above the sheet mouse.

---

## 6. Open questions

1. When is the first Windows session, on what hardware, with which IME and monitors? Every
   ranking above changes the moment that date exists.
2. Is DirectWrite/D2D a v1 gate (program.md's non-negotiable) or post-v1 quality work
   (BRING-UP's GDI v1)? Decide before any DWrite unit.
3. Should the panic hook abort after showing the box, or let the process continue?
4. Should Windows CI launch the GUI at all (smoke + panic-log assertion), or stay package-only?
5. Accessibility: explicitly post-v1, or a v1 requirement? If v1, it needs its own program.
6. `ThemeChoice::Custom`: keep as a hand-editable honest fallback, normalize it away on load, or
   remove it? 037 made it honest; the product decision is still open.
7. Do the find/overlay fields get a caret and selection before or after bring-up - and does the
   session decide?
8. Where do release notes live at the first Windows release?
