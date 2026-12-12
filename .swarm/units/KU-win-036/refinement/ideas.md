# KU-win-036 refinement ideas - after overlay mouse interaction

Advisory brainstorm for what follows the shared overlay row hit test, click/accept/cancel and
wheel clamping. Nothing here is committed scope. Line numbers are from the tree at the time of
reading, where `build/report.md` says 036 is complete while `.swarm/program.md` still says "in
progress" and the 036 files are uncommitted - the program-state update and the commit are
pending.

Tags: **Recommend** (do this), **Option** (viable, decide later), **Reject** (do not do this),
**Open** (needs evidence or a product decision).

Paths are relative to `windows/crates/` unless they start with `windows/` or `wiki/`.

---

## 0. Facts found while reading (they shape every section below)

1. **036 is finished but not landed.** `build/report.md` reports all gates green (1,144 tests);
   `git status` shows `app.rs`, `gdi.rs`, `overlay.rs`, `paint.rs`, `win32.rs` modified and
   `tests/overlay_mouse.rs` untracked; `program.md` has not been updated. Every statement below
   assumes 036 lands as reported.
2. **`windows/BRING-UP.md` is the de facto v1 contract.** Its "Known limitations" list is the
   only written definition of what the Windows app is allowed not to do, and its "What shipped"
   list is the only written definition of what it must do. There is no Windows README, no
   release note, and no separate limitations page.
3. **036 makes part of BRING-UP stale already.** Section 7 says "Rows are keyboard-only", and the
   limitations say "the picker rows do not take mouse clicks" - both are now false. Still true:
   the find fields are keyboard-only (no caret in them at all, mouse or keyboard).
4. **The packaged USAGE is wrong today.** `windows/scripts/package-windows.ps1` generates it
   inline and claims "Without a path Kern asks for a file to open"; `main.rs` starts an untitled
   document instead (`App::new`, no dialog). The zip also ships the repo-root `README.md`,
   which describes the macOS Swift app, not the Windows one.
5. **There is no panic hook.** `main.rs` is 20 lines and `win32::run` installs none; the release
   binary is `windows_subsystem = "windows"`, so a panic on the first Windows session exits
   silently with nothing on screen or in a console. That is a session-wasting failure mode,
   not a style issue.
6. **`ThemeChoice::Custom` is a trap, not a feature.** It exists in the enum, the settings sheet
   deliberately never cycles into it, `Palette::for_choice(Custom)` returns the light palette
   (`theme.rs:206`, pinned by the test at `theme.rs:260-261`), and the config persists only the
   theme choice - never colors. A hand-edited `"theme": "custom"` shows "Custom" in the sheet and
   paints light.
7. **The host only sends mouse moves while a button is captured.** `WM_MOUSEMOVE` returns to
   `DefWindowProcW` unless `GetCapture() == hwnd` (`win32.rs:470-486`). Hover needs
   unconditional move forwarding plus `WM_MOUSELEAVE` (TrackMouseEvent); there is no
   `MouseKind::Move` at all.
8. **The find strip's mouse geometry is derived twice.** The click test computes the second row
   as `y >= rect.y + line_height + FIND_STRIP_PADDING / 2` (`app.rs:2186-2187`), while the
   painter derives its rows from `(strip.height - 8) / rows` (`gdi.rs:685-687`). They agree
   algebraically today; 036 just showed how this class of duplication drifts. The strip click
   also only focuses a field - it cannot place a caret, because there is no caret.
9. **`Discard` only knows about opening.** `Discard::Open(PathBuf)` (`app.rs:457`) is answered by
   `Event::OpenDiscarding` and `open_decoded` (`app.rs:1041`) is the one document-install path:
   it resets find, the picker, the drag anchor and `pending_save`, records the file as recent and
   takes the save point. New has to reuse it, which means it must not record a path as recent.
10. **The command palette is the only menu.** `commands.rs` has no New action; a feature without
    a palette row is invisible on Windows no matter what shortcut it has.
11. **GDI is the declared v1 renderer.** BRING-UP lists "Renderer is GDI monospace: no
    DirectWrite shaping" as a known limitation, while `program.md`'s non-negotiable names
    DirectWrite/Direct2D. Reconciled: DWrite is post-bring-up quality work, not a v1 gate.
12. **`SheetPaint` already carries everything a sheet hit test needs**: each row has its
    `SettingsRow`, `y` and `height` (`paint.rs:376-389`). The 036 pattern (`row_at` over the
    painted geometry) transfers directly.
13. **The wiki stops at 035.** `wiki/windows-rewrite.md`'s implementation status ends with
    KU-win-035; 036 needs a line when it is accepted (this brainstorm is read-only and does not
    write the wiki).

---

## 1. The remaining v1 feature gaps

| Gap | State today | Call |
|---|---|---|
| New document command | Missing: no `Ctrl+N`, no `Event::New`, no `Discard::New`, no palette row | **Recommend** - the one real lifecycle gap left |
| Settings-sheet mouse | The sheet swallows every mouse and wheel event; rows are not clickable | **Option** - cheap after 036's pattern, modest value |
| Find-strip mouse editing | A click focuses the row/field only; there is no caret, selection or horizontal scroll even from the keyboard | **Option** - defer; it is a text-field unit, not a click handler |
| Hover highlight | No move events unless dragging; no hover state in paint | **Option** - bundle with a pointer model or skip |
| Drag selection in overlays | 036 ignores drag by design | **Reject** - a single-selection list has no range semantics |
| Custom palette editor/persistence | No producer; Custom paints light; only the theme is persisted | **Reject for v1** - declare built-in themes only; do not build the editor |

### 1.1 New document - the one to do next

Every piece exists except the command itself:

- `ShellAction::New` + `Ctrl+N` in `shell_shortcut` (`app.rs:4191`) and `Action::New` +
  a `COMMANDS` row (`commands.rs`), because the palette is the menu.
- `Event::New` (or `NewRequested`) and a `Discard::New` answered by the host.
- A refactor of `open_decoded(path: PathBuf, ...)` into
  `install_document(path: Option<PathBuf>, decoded, original)`:
  `Some` records a recent file and sets the title, `None` leaves the title "Untitled" and the
  recents untouched. New then installs an empty UTF-8/LF document with no original bytes.
- The dirty guard: `Effect::ConfirmDiscard(Discard::New)`, and the host's yes becomes the same
  round trip it already does for Open (`win32.rs:935-945`). Generalizing the answer to
  `Event::DiscardConfirmed(Discard)` keeps one route for both; an extra `NewDiscarding` event
  is the smaller diff but a second route.

Decisions to make with tests, not by accident:

- **Pending save.** `open_decoded` currently drops `pending_save` (`app.rs:1072`). New inherits
  that if it calls the same path: the write still lands on disk, but a later `Event::Saved` is
  ignored and the app stops tracking it. That is Open's existing policy; decide explicitly
  whether New should keep it, refuse while a write is in flight, or queue itself after the
  confirmation. Do not leave it implicit.
- **Recents.** A New document must never appear in quick open.
- **Interplay.** New closes the find bar and any picker (via the install path), resets the drag
  anchor, and should cancel a live composition like `open_settings` does.
- **Modal routing.** Save/Open work under the sheet and picker; New should follow the same rule
  (a document shortcut), which is one arm in each handler.
- **Undo.** The history belongs to the new document; undo after New must not reach the old text.

Tests: New from a clean file -> Untitled, title, recents unchanged, empty undo; New while dirty
-> prompt, install only on yes; New while a save is pending -> the chosen policy; palette row
always available; `Ctrl+N` under the sheet/picker/find; the old document's text is unreachable
by undo.

### 1.2 Settings-sheet mouse

The 036 pattern applies almost literally: add `SheetPaint::row_at(x, y)` (hit band = the painted
selection band, `panel` inset 4 px, row `y..y+height`), then in the Sheet arm of the modal
router (`app.rs:1567`):

- press on a row selects it; press on the already-selected row adjusts it one step (or a
  double click activates - pick one and document it);
- wheel moves the selection, clamped;
- press outside the panel closes the sheet (Escape's equivalent) or is inert - pick one; the
  picker closes, so consistency says close;
- the editor behind never receives the click (already true).

Effort is small and the risk is low because the geometry is already in the paint plan. It also
pairs naturally with hover (1.4).

### 1.3 Find-strip mouse editing - bigger than it looks

Today a strip click only sets `find.focused` and chooses Query vs Replace by a y threshold
(`app.rs:2182-2201`). There is no caret in either field: keyboard editing is append/pop at the
end of the string. So "mouse editing" really means a **text field model**:

```rust
struct TextField { text: String, caret: usize, selection: Option<Range<usize>>, scroll: usize }
```

shared by the find query, the find replacement and the overlay query row (also click-inert
today), with x -> character hit testing through the frame's metrics, a painted caret, word
select on double click, drag select, and horizontal scrolling for long queries (the painter
currently truncates at 80 chars). IME over these fields stays out of scope - composition is
already dropped there.

That is a real unit (2+ days), not a mouse handler. **Recommend for v1: declare the fields
keyboard-only** (they already are), and let the first Windows session decide whether the lack
of caret placement is actually painful. If it is done, do it once for all three fields.

### 1.4 Hover highlight

Needs host plumbing before any paint change: forward `WM_MOUSEMOVE` when not captured, request
`WM_MOUSELEAVE` with TrackMouseEvent, add a `MouseKind::Move` (or a separate `Event::Pointer`)
that the editor's drag logic ignores, keep a hovered row in the app, and repaint **only when the
hovered row changes** - moves are high frequency. Value is polish; cost is mostly in the host.
Bundle it with the sheet-mouse unit if it is done at all, otherwise skip until after bring-up.

### 1.5 Drag selection in overlays

Read either as "select a range of rows" or "select text in the query": the overlay is a
single-selection list and the query is a plain append/pop string, so both readings have no
model to extend. **Reject** for v1. If someone wants drag-to-scroll, that needs the independent
scroll offset the overlay deliberately does not have (036's own limitation).

### 1.6 Custom palette editor/persistence

There is no editor, no color storage in `Config`, and `Custom` silently means Light. Building an
editor is a product feature with a schema change - **Reject for v1**. The cheap honest fix:
normalize `Custom` to `Light` on load with a warning (or label it "Custom (host)"), and document
"built-in themes only" in the limitations. Do that inside the docs unit rather than as its own
feature.

---

## 2. The DWrite COM adapter: now or after recorded goldens?

State: the pure half landed in 035 (`shape_styled`, UTF-16 converter, fallback table, replay v2);
there is no `dwrite.rs`, no `RecordingMetrics`, and `kern-shell` depends on `windows-sys` only.
The full adapter design is section 2 of KU-win-035's ideas - this section only decides timing.

**Verdict: wait for a Windows session that can record.** **Recommend**

- Writing it now produces a large block of unsafe COM that nothing can run: cluster order, RTL
  levels, trailing clusters, fallback families and HRESULT paths are still guesses. A wrong
  guess gets baked into code that looks finished.
- There is no recorder yet, so even a successful session could not bank its output as goldens
  that Linux replays. The adapter would still be unverified after the session.
- The session's scarce time belongs to the Win32 host (which has never run), not to a new
  renderer: GDI is the declared v1 renderer (fact 11).

**The middle path, if anything is done now:** build the Linux-testable pipeline first.

1. `RecordingMetrics<M>` in `kern-layout`'s testkit (records `(style, text)`, clusters, breaks,
   families, verticals; serde to the v3 schema).
2. A v3 replay schema keyed by `(style, text)`, with `source: recorded | synthetic`, font
   metadata and a raw-on-error slot (035's ideas, section 3.2). Replay on Linux in the same unit.
3. The capture corpus list (kerning, ligatures, combining, emoji, CJK, RTL, tabs, NBSP, empty,
   long ASCII x regular/bold/italic/bold-italic/code).
4. Add "record metrics" to the bring-up checklist.

A useful inversion: **the recorder's first Windows consumer should be `GdiMetrics`, not
DWrite.** Recording real Consolas advances/line height/ascent at 96 and 144 DPI gives the first
true golden (replayed on Linux), validates the recorder end to end, and checks the mock
assumptions behind every headless test - without writing a line of COM. The DWrite adapter can
then be written during a session, where it can be run and recorded immediately.

---

## 3. The first Windows session

### 3.1 Order

BRING-UP's sequence is already reasonable; this is the risk-ordered version with the reasons.

| # | Validate | Why here |
|---|---|---|
| 1 | Build, link, launch, first paint | The whole Win32 host has never run. Nothing else can be tested if the window, font or paint loop is broken. Install the panic hook first (5). |
| 2 | Basic editing: type, Enter, arrows, Home/End, undo/redo | Proves layout -> paint -> caret -> edit integration. |
| 3 | Mouse in the editor, then the overlay mouse of 036 (click/accept/cancel/wheel, all three pages) | The newest unrun code; needs only the app that already paints. |
| 4 | Record metrics (GDI) at 96 and 144 DPI | While the app is known-good and the machine is quiet; produces a golden to replay on Linux. |
| 5 | File lifecycle: open/save/save-as, dirty marker, encodings, close prompts, WM_QUERYENDSESSION | The "can I lose data" surface; needs a stable app. Round-trip hashes before/after. |
| 6 | Find/replace, including the strip click focus | Modal layer over the editor. |
| 7 | Pickers, settings sheet, config persistence, stacking | The remaining modal layers. |
| 8 | Links + status line | Small, depends on mouse and paint. |
| 9 | DPI: 100/150/200%, move between monitors, readable width | Needs a second monitor/scale; can invalidate geometry seen earlier. |
| 10 | IME (CJK keyboard) | Hardware-dependent; composition order is the open question. |
| 11 | Packaging: zip, icon, version resource, clean-folder launch, smoke script | Only meaningful once the exe is trustworthy. |
| 12 | Latency log + benchmark rows | Last: needs a quiet machine, and the numbers are worthless until the app is stable. |

Hour one is #1-#2 plus one save/close/reopen round trip. Capture a screenshot and the latency
CSV per section; keep the raw folder per issue (BRING-UP already defines the evidence set).

### 3.2 What not to validate there

- Performance claims - one session on one machine is not a claim (the benchmark packet says so).
- Markdown conformance - the headless spec lane already covers 1,322 examples.
- DirectWrite/D2D - not written.
- IME if no CJK input method is available: mark it unvalidated, not passed.

### 3.3 What "v1-complete" means now

Feature-complete is not the bar; the limitation list is. Proposed definition:

1. Every "What shipped" bullet in BRING-UP observed working on a real Windows 10/11 x64
   machine, or fixed and re-observed.
2. Every known limitation triaged: **accepted for v1** with a reason, or removed by a unit.
   No entry is left vague; two are stale after 036 and must be rewritten.
3. The portable zip launches, edits and saves on a clean machine; the smoke script passes.
4. The docs match the binary: Windows README, USAGE, limitations, and a release note.
5. No open P0/P1 from the session.
6. Explicitly **not** required: DirectWrite/D2D, images/math/Mermaid, tabs or split view, an
   accessibility tree, an installer or signing, and Windows performance claims.

Under that definition the remaining "features" in section 1 are mostly already-declared
limitations. Only New document is cheap enough to promote out of the list before the session;
the rest should be decided *after* it, with evidence.

---

## 4. Stop adding features and consolidate?

**Yes for docs; no for the last feature.** Do New document, then freeze features until the
session. Every new headless feature adds unverified Windows surface, and the session is the
real gate - the marginal value of another one is lower than the marginal risk.

The consolidation is worth doing **now**, before the session, not as a final act:

- `windows/README.md` for the Windows app: what it is, build/run, shortcuts, link to
  limitations. Point the packaging script at it instead of the macOS root README.
- Fix the generated `USAGE.md` (it claims a startup file dialog that does not exist) and move
  the text out of the PowerShell heredoc into a tracked file the packaging test can read.
- `windows/KNOWN-LIMITATIONS.md` (or a section anchor) as the single v1 contract, linked from
  the README and BRING-UP. The current list is buried in a developer document.
- Update BRING-UP after 036: the picker rows are mouse-interactive now; the find fields remain
  keyboard-only. Update the wiki's implementation status with 036 when it is accepted.
- A Windows release note can wait until there is a Windows release; the unit table in
  `program.md` is the changelog until then.

That is a half-day unit with the highest ratio in the table below, and it directly reduces
session time.

---

## 5. Next units ranked

Scores 1-5: impact = product/program value, effort = cost (5 = most), risk = chance of subtle
bugs or rework. Ratio = impact / (effort + risk).

| Rank | Unit | Impact | Effort | Risk | Ratio | Notes |
|---|---|---:|---:|---:|---|---|
| 1 | **Windows docs + packaging truth** (README, USAGE, limitations, BRING-UP refresh) | 2 | 0.5 | 0.25 | 2.67 | Cheapest, and the docs are wrong today |
| 2 | **Bring-up prep** (panic hook, GDI metrics probe/recorder, paint/present latency phases) | 2.5 | 1 | 0.5 | 1.67 | Rises to #1 when a session is scheduled |
| 3 | **New document** | 3 | 1 | 1 | 1.5 | Last cheap real feature; removes a limitation |
| 4 | **Settings-sheet mouse** (+ hover if the pointer model is built) | 1.5 | 1 | 0.5 | 1.0 | Uses 036's pattern; SheetPaint already has geometry |
| 5 | **Recorder + replay v3** (pure DWrite prep) | 2 | 1.5 | 0.5 | 1.0 | Turns the first session into golden capture |
| 6 | **DWrite COM adapter** (type-checked only) | 3 | 3 | 2.5 | 0.55 | Better written during a session |
| 7 | **Find/overlay text-field model** (caret, selection, scroll) | 2 | 2.5 | 1.5 | 0.5 | Bigger than "mouse editing"; defer |
| 8 | **Hover highlight** | 1 | 1.5 | 0.5 | 0.5 | Host plumbing dominates |
| 9 | **Drag selection in overlays** | 0.5 | 0.75 | 0.25 | 0.5 | No range semantics |
| 10 | **Custom palette editor + persistence** | 1.5 | 3 | 1.5 | 0.33 | Product feature; declare instead |
| - | **First Windows session** (host) | 5 | 3 | 3 | 0.83 | **#1 whenever a host exists** |

The two I would pick now:

1. **Windows docs + packaging truth** - it is the highest ratio, it unblocks an honest session,
   and it is the only "consolidate" item that is actually wrong today.
2. **New document** - the last cheap feature; it removes one limitation instead of adding a
   new one, and it is fully testable on Linux.

Swap rules: a Windows session within the horizon -> **bring-up prep** (panic hook first)
replaces docs; a session with a DWrite mandate -> **recorder + replay v3** replaces New; a user
asking for mouse in the find fields -> the text-field unit moves above the sheet mouse.

---

## 6. Open questions

1. Does Windows v1 ship GDI-only? BRING-UP says yes by listing it as a limitation; the program
   non-negotiable names DirectWrite/D2D. Which is the v1 bar?
2. Is New a v1 feature or a declared limitation? (This doc recommends feature.)
3. Pending save on New: refuse, queue, or silently forget like Open does?
4. Should a click outside the settings sheet close it, like the picker, or be inert?
5. Do the find fields get a caret before or after bring-up - and does the session decide it?
6. Where do Windows user docs live: `windows/README.md`, a root README section, or both?
   Should the zip keep shipping the macOS README?
7. Is a hover/pointer model worth its host plumbing before the session?
8. Which comes first: the recorder's first golden from GDI, or straight to DWrite?
9. Should `ThemeChoice::Custom` be normalized, removed, or relabelled "Custom (host)"?
10. When is the first Windows session, on what hardware, with which IME and monitors? Every
    ranking above changes the moment that date exists.
