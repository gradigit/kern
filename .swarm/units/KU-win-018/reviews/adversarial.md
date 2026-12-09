# KU-win-018 adversarial review - file lifecycle M1

- **Unit:** KU-win-018 - file lifecycle M1: dialogs, save-point dirty, close prompts, atomic write, Windows smoke + CI
- **Reviewer:** adversarial reviewer subagent, read-only on the repo
- **Date:** 2026-12-09
- **Scope:** `windows/crates/kern-shell/src/{app,file,win32,lib,main}.rs`, `windows/crates/kern-shell/tests/{file_lifecycle,app,repro,randomized}.rs`, `windows/scripts/smoke-windows.ps1`, `.github/workflows/windows.yml` against `.swarm/units/KU-win-018/{brief.md,plan.md,build/report.md}`.
- **Verdict:** **pass-with-findings**

Severity legend used here: **S1** blocks the unit (wrong core behavior on ordinary input or a panic on valid input), **S2** real correctness bug on plausible input, **S3** edge-case correctness bug / contract violation, **S4** robustness or test-quality nit.

## Method

Read every file in scope line by line. Re-ran the gates on this host. Then drove the real `App` state machine (no source changes) from a scratch crate at `.swarm/scratch/KU-win-018/ar-probe/`, replaying effects exactly the way `win32::apply_effects` does (effects in order; `Effect::Save` writes, then dispatches `Saved`/`SaveFailed` recursively before the outer batch continues), and attacked `write_atomic` directly with permissions, symlinks, hard links, concurrent writers, repeated failures and near-limit names. The probe is left in place for the builder:

```bash
cd .swarm/scratch/KU-win-018/ar-probe
CARGO_TARGET_DIR=../ar-target cargo run --offline
```

No repo source file was modified. The Win32/GDI host cannot run on this Linux host, so host findings are code-reading findings (marked as such); the state machine and `write_atomic` findings are demonstrated.

## Gates re-run (2026-12-09)

| Gate | Result |
|---|---|
| `cargo test --workspace` | pass: 494 passed, 0 failed - matches the report |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | pass (the report's extra claim reproduces) |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| `cargo build --release` | pass |
| `cargo fmt --all -- --check` | pass |
| workflow YAML parses (PyYAML) | pass |

One caveat: a first `cargo test --workspace` run overlapped with a clippy build and failed one `kern-bench` `cli_contract` timing test; four subsequent runs (3 targeted + 1 full) passed. That is a pre-existing load-sensitive bench test, not a KU-win-018 regression - but the new Windows CI runs the same timing-sensitive tests on a shared runner, so occasional red is plausible.

## Findings

### F-AR-001 - Save As on a dirty document ends with a dirty title over a clean document

- **Severity:** S2
- **Confidence:** high (demonstrated by replaying the host effect order)
- **Evidence:** `windows/crates/kern-shell/src/app.rs:318-326` (`SaveAsPath(Some)` sets the path, then `save`, then falls through to the title diff at `app.rs:344-352`) and `windows/crates/kern-shell/src/win32.rs:359-424` (`apply_effects` applies the outer batch in order; `Effect::Save` dispatches `Saved` recursively at `win32.rs:380-391`, and the `SetTitle` that follows in the same batch is applied afterwards).
- **Repro:** open a file with `"abc"`, type `"x"`, then answer a Save As dialog with a new path B:
  - outer effects: `[Save(B), SetTitle("*B - Kern")]`
  - nested `Saved` effects: `[SetTitle("B - Kern")]` (applied during `Save`)
  - then the stale outer `SetTitle("*B - Kern")` is applied last.
  Probe output: `save-as effects -> [Save(...), SetTitle("*p3-b.md - Kern")]`, `window title = "*p3-b.md - Kern", app title = "p3-b.md - Kern", dirty = false`. The same happens on the most ordinary flow of all, the first save of an untitled document: `title before: "*Untitled - Kern"` -> final window title `"*p3b-first.md - Kern"` while `dirty = false`.
- **Expected:** once the write is confirmed, the window title is `B - Kern` and stays there.
- **Actual:** the window shows `*B - Kern` (dirty marker) while the app is clean, and it stays wrong until the next title-changing event, because `reported_title` was already advanced to the clean title by the nested dispatch. The title is the only dirty indicator in the UI, so a user sees "unsaved changes" after a successful save.
- **Fix:** do not emit (and do not advance `reported_title` with) a title effect for a batch that contains `Effect::Save`, `Effect::SaveAsDialog` or `Effect::ConfirmClose` - the nested confirmation (`Saved`/`SaveFailed`) already emits the correct title against the real state. Alternatively make the host drop a `SetTitle` whose text differs from `app.title()` at application time. The failed-save half of this class is already covered by `tests/repro.rs::f_ar_001_*`; the success half is not tested.

### F-AR-002 - A save replaces the file's identity: permissions/ACL, attributes and read-only status are lost

- **Severity:** S3
- **Confidence:** high on Unix (demonstrated); medium for the Windows DACL/attribute effect (by construction of `MoveFileExW`, needs a Windows run)
- **Evidence:** `windows/crates/kern-shell/src/file.rs:54-75` - the new content is written to a freshly created temp (`File::create`, default mode/ACL) and `std::fs::rename` (`MoveFileExW(MOVEFILE_REPLACE_EXISTING)` on Windows) replaces the target directory entry.
- **Repro:** save over a `0600` file and over a `0444` file:
  - `0600 before -> mode 664 after`
  - `0444 before -> result Ok(()), mode 664, content "replaced anyway"`
- **Expected:** a save keeps the target's protection (mode/ACL, attributes) - the user protected that file, not the temp file.
- **Actual:** every save silently widens a private file to the umask default and drops a read-only bit on Unix. On Windows the same rename gives the target the temp file's inherited DACL and attributes instead of its own (a file with an explicit ACL or the hidden/system/read-only attributes loses them). `ReplaceFileW` is the API intended to preserve the target's identity/metadata. Note the manual matrix's "read-only target (error box, window stays open)" holds on Windows (rename fails) but not on Unix (rename succeeds) - the two platforms behave differently.
- **Fix:** after writing the temp (and before the rename), copy the target's metadata when it exists: `fs::set_permissions(temp, metadata.permissions())` (and on Windows use `ReplaceFileW` instead of `MoveFileExW` so the DACL/attributes/creation time are preserved). Add a test that a `0600` file is still `0600` after `write_atomic`.

### F-AR-003 - Failed saves accumulate hidden full copies of the document with default permissions

- **Severity:** S3
- **Confidence:** high (demonstrated)
- **Evidence:** `windows/crates/kern-shell/src/file.rs:22-25` and `file.rs:54-62` - on any error the temp file is deliberately kept, and its name increments (`TEMP_COUNTER`, `file.rs:15,44-48`), so retries never reuse it.
- **Repro:** call `write_atomic` three times with the target being a directory (the rename fails): `leftover temps: 3 [".p5-target-dir.tmp-155021-2", ...]`, `first temp content: "document contents"`.
- **Expected:** a failed save leaves at most one inspectable temp, or the policy is bounded/cleaned on the next successful save.
- **Actual:** every retry of a failing save (a file locked by another program is the common case on Windows) leaves another complete copy of the document next to the original. The temps are created with default permissions - a `0600` document's content lands in a `0664` file on Unix (compounding F-AR-002), and on Windows they are not even hidden (dot files are ordinary names). A long editing session against a locked file can fill the disk and expose the document repeatedly.
- **Fix:** keep at most one temp per target (reuse the name `.name.tmp-<pid>` or clean stale siblings on success), or delete the temp on failure after reporting, or at minimum create the temp with the target's permissions and document the accumulation. The plan explicitly chose "leave the temp for inspection", so this is a design decision worth revisiting, not an accident - but the unbounded accumulation was not documented in the report.

### F-AR-004 - Saving through a symlink replaces the link and leaves the real file stale

- **Severity:** S3
- **Confidence:** high on Unix (demonstrated); medium on Windows (reparse-point semantics need a run)
- **Evidence:** `windows/crates/kern-shell/src/file.rs:61` - the rename replaces the path's directory entry, unlike `std::fs::write`, which follows the link.
- **Repro:** `target` contains `"old target"`, `link -> target`; `write_atomic(&link, "new contents")` then:
  `target "old target", link is symlink: false, link content "new contents"`.
- **Expected:** saving the path that was opened updates the file that was read through the link.
- **Actual:** the link is replaced by a regular file; the real target keeps the old content. A user who opened `~/notes.md -> repo/notes.md` now has two divergent files and the repo copy is stale. The same "replace the entry" semantics also breaks hard links (the other name keeps the old content) and would replace a special file (FIFO/device) rather than write through it.
- **Fix:** resolve the final path (`fs::canonicalize` on the parent + file name, or `std::fs::metadata`-based link resolution) before choosing the temp/rename target, or write through the link when it is one. Add a Unix test with a symlink; note the Windows reparse-point behavior as UNVERIFIED until run.

### F-AR-005 - A file that opens fine can become permanently unsavable near the name/path limit

- **Severity:** S3
- **Confidence:** high on Linux (demonstrated); medium on Windows (depends on MAX_PATH / long-path support)
- **Evidence:** `windows/crates/kern-shell/src/file.rs:31-50` - the temp name is `"." + name + ".tmp-<pid>-<counter>"`, i.e. roughly 15-20 characters longer than the target, in the same directory.
- **Repro:** create and open a document named `"a"*240 + ".md"` (a valid name), edit, save:
  `240-char name -> Err(InvalidFilename)` (`ENAMETOOLONG` from `File::create` on the temp).
- **Expected:** a file the app can open can be saved.
- **Actual:** the save always fails for names within ~20 bytes of `NAME_MAX`, with an error box and no data loss, but the only recovery is Save As under a shorter name. On Windows the same overhead applies to the full path: a target just under `MAX_PATH` opens, while target + temp suffix exceeds it (unless long-path support is enabled, which the app does not opt into).
- **Fix:** shorten the temp name (a truncated target stem plus pid/counter, or a per-directory `.kern-save-<pid>-<counter>` name) and add a test at the limit.

### F-AR-006 - OS shutdown/logoff bypasses the close prompt and loses unsaved work

- **Severity:** S3
- **Confidence:** high (code reading: no handler exists; the Windows behavior is documented)
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:240-245` handles `WM_CLOSE` only; `win32.rs:112-117` runs the loop until `WM_QUIT`. There is no `WM_QUERYENDSESSION`/`WM_ENDSESSION` arm anywhere in the module (grep confirms).
- **Expected:** the save/discard/cancel prompt protects unsaved work whenever the window is going away - including Windows shutdown, restart, logoff and `End task` after the graceful close.
- **Actual:** `DefWindowProcW` answers `WM_QUERYENDSESSION` with `TRUE`, the session ends and the process is terminated with the document unsaved and no prompt. This is the one remaining "quit" path that discards silently; `Event::Quit` (which also discards unconditionally) is not wired to anything in the host.
- **Fix:** handle `WM_QUERYENDSESSION` by returning `FALSE` when dirty (or by running the same confirm flow and returning the answer), and document the shutdown path. The state machine already has everything needed.

### F-AR-007 - "Save then close" closes over edits made while the save was pending

- **Severity:** S3
- **Confidence:** high in the state machine (demonstrated); not reachable in today's synchronous host
- **Evidence:** `windows/crates/kern-shell/src/app.rs:286-298` (`Saved` promotes the pending text and then closes if `close_after_save`, without re-checking `dirty`), `app.rs:334-338` (`CloseConfirmed(Save)` sets `close_after_save`).
- **Repro:** open `"abc"`, type `"x"`, `Close` -> `ConfirmClose`, `CloseConfirmed(Save)` -> `Save`, type `"y"` (the host has not confirmed yet), then `Saved` with the host replay:
  `closed=true dirty=true text="xyabc" on disk="xyabc"`.
  (In this replay the host writes at effect time so the disk happens to get the later edit; with a real asynchronous save the write happens first and `"y"` would be lost. Either way the window closes while `dirty == true`.)
- **Expected:** after `Saved`, the app either closes only if the current text equals the save point, or re-prompts for the unsaved edit. The report's own invariant - "an edit made while a write is in flight stays dirty" - should also hold for the close path.
- **Actual:** the close decision ignores the new edit and the window is destroyed with unsaved text. Unreachable today only because `Effect::Save` writes synchronously before the next event can arrive; the report says the asynchronous write is the planned later shape, at which point this becomes data loss.
- **Fix:** in the `Saved` arm, close only when `close_after_save && !self.dirty`; otherwise emit `ConfirmClose` (or keep the window open). Add a headless test mirroring `an_edit_during_a_pending_save_stays_dirty` for the close path.

### F-AR-008 - Save As during a pending save is silently dropped, but the path changes anyway

- **Severity:** S3
- **Confidence:** high in the state machine (demonstrated); not reachable in today's synchronous host
- **Evidence:** `windows/crates/kern-shell/src/app.rs:318-326` sets `self.path` and calls `save`, while `app.rs:419-432` returns early when `pending_save.is_some()`.
- **Repro:** open A `"abc"`, type `"x"`, `Ctrl+S` (`[Save(A)]`), `SaveAsRequested`, `SaveAsPath(Some(B))`:
  `save-as path B -> [SetTitle("*p1-b.md - Kern")]  path=Some(B)`
  `saved           -> [SetTitle("p1-b.md - Kern")]  dirty=false  B exists=false  A exists=true`
  `close           -> [Close]`
- **Expected:** either the Save As is queued and written to B, or it is rejected/kept as a dialog - not "the document is now B" with nothing written to B.
- **Actual:** the app re-associates the document with B (title, future saves, close-without-prompt) although B was never created; the confirmation of the earlier save to A clears the dirty flag. The content is not lost (A has it), but the app's file identity is wrong and a subsequent close discards the user's belief that they saved to B. Same class as F-AR-007 and reachable the moment a save becomes asynchronous.
- **Fix:** in `SaveAsPath(Some)`, if a save is pending, remember the requested path and perform the save after `Saved`/`SaveFailed`, or keep the old path until the new write is confirmed.

### F-AR-009 - The smoke script never checks the launched app's exit code

- **Severity:** S4
- **Confidence:** high (code reading)
- **Evidence:** `windows/scripts/smoke-windows.ps1:76-82` - after `CloseMainWindow()` and `WaitForExit(10000)` the script prints `"... exited with code $($process.ExitCode)"` and continues to `SMOKE OK` without testing it; the header (`smoke-windows.ps1:8-15`) and the report claim "closes it with WM_CLOSE and checks a clean exit".
- **Expected:** a non-zero exit (panic on close, failure to destroy the window cleanly) fails the smoke.
- **Actual:** only a hang fails; a crashing close passes with `SMOKE OK`. Since the script is the only automated Windows launch validation, this is exactly the assertion it should not miss.
- **Fix:** `if ($process.ExitCode -ne 0) { throw "kern-shell exited with code $($process.ExitCode)" }` before printing success.

### F-AR-010 - File-dialog failures are indistinguishable from Cancel

- **Severity:** S4
- **Confidence:** high (code reading)
- **Evidence:** `windows/crates/kern-shell/src/win32.rs:520-539` and `win32.rs:547-569` - `GetOpenFileNameW`/`GetSaveFileNameW` returning 0 is mapped to `None`, and `CommDlgExtendedError` is never consulted.
- **Expected:** a dialog that failed (memory, invalid owner, `FNERR_BUFFERTOOSMALL`, a malformed template) reports an error; only a real cancel is silent.
- **Actual:** every failure looks like the user cancelling - including during a close-after-save, where `SaveAsPath(None)` silently abandons the close. Rare, but it hides the cause.
- **Fix:** when the call returns 0, check `CommDlgExtendedError()`; if it is non-zero, emit a `ShowError` (or dispatch `SaveAsPath(None)` plus an error) instead of treating it as cancel.

### F-AR-011 - A second close prompt's Cancel does not cancel the close started by the first

- **Severity:** S4
- **Confidence:** high in the state machine (demonstrated); not reachable in today's host (the owner is disabled while the prompt is up)
- **Evidence:** `windows/crates/kern-shell/src/app.rs:327-341` - `Close` can emit `ConfirmClose` again while `close_after_save` is pending, and `CloseConfirmed(Cancel)` does not clear it.
- **Repro:** dirty document, `Close`, `Close`, `CloseConfirmed(Save)`, `CloseConfirmed(Cancel)`, `Saved`:
  `cancel -> []; then saved -> [Close] (dirty=false)`.
- **Expected:** the last answer wins; Cancel keeps the window.
- **Actual:** the window still closes on the pending save. Same "one prompt at a time" assumption as F-AR-007/008.
- **Fix:** track the close prompt explicitly (a `closing: Option<...>` state) and treat a Cancel as clearing any pending close-after-save.

### F-AR-012 - External file changes are not documented

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `build/report.md`'s Limitations list covers encoding, synchronous save, rename over an open target, `saved_text` cost, CI and `state_mut` - but nothing about the file changing on disk; the unit's attack list explicitly asks for this to be documented. The code has no watcher and reloads only through the Open dialog (`app.rs:187-209`).
- **Expected/Actual:** a documented limitation: if the file changes on disk while the app is clean, a later save overwrites the external change silently (last writer wins); if the app is dirty and the file changed, the save overwrites it without a prompt.
- **Fix:** add it to the report's Limitations (and ideally compare mtime/size before overwriting in a later unit).

### F-AR-013 - The randomized event soup never generates `CloseConfirmed`

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-shell/tests/randomized.rs:217` - `match rng.below(28)` yields `0..=27`, but `CloseConfirmed` is the arm at `randomized.rs:251-255` labelled `28 =>`; the `_` fallback at `randomized.rs:256-259` is dead as well. `SplitMix64::below` is documented as `0..bound` (`windows/crates/kern-core/src/rng.rs:39-46`).
- **Expected:** the soup includes the close-prompt answer, as the report claims ("the event soup now includes the new events").
- **Actual:** `CloseConfirmed` never appears; neither does `Event::Open(Path)` nor `OpenPath(Some(..))`/`OpenDiscarding`, so the dirty-guard open path is only covered by the scripted tests.
- **Fix:** use `rng.below(29)` and add the missing open/discard events to the menu; drop the dead `_` arm or keep it only as a deliberate fallback.

## What held up

- **Save-point dirty tracking in every ordinary flow.** Edit, delete back, undo to the save point, redo away, save, and the pending-save case all stay exact; no desync was produced outside the findings above. The length-first comparison is correct (byte length vs byte length) and undo/redo are treated as plain document changes.
- **Failed saves.** A failed write keeps the save point, keeps the document dirty, reports exactly one `ShowError`, and a stale `Saved`/`SaveFailed` with no pending save is ignored. The close-save failure abandons the close and the window stays open (`file_lifecycle.rs` covers this and it reproduces).
- **Close prompt in the ordinary flows.** Clean close is immediate; dirty close asks; Cancel keeps the work; Discard closes; Save closes only after the confirmation; an untitled Save goes through Save As and a cancelled dialog abandons the close.
- **Open guard.** Opening over a dirty document asks first, and a confirmed open of a missing file keeps the current document and its dirty state (`ShowError` only) - probed, not just tested.
- **Atomicity.** Under 8 concurrent writers and 2 readers (400 writes), no reader saw a torn or missing file and no temp was left behind on success: `final "writer 7 round 49", torn reads = 0, leftover temps = 0`. The file fsync before the rename is the right order, and the directory fsync on Unix is a correct best-effort addition.
- **Degenerate input.** Empty, `"."` and `"/"` paths are rejected with `InvalidInput` before anything is created; non-UTF-8 paths round-trip through `write_atomic` on Unix.
- **Effect/host lifetime handling.** The `IsWindow` guard before every effect, the `with_host` scoping (no borrow across a message-pumping call), and the WM_DESTROY drop (userdata cleared first) close the re-entrancy holes that the previous round's review opened. No use-after-free or double-drop path was found.
- **Windows scaffolding.** The workflow matches AC-4 (fmt, clippy, workspace tests, GNU check, release build on `windows-latest`), the YAML parses, the PowerShell script documents exactly what it runs, and the report is honest that the script and CI cannot be executed here. The `windows-sys` feature list compiles for the GNU target.
- **Report accuracy.** The claimed gate results reproduce (494 tests, fmt, clippy host + GNU, GNU check, release build), and the "validated vs type-checked" split is stated correctly.

## Verdict

**pass-with-findings.** The dirty-state and close-prompt design is sound for the flows the current synchronous host can produce, the atomic write is genuinely atomic under concurrency, and every claimed gate reproduces. No S1: no data-loss path was found in the current host. Fix F-AR-001 (the title desync on the ordinary Save As/first-save flow) before trusting the Windows manual matrix, and fix F-AR-007/F-AR-008 before a save ever becomes asynchronous - they are the data-loss bugs waiting behind that change. F-AR-002/F-AR-003/F-AR-004 (file identity and metadata on save) are worth a decision now: they are inherent to temp+rename and are cheap to fix while the helper is small.
