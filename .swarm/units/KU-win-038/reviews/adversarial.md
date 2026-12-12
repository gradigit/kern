# KU-win-038 adversarial review

Role: adversarial reviewer (subagent).
Tree: `8c9248f` "Add New document with unsaved-changes prompt (KU-win-038)" against `5bfcb62`.
Scope reviewed: `windows/crates/kern-shell/src/{app,commands,win32}.rs`,
`windows/crates/kern-shell/tests/{new_document,commands,file_lifecycle,repro,randomized,docs}.rs`,
`windows/USAGE.md`, `windows/BRING-UP.md` (cross-check) and
`.swarm/units/KU-win-038/{brief,plan,reconciliation}.md` + `build/report.md`.
Method: read-only review, plus out-of-tree probes in
`.swarm/scratch/KU-win-038/probe` (path-dependency crate on the workspace; bins
`ku-win-038-probe`, `replay`, `stale_prompt`, `degenerate`, `file_identity`) and a re-run of
the `new_document` (12), `docs` (9) and `commands` (12) test binaries - all pass.

Severity legend: S1 blocker/data loss · S2 major · S3 moderate · S4 minor/nit.
Confidence is my confidence that the described behavior is real, not its urgency.

## Findings

### F-AR-001 - The shipped docs both promise and deny Ctrl+N / New
- **Severity**: S3
- **Confidence**: High
- **Evidence**:
  - `windows/USAGE.md:23`: `| Ctrl+N | New document (prompts to save or discard unsaved edits) |`
    - but the same file's "Known limitations" says at `windows/USAGE.md:154`:
    `No "new document" command: the app starts untitled and opening replaces it.`
  - `windows/BRING-UP.md:326` carries the same stale sentence, and BRING-UP's
    "What shipped" list (`BRING-UP.md:12-39`) does not mention New at all.
  - The docs guard cannot see it: `tests/docs.rs:418-427` (`SHIPPED_CAPABILITIES`) lists
    overlay mouse and panic reporting but not New, and `bring_up_limitations_...` reads only
    BRING-UP, never USAGE's limitation list. `usage_does_not_claim_a_startup_file_dialog`
    checks unrelated phrases.
  - The same commit changes `windows/USAGE.md` (outside this unit's OWN scope; the
    reconciliation discloses it as an orchestrator edit), so the contradiction was introduced
    by the edit that added the row.
- **Repro**: open `windows/USAGE.md` and read lines 23 and 154; open `windows/BRING-UP.md:326`.
- **Expected**: when the Ctrl+N row lands, the limitation is removed from both docs, New is added
  to BRING-UP's shipped list, and the docs guard enforces it (e.g. add New to
  `SHIPPED_CAPABILITIES` and scan USAGE's limitations too).
- **Actual**: a user can read, in one file, that Ctrl+N starts a new document and that there is no
  new-document command. The Ctrl+N row itself is accurate and enforced; it is the limitation text
  that lies.
- **Fix**: delete/rewrite `USAGE.md:154` and `BRING-UP.md:326`, add New to BRING-UP "What
  shipped", and extend `SHIPPED_CAPABILITIES` (or a dedicated assertion) so the stale claim
  cannot come back. While there: the row says "save or discard", the prompt also offers Cancel.

### F-AR-002 - No prompt identity: a stale `NewConfirmed` answer applies to whatever document is current, and can erase new edits
- **Severity**: S4 today (would be S2 if prompts ever become non-modal)
- **Confidence**: High (behavior reproduced); reachability in the Win32 host is low
- **Evidence**:
  - `request_new` (`src/app.rs:3440-3446`) emits `Effect::ConfirmNew` without recording that a
    prompt is now outstanding; there is no prompt-open state or generation.
  - `Event::NewConfirmed` (`src/app.rs:1834-1846`) trusts the answer: `Discard` calls
    `new_document`, `Save` sets `after_save`; nothing ties the answer to the prompt that asked.
  - `new_document` clears `after_save` (`src/app.rs:3487`) and replaces the document, so an
    earlier answer can act on the replacement.
  - Reproduced in `.swarm/scratch/KU-win-038/probe/src/bin/stale_prompt.rs`.
- **Repro**:
  ```
  app = App::from_text(metrics, "hello", ...); app.handle(Event::Text("!"));
  app.handle(Event::New); app.handle(Event::New);          // two ConfirmNew effects
  app.handle(Event::NewConfirmed(ConfirmChoice::Discard)); // answer #1 resets
  app.handle(Event::Text("z"));                             // user types into the new doc
  app.handle(Event::NewConfirmed(ConfirmChoice::Discard)); // stale answer #2
  // => text is "" (the "z" is gone); effects: SetTitle, Repaint, SetScrollInfo
  ```
  The first probe also shows the benign variant: after a reset, answering the stale prompt
  with `Save` emits `SaveAsDialog` for the brand-new empty document.
- **Expected**: once a prompt's document has been replaced (or another answer was applied), a
  late answer to the superseded prompt should be ignored.
- **Actual**: the last answer wins over the *current* document, even one the user has edited
  since. The build report documents "last answer wins" for the pending action, but that rule
  was written for two answers to the same pending save, not for answers arriving after a reset.
- **Fix**: stamp each prompt with a generation (increment on every reset/answer) and store it
  next to `after_save`; ignore `NewConfirmed`/`CloseConfirmed` whose generation is stale. Or
  make a second `Event::New` while a prompt is pending a no-op. The Win32 `MessageBoxW` is
  modal, so the host cannot currently produce two outstanding prompts - but the app's event API
  can, and the report itself lists "no painted prompt" as a limitation, i.e. this could become
  a real prompt later.

### F-AR-003 - `SetScrollInfo` is appended after re-entrant effects: a nested reset can be overwritten by pre-reset scrollbar metrics
- **Severity**: S4
- **Confidence**: High (behavior reproduced); requires a stale `reported_scroll`, which the Win32 host does not create
- **Evidence**:
  - `report_state_changes` inserts `SetTitle` at index 0 (`src/app.rs:1904`) but appends
    `SetScrollInfo` at the end (`src/app.rs:1909-1913`).
  - The host applies effects in order and a `Save`/`ConfirmNew` effect re-enters the app
    (`src/win32.rs:868-925` for `Save` -> `Event::Saved`, `971-977` for `ConfirmNew` ->
    `Event::NewConfirmed`), so effects produced by the outer event land after the nested reset's
    effects.
  - Reproduced by `.swarm/scratch/KU-win-038/probe/src/bin/replay.rs` (scenario 5): open a long
    file, `state_mut().scroll_to(200)`, edit, Ctrl+N, answer Save. Applied order:
    `SetScrollInfo { position: 0, max: 0 }` (from the reset) then
    `SetScrollInfo { position: 200, max: 2000 }` (from the outer event, computed before it).
  - The probe uses the public `state_mut` escape hatch to desync the private `reported_scroll`
    cache. I could not construct the same desync through the Win32 host: every host-visible
    scroll change goes through `handle()` and reconciles, and `set_metrics` is immediately
    followed by `Event::DpiChanged` (`win32.rs:403-404`).
- **Repro**: `cd .swarm/scratch/KU-win-038/probe && CARGO_TARGET_DIR=<workspace target> cargo run --offline --bin replay`
  (the `ctrl-n-scrolled` line fails by design).
- **Expected**: the last `SetScrollInfo` a host applies describes the current document.
- **Actual**: after New+Save the scrollbar can be left showing the old document's thumb and
  extent while the app is at the top of an empty document. No data loss (scrollbar events are
  clamped into the new document), but a stale UI.
- **Fix**: treat `SetScrollInfo` like `SetTitle` - insert it at index 0 so any re-entrant effect
  supersedes it - or have `new_document`/`open_decoded` set `reported_scroll` to the fresh
  metrics and emit the fresh effect at the front.

### F-AR-004 - The IME reset semantics in the report are implemented but have no committed test
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `build/report.md` reset table claims "live IME composition: ended, and a late commit is
    swallowed"; `new_document` implements it (`src/app.rs:3457-3462`, plus the
    `dropped_composition` handling in `handle_composition`, `src/app.rs:2214-2225`).
  - No committed test combines `Event::Composition` with `Event::New`: `new_document.rs` is the
    only test file that sends `Event::New` and it generates no composition events;
    `tests/composition.rs` has no New.
  - My probe (`ku-win-038-probe`, first section) verified it works: Start+Update, New,
    late Commit is swallowed (text stays empty, no undo entry), and a fresh Start+Update+Commit
    on the new document inserts normally.
- **Expected**: a regression test for a documented reset guarantee on a real input path.
- **Actual**: the guarantee is untested; a future change to `new_document` or
  `dropped_composition` could break it silently.
- **Fix**: add the probe sequence as a test in `tests/new_document.rs` (or `composition.rs`).

### F-AR-005 - `Ctrl+Shift+N` silently aliases `Ctrl+N`
- **Severity**: S4
- **Confidence**: High
- **Evidence**:
  - `src/app.rs:4401`: `Key::Char('n' | 'N') => Some(ShellAction::New)` has no shift guard;
    `shell_shortcut` only rejects Alt (`src/app.rs:4397`).
  - The Win32 translation forwards Shift for `VK_N` (`src/win32.rs:1372` with
    `key_from_vk`'s `shortcut = ctrl ^ alt`).
  - Neighbouring arms distinguish Shift (Ctrl+Shift+S, Ctrl+Shift+O, Ctrl+Shift+P), and only
    `Ctrl+N` is documented (`windows/USAGE.md:23`).
  - `tests/docs.rs::ctrl_events` includes `CTRL_SHIFT`, but the per-action docs assertion only
    needs one documented chord, so the alias passes.
- **Repro**: `shell_shortcut(KeyEvent::new(Key::Char('n')).with(Modifiers { ctrl: true, shift: true, .. })) == Some(ShellAction::New)`.
- **Expected**: either Shift is ignored, or the alias is documented as intentional.
- **Actual**: an undocumented second chord runs New. Harmless today (nothing else binds it) but
  it will collide if Ctrl+Shift+N ever means "new window".
- **Fix**: `Key::Char('n' | 'N') if !key.modifiers.shift`, or add it to the docs deliberately.

## What held up

- **Reset completeness.** I walked every `App` field against `new_document`
  (`src/app.rs:3456-3490`): text, path, save point, caret/selection, history, scroll, find bar,
  picker, drag anchor, error/status, pending save, queued Save As, `after_save`, encoding/line
  endings/kept original bytes, Latin-1 cache are all reset or reconciled. `picker.press` and
  `picker.wheel_rows` survive, but both are inert once the overlay is closed and are cleared by
  the next `open_picker` - no observable stale state.
- **File identity.** Probe: a Latin-1/CRLF file is opened, New, then `é` is typed and saved - the
  Save effect is UTF-8 `é`, not Latin-1, and `file_meta` is back to the UTF-8/LF default.
- **Prompt state machine.** Cancel keeps text/path/caret/history; Discard resets without a Save
  effect; Save writes then resets; a failed save keeps the document, the path and the dirty flag
  and reports the error; edits during the write re-prompt instead of being discarded. Probes 5-7
  plus the committed tests agree.
- **In-flight save vs New.** A late `Saved` cannot resurrect the old document after a Discard
  reset; a New approved for save while a write is in flight starts no second write and runs on
  the in-flight confirmation, re-prompting if newer edits made the document dirty again.
- **Recents.** New alone never writes config and never adds an Untitled entry (committed test);
  save-then-New records the saved path (probe), which is the save's behavior, as documented.
- **Undo isolation.** A reset history cannot undo into the old text (committed test).
- **Palette.** The New row is available in all 64 context combinations (exactly pinned in
  `commands.rs`), dispatches through the same `run_shell_action(New)` as Ctrl+N, and its
  `Ctrl+N` detail parses back to `ShellAction::New`.
- **Docs pending list.** `DOCS_PENDING` is empty and `is_pending_binding` derives the
  `shell <Action>` key from it; `shortcut_rows_describe_the_action_they_run` now compares the
  full documented set against the bound set, so the pending list cannot drift. (The
  BRING-UP/USAGE limitation text is the part the guard misses - F-AR-001.)
- **Seeded reference model.** It shares no code with the app, and it compares text, path, dirty,
  title, ConfirmNew/ConfirmClose and Close after every event, plus empty
  caret/selection/history/scroll after every reset; coverage counters force the run to have
  exercised prompts, resets and writes. Blind spots: recents, scroll outside resets, find,
  composition and prompt generations (F-AR-002) are not modelled.
- **No panics.** New on an empty document, after a `usize::MAX` caret (normalized by
  `set_caret`), and in 0x0/1x1/320x0/0x120 windows all paint without panicking; the degenerate
  sizes paint exactly what an empty document paints without New.
- **Targeted suites.** `cargo test -p kern-shell --test new_document --test docs --test commands`:
  12 + 9 + 12 passed, 0 failed.

## Verdict

**pass-with-findings**

No S1/S2. The reset itself is complete and the dirty/save/discard/cancel flow is safe in the
shipped (modal-message-box) host. F-AR-001 is an S3 docs contradiction that should be fixed in
the docs follow-up; F-AR-002/003/004/005 are S4 hardening items (prompt generations, effect
ordering, an IME regression test, and the Ctrl+Shift+N alias).
