# KU-win-038 refinement ideas - after New document

Advisory brainstorm for what follows KU-win-038 (New document: Ctrl+N, palette row, the shared
save/discard/cancel prompt, a full editor reset). Nothing here is committed scope. Line numbers
are from the tree at the time of reading: 038 is committed (`8c9248f`), accepted on gates, with
independent review still pending, and the Win32 host has still never run on Windows.

Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

Paths are relative to the repository root.

---

## 0. Facts found while reading (they shape every section below)

1. **038 is landed and green, review pending.** `.swarm/units/KU-win-038/reconciliation.md`
   says "ACCEPTED ON GATES (independent review pending)" and `.swarm/program.md:62` says
   "accepted on gates (review pending)". The commit is `8c9248f`, 1,185 tests.
2. **The docs drifted the moment New landed.** `windows/USAGE.md:23` documents Ctrl+N, but
   `windows/BRING-UP.md:326` still says `No "new document" command`, and BRING-UP's "What
   shipped" list (lines 12-39) does not mention New either.
3. **The wiki is one unit behind.** `wiki/windows-rewrite.md` ends at KU-win-037 (line 119);
   `wiki/log.md` already has the 038 entry.
4. **The host has never run, and CI still never launches it.** BRING-UP lines 3-7 and
   `windows/README.windows.md:11-16` say so; `.github/workflows/windows.yml` runs fmt, clippy,
   the headless tests (excluding `kern-bench`), the GNU check, a release build and packaging -
   it never starts the exe.
5. **The settings sheet swallows all mouse input.** `modal_target`
   (`windows/crates/kern-shell/src/app.rs:4607`) routes mouse, wheel and scrollbar events to the
   sheet, and the sheet layer handles only keys (`app.rs:1637-1665`). `SheetRowPaint` already
   carries each row's `y` and `height` (`windows/crates/kern-shell/src/paint.rs:400-413`), so a
   row hit test is geometry the paint already computes.
6. **Hover does not exist.** `WM_MOUSEMOVE` (`windows/crates/kern-shell/src/win32.rs:488`)
   forwards only a drag while the window holds capture; there is no `TrackMouseEvent`.
   `WM_SETCURSOR` (`win32.rs:505`) already queries the cursor position to show the hand over a
   link, so the host can ask "what is under the pointer" without new machinery.
7. **The find fields are append/pop only.** `handle_find_key` (`app.rs:2119-2161`) inserts at the
   end and backspaces from the end: no field caret, no selection, no click-to-place.
   `BRING-UP.md:327-329` documents this as a limitation.
8. **Right-click and drag-and-drop are absent and undocumented.** No `WM_RBUTTONDOWN` /
   `WM_CONTEXTMENU` and no `WM_DROPFILES` in `win32.rs`; BRING-UP mentions drag-and-drop only
   inside the one-document line and says nothing about a context menu.
9. **DirectWrite is still only the 035 pure half.** No `dwrite.rs`, no `RecordingMetrics`, no
   recorder anywhere under `windows/`. `program.md:14` calls DirectWrite/Direct2D a
   non-negotiable; `windows/README.windows.md:13-15` calls it "planned quality work, not a
   bring-up gate". The contradiction is explicit and unresolved.
10. **The panic hook has no probe and no non-interactive mode.** Nothing matches
    `KERN_PANIC_PROBE` or `KERN_PANIC_NO_UI`; the hook exists, but a panic in a scripted run
    would open a modal box and hang the script instead of failing it.
11. **038's prompt machinery is shared now.** `AfterSave::{Close, New}` and `ConfirmChoice`
    serve both prompts; a third discardable action would extend the same slot, and the
    documented rule is "last answer wins".
12. **The stale workflow comment from 037 is fixed.** `.github/workflows/windows.yml:55-58` now
    names `README.windows.md`; that errand is done.

---

## 1. Remaining v1 gaps after New

After New the document lifecycle is closed: new, open, save, save-as, close, quit, recents,
settings, find, pickers, links, IME and DPI all exist. What remains is not "more features"; it is
validation, renderer depth, platform integration and a few interaction gaps.

| Gap | State today | v1 disposition |
|---|---|---|
| DirectWrite/D2D renderer | GDI monospace, one font | **Accept for v1** unless the program makes DWrite a gate (section 3) |
| Images / math / Mermaid | widget placeholders | **Accept** - whole rendering subsystems |
| Some inline chrome (e.g. strikethrough) | not painted | **Accept** - small paint gap |
| Tabs / split view / drag-and-drop open | one document per window | **Accept** - product decision |
| Find-field editing | append/pop only; no caret or selection | **Accept for v1**, revisit after the session |
| Settings-sheet mouse | all mouse swallowed | **Fix now** - cheap and headless-verifiable (section 5) |
| Hover highlight | none | **Accept/defer; add to BRING-UP's list** |
| Right-click context menu | none | **Accept/defer; add to the list** (palette + shortcuts cover it) |
| Menu bar | none | **Accept** - the palette is the menu |
| Custom palette editor/persistence | none; `Custom` is honest | **Accept** - decide later whether to normalize it away |
| Panic log rotation | append-only | **Accept** - post-v1 |
| Bidi/RTL | logical order only | **Accept** - post-v1 |
| Accessibility (UIA) | none | **Open** - decide explicitly (1.2) |
| Installer / signing | portable zip; SmartScreen warns | **Accept** - post-v1 |
| Cross-editor Windows benchmarks | none | **Accept for v1** - needs a quiet machine and claim rules |

### 1.1 The gaps that are only gaps because nobody wrote them down

Settings-sheet mouse, hover and right-click are not in BRING-UP's limitation list, so today
they are indistinguishable from regressions to anyone reading the contract. Either fix them or
list them. My call: fix sheet mouse now (it is pure app logic, fully testable here); list hover
and right-click and defer them (both are host plumbing that can only be judged on Windows).

### 1.2 Accessibility is still the one item that needs a decision, not code

Same reasoning as 037: for a fully custom-painted surface there is no cheap partial - a screen
reader sees a window with no text. **Recommend**: accept it for v1 explicitly, in one sentence
in README/USAGE, not only in BRING-UP's developer list. If v1 requires accessibility, it is its
own program (a UIA provider over the display map), not a side quest.

### 1.3 DirectWrite is a scope decision, not a feature

The README says GDI is v1 and DWrite is quality work; program.md says DWrite/D2D is a
non-negotiable. Both files are correct about what they claim; the program has simply never
recorded which one wins. The triage table (section 2) is where that line belongs - before any
DWrite unit is planned (section 3).

---

## 2. Consolidate or keep building?

**Verdict: consolidate the contract now, and allow exactly two more small units.** The feature
set is complete for a v1 document editor. Every additional headless feature now adds
Windows-unverified surface, and the only thing that can verify it is the first Windows session.

What "consolidate" should mean, concretely:

- **The v1 triage table, in BRING-UP.** One row per known limitation, each marked "accepted for
  v1" with a reason, or "fix before v1". Section 1's disposition column is that table, drafted.
  BRING-UP is the v1 contract; a second limitations file would drift (037 rejected it, and
  nothing changed).
- **BRING-UP truth fixes.** Drop line 326 (New exists), add New to "What shipped", and add
  sheet-mouse/hover/right-click rows unless they are fixed first.
- **The wiki 038 line.** `wiki/windows-rewrite.md` is one unit behind; `wiki/log.md` is current.
- **The session matrix** (section 4) as the validation contract, linked from BRING-UP instead of
  being re-derived each time.
- **No release notes until a tag exists.** There is still no tagged Windows release; the unit
  table in `program.md` is the changelog. A `RELEASE-NOTES.md` at the first tag is an hour later.
- **No separate v1 checklist file.** The triage table plus the session matrix *is* the checklist;
  a third document would be motion.

What still deserves code before the session: only a unit whose failure mode is "the session
cannot collect evidence" (session kit, section 5) or a unit that is fully verifiable on this host
(settings-sheet mouse). Everything else should wait for the session's findings or a product
decision. And 038's independent review should land before any new unit starts.

---

## 3. The DirectWrite COM adapter: now or after recorded goldens?

**Verdict: wait for a session that can record. Recommend.** Nothing changed since 037: there is
no `dwrite.rs` and no recorder, and 038 did not touch the shaping seam.

Why not write it now:

- It is the kind of code that can only be validated by running it: factory/format/layout
  creation, `DWRITE_CLUSTER_METRICS` order, line metrics, script/bidi analysis, fallback
  families, and every HRESULT path. Written blind, it becomes a large block of unsafe code that
  *looks* finished and would be debugged on top of a host that has never run.
- GDI is the declared v1 renderer (BRING-UP, README). If the program really requires DWrite for
  v1, that is a scope decision that also makes a Windows session mandatory - not something to
  resolve by writing code.
- The 035 pure half already did the hard, testable parts (styled shaping, UTF-16 clusters,
  replay v2, fallback table). The remaining COM adapter is exactly the part that needs a real
  `IDWriteFactory` to record against.

**The middle path, if anything is done now** (unchanged from 037, still the right order):

1. `RecordingMetrics<M>` in the layout testkit, recording `(style, text)`, clusters, breaks,
   families and verticals.
2. A v3 replay schema keyed by `(style, text)` with provenance (`recorded | synthetic`), font
   metadata and a raw-on-error slot.
3. The capture corpus list (kerning, ligatures, combining, emoji, CJK, RTL, tabs, NBSP, empty,
   long ASCII in each style).
4. "Record metrics" as a bring-up checklist step.

The inversion still holds: the recorder's first Windows consumer should be `GdiMetrics`, not
DWrite - recording Consolas at 96 and 144 DPI gives the first true golden, validates the
recorder end to end, and checks the mock assumptions behind every headless test, with no COM.
The DWrite adapter is then written *during* a session, where it can run and be recorded
immediately.

**Decision trigger**: a session with the recorder lands, or the program makes DWrite a v1 gate
(then the session becomes a prerequisite, not an alternative).

**Reject**: "write it behind a feature flag so it is ready". It is not ready if it has never
run; the review cost and the false confidence are real.

---

## 4. The first Windows session: the ordered matrix and the evidence it must produce

The session is the gate, not a unit. BRING-UP is the checklist; this section is the order to run
it in, the evidence standard and the stop rules. Order is risk-first: each stage's failure
changes how later stages are read, and the expensive manual matrix comes last.

### 4.1 Preconditions

- Windows 10/11 x64 with the MSVC toolchain, VS Build Tools (`rc.exe`), PowerShell 5.1; ideally
  a CJK IME and a second monitor at a different scaling.
- The exact commit recorded, the fixtures prepared (encoding set, malformed/binary, CRLF,
  read-only, 3.8 MB benchmark, stress-test), and the packaged zip hash.
- The session kit, if it landed: panic probe + no-UI mode, and the evidence script.
- An evidence folder outside the repo (or under `.swarm/scratch/`), one subfolder per stage.
- One latency-logging instance at a time.

### 4.2 The matrix

| # | Stage | Box | Evidence it must produce |
|---|---|---:|---|
| 0 | Pin the artifact | 10m | `git rev-parse HEAD`, exe and zip SHA-256, version |
| 1 | Environment record | 15m | `environment.txt` (`winver`, `systeminfo`, GPU, monitors + scaling, keyboard layout, IME list, `cargo --version`), one desktop screenshot |
| 2 | Build, test, lint on Windows | 45m | Transcripts of build/test/clippy/fmt/GNU check; `smoke-windows.ps1 -SkipLaunch` then a launch run. First time the suite runs on Windows; `kern-bench` may flake under load - record and rerun |
| 3 | First launch and first paint | 20m | Screenshots: untitled, `stress-test.md`, the 3.8 MB fixture; title, caret, status line, scrollbar checked |
| 4 | Panic capture probe | 15m | Box screenshot, `panic.log` (one record, then appended), `KERN_PANIC_LOG` override, unwritable-path error, no-UI mode log |
| 5 | Large-file open + latency probe | 15m | Latency CSV, `Get-Item` on it, wall-clock note; event rows enclose phase rows |
| 6 | Keyboard editing (BRING-UP 3) | 45m | Filled checklist; latency CSV for a few edits |
| 7 | Mouse and clipboard (4, 5) | 30m | Filled checklist; paste into Notepad |
| 8 | Find / replace (6) | 30m | Filled checklist; strip screenshots; note the fields' missing caret |
| 9 | Pickers (7), keyboard + mouse | 30m | Filled checklist; one screenshot per page; stacking notes |
| 10 | Settings sheet (8) | 30m | Filled checklist; `config.json`; restart persistence; read-only and corrupt config; note that mouse/wheel do nothing |
| 11 | Links and status line (9) | 15m | Filled checklist; browser opened; refused scheme message |
| 12 | IME (10) | 30m | Filled checklist, or **BLOCKED** (no CJK IME) |
| 13 | DPI (11) | 30m | Screenshots at 100/150/200% and after a monitor move |
| 14 | Files, encodings, prompts (12) + New | 90m | Filled checklist; before/after SHA-256 per fixture; error boxes; `WM_QUERYENDSESSION`; Ctrl+N clean/dirty/save-failure, palette row, recents unchanged, empty history |
| 15 | Packaging (13) | 30m | Package script output, zip listing, clean-folder launch, SmartScreen screenshot |
| 16 | Benchmarks and latency (14) | 30m | `kern-bench.json`, `shell-bench.json`, host latency CSV - labelled diagnostic |
| 17 | Wrap-up | 60m | Filled matrix, `issues/` folders, `summary.md`, BRING-UP updates |

Total roughly 8-9 hours: one long day, or two half days. Stages 0-7 are the priority; if time
runs out, the rest is BLOCKED with a reason, not silently skipped.

### 4.3 Evidence standard

- Every row is **PASS / FAIL / BLOCKED** with an artifact path. A pass with no artifact is not
  a pass; BLOCKED is never PASS.
- Every failure gets a folder with BRING-UP's capture fields (Windows build, hardware, DPI,
  IME, launch command, file bytes, steps, expected vs actual, screenshot, console output,
  `panic.log`, latency CSV, `config.json`, reproducibility).
- Keep the raw files. Do not summarize a CSV or a screenshot away.
- No on-the-spot fixes without a regression test: capture first, fix on the dev host as a unit.

### 4.4 Stop rules

- Stage 3 (first paint) fails: **stop** - nothing later is meaningful until it is explained.
- A panic: capture the box and the log *before* dismissing it, then decide whether to continue.
- IME or DPI without the hardware: BLOCKED, not skipped.
- A stage overruns its box: record the repro as BLOCKED and move on; the matrix is worth more
  than one perfect stage.

### 4.5 What not to validate there

Markdown conformance (the headless spec lane covers it), DirectWrite/D2D, performance claims
from a noisy machine, tabs/multi-document (they do not exist), and IME without a CJK input
method - mark it unvalidated, not passed.

### 4.6 Definition of done for the session

1. Every BRING-UP checklist item is filled with PASS/FAIL/BLOCKED and an artifact.
2. Every failure is filed with the capture fields.
3. The package launched from a clean folder.
4. A `summary.md` with the top issues and the next unit list.
5. The wiki updated with the session result (by the main agent - the wiki has one writer).

Until then the honest word is "bring-up ready", which is what the README already says.

---

## 5. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk). "Verifiable here" is the extra column this
ranking needs: a high ratio on unverifiable work is still blind work.

| Rank | Unit | Impact | Effort | Risk | Ratio | Verifiable here | Note |
|---|---|---:|---:|---:|---|---|---|
| 1 | **Session kit**: panic probe, no-UI mode, bring-up evidence script | 2.5 | 1 | 0.75 | 1.43 | partly | Turns a session hang into a captured crash and automates the mechanical stages |
| 2 | **Settings-sheet mouse**: click a row to select, wheel/`+`/`-` to adjust, click outside to close | 1.5 | 1 | 0.5 | 1.0 | yes | The 036 pattern; `SheetRowPaint` has the geometry; the last headless-verifiable UI gap |
| 3 | **Recorder + replay v3** (pure DWrite prep) | 2 | 1.5 | 0.5 | 1.0 | partly | Turns the first session into golden capture; no consumer until then |
| 4 | **Host chrome**: right-click context menu + drag-and-drop open | 2 | 1.5 | 0.75 | 0.89 | no | Both expected on Windows, both host-only |
| 5 | **Palette edit commands** (undo, redo, cut, copy, paste, select all) | 1 | 1 | 0.5 | 0.67 | yes | Completes "the palette is the menu"; small |
| 6 | **DWrite COM adapter** | 3 | 3 | 2.5 | 0.55 | no | Better written during a recorded session (section 3) |
| 7 | **Hover highlight** | 1 | 1.5 | 0.5 | 0.5 | no | Host plumbing dominates |
| 8 | **Find-field text model** (caret, selection, scroll) | 2 | 2.5 | 1.5 | 0.5 | yes | Bigger than "mouse editing"; decide after the session |
| 9 | **Installer + signing** | 1.5 | 2 | 1 | 0.5 | no | Post-v1 unless distribution demands it |
| 10 | **Menu bar** | 1 | 2 | 1 | 0.33 | no | A second command surface over the palette |
| 11 | **Custom palette editor + persistence** | 1.5 | 3 | 1.5 | 0.33 | yes | Declare built-ins instead |
| 12 | **UIA accessibility** | 2 | 4.5 | 3 | 0.27 | partly | Needs a product decision, not a ranking |
| - | **First Windows session** | 5 | 3 | 3 | 0.83 | no | **#1 whenever a host exists** |
| - | **v1 contract pass** (triage table, BRING-UP truth, wiki 038) | - | - | - | - | yes | An errand, not a unit: do it before any new unit |

The two I would pick now:

1. **Session kit** - it is small, it is the only code that makes the first session safer and
   shorter, and it decides whether CI can ever launch the GUI. Without a no-UI panic mode a
   scripted crash hangs.
2. **Settings-sheet mouse** - the last interaction gap that can be fully proven on this host,
   and it makes all four surfaces (editor, picker, sheet, find strip) consistent.

Swap rules: a Windows session within the horizon -> the session replaces both (run the session
kit first); a DWrite mandate -> recorder + replay v3 replaces sheet mouse; a user asking for
find-field editing -> that unit moves above sheet mouse.

---

## 6. Open questions

1. When is the first Windows session, on what machine, with which IME and monitors? Every
   ranking above changes the moment a date exists.
2. Is DirectWrite/D2D a v1 gate (program.md) or post-v1 quality work (BRING-UP/README)? The v1
   triage table must record the winner.
3. Accessibility: explicitly post-v1 (recommended), or a v1 requirement with its own program?
4. Should the panic hook abort after showing the box, and does a no-UI mode land with the probe?
5. Should Windows CI launch the GUI at all (smoke + panic-log assertion), or stay package-only?
6. `ThemeChoice::Custom`: keep the honest hand-edited fallback, normalize it away on load, or
   remove it? 037 made it honest; the product decision is still open.
7. Do the find/overlay fields get a caret and selection before or after bring-up - and does the
   session decide?
8. Where do release notes live at the first Windows release?
