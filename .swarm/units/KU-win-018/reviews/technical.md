# KU-win-018 (file lifecycle M1) - technical review

- **Reviewer:** technical reviewer (subagent)
- **Date:** 2026-12-09
- **Scope:** `windows/crates/kern-shell/src/{app,file,win32,lib,main}.rs`, `Cargo.toml`, `tests/`, `windows/scripts/smoke-windows.ps1`, `.github/workflows/windows.yml`, and `.swarm/units/KU-win-018/{brief,plan}.md` / `build/report.md`.
- **Method:** read every in-scope file and the diff against `f3a93de`; re-ran the declared gates with `CARGO_TARGET_DIR` pointed at `.swarm/scratch/KU-win-018/target` (no repo file was modified); wrote an independent probe crate at `.swarm/scratch/KU-win-018/close-repro/` that drives the real `App` through the pending-save sequences below and simulates the real host's effect ordering. The Win32/GDI modules cannot run on this Linux host, so findings about them are code-reading findings (marked runtime-unverified where the exact Windows behaviour matters).
- **Severity scale:** S1 = crash / data loss or corruption / security / undefined behaviour; S2 = wrong user-visible behaviour in a normal path (including silent data loss); S3 = minor behaviour, rendering or performance defect; S4 = nit, documentation or test-hygiene.

## Gates re-run

| Gate | Result |
|---|---|
| `cargo build --release` (`windows/`) | pass |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | pass |
| `cargo fmt --all -- --check` | pass |
| `cargo test -p kern-shell` | pass: lib 8, app 6, file_lifecycle 16, paint_plan 6, randomized 2, repro 5 |
| `cargo test --workspace --exclude kern-bench` | pass |
| `cargo test --workspace` | **failed once** in `kern-bench::cli_contract::json_combines_with_save_and_compare_baseline` (compare gate: expected exit 0, got 1); the same test passed on rerun. A pre-existing timing flake in a crate outside this unit (see F-TR-007). |
| `windows/scripts/smoke-windows.ps1`, Win32 dialogs, GUI launch | not runnable on this host (Windows only) |

## Findings

### F-TR-001 - `Event::Saved` closes the window while the document is still dirty (edits made during the write are lost)

- **Severity:** S2 (latent: unreachable through today's synchronous Win32 host, reachable as soon as the documented background-save shape lands)
- **Confidence:** high (reproduced with the real `App`)
- **Evidence:** `windows/crates/kern-shell/src/app.rs:286-298` - after `Saved` promotes the pending text and calls `refresh_dirty()`, lines 293-296 close whenever `close_after_save` is set, without consulting the recomputed `dirty` flag. `close_after_save` is set by `CloseConfirmed(Save)` at `app.rs:334-338`. `build/report.md:170-172` names a background write as "the later shape", and `app.rs:10-18` explicitly promises that an edit made while a write is in flight stays dirty.
- **Repro** (`.swarm/scratch/KU-win-018/close-repro/src/main.rs`, scenario 1): open `abc`, type `x`, Ctrl+S (write in flight), type `y` (text `xyabc`), `Close` -> `ConfirmClose`, `CloseConfirmed(Save)` -> `[]` (the pending save is the only write), `Saved` -> `[Close]` with `is_dirty() == true` and text `xyabc`. The `y` is discarded without a second prompt.
- **Expected:** a close that was approved for save happens only once the document is clean; if edits remain after the pending save, save again or ask again (`ConfirmClose`).
- **Actual:** the window closes with unsaved text; only the text captured at the earlier save request is on disk.
- **Fix:** in the `Saved` arm, only push `Close` when `!self.dirty` after `refresh_dirty()`; otherwise keep `close_after_save` (or clear it and emit `ConfirmClose`) so the remaining edits are saved or confirmed. Add a regression test mirroring `tests/repro.rs`'s host-order simulation.

### F-TR-002 - `SaveAsPath` rewires the document path before the "one write in flight" guard, so a Save As during a pending save writes nothing and can be reported clean

- **Severity:** S2 (latent, same async-host caveat as F-TR-001)
- **Confidence:** high (reproduced)
- **Evidence:** `app.rs:318-322` sets `self.path = Some(path)` and only then calls `save()`; `app.rs:419-424` returns early when `pending_save.is_some()`. `Event::SaveAsRequested` (`app.rs:317`) opens the dialog unconditionally, even while a save is pending, so the sequence is reachable from legitimate events.
- **Repro** (scenario 2): open `first.md` (`abc`), type `x`, Ctrl+S (write in flight), Ctrl+Shift+S -> `SaveAsDialog`, `SaveAsPath(second.md)` -> only `[SetTitle("*second.md - Kern")]` (no `Save`), `Saved` -> `[SetTitle("second.md - Kern")]` with `path == second.md`, `is_dirty() == false`, and `second.md` does not exist; `Close` then closes immediately.
- **Expected:** the path changes only together with a write to that path, or the Save As is deferred/refused while a save is in flight; a clean document is never associated with a file that was never written.
- **Actual:** the path is changed without a write, the pending save's text is promoted as the save point for the new path, and the title claims the new file is saved. Any later close discards the document.
- **Fix:** check `pending_save` before mutating `path` (queue the new path and save again on `Saved`, or ignore the request with a status message); ideally store the pending save's path/revision with `pending_save` and only promote it on `Saved` when it matches. Carrying the text in `Effect::Save` instead of re-reading it in the host (`win32.rs:375-380`) would make the write/save-point pairing explicit.

### F-TR-003 - After Save As from a dirty document, the outer dirty `SetTitle` is applied after the clean one, so the window keeps a `*` while the app is clean

- **Severity:** S3 (reachable in the current Win32 host)
- **Confidence:** high (simulated the host's exact effect ordering)
- **Evidence:** `app.rs:344-351` appends the title diff *after* the event's effects. `SaveAsPath(Some)` therefore returns `[Save(path), SetTitle("*name - Kern")]` (`app.rs:318-322` plus the dirty title), and `win32.rs:367-391` applies `Save` first: the write dispatches `Saved` recursively (`win32.rs:381`), whose `[SetTitle("name - Kern")]` is applied, and only then the outer `*name` title. The same ordering class as the accepted F-AR-001, in the opposite direction.
- **Repro** (scenario 3): open `title-first.md`, type `x`, Save As `title-second.md`; the applied window title ends `"*title-second.md - Kern"` while `app.title()` is `"title-second.md - Kern"` and `is_dirty() == false`. No later event repairs it because `reported_title` already matches.
- **Expected:** the window title agrees with the app after the effect batch, like the F-AR-001 regression tests demand for a failed save.
- **Actual:** a stale dirty marker stays until the next title-changing edit.
- **Fix:** do not emit an optimistic title alongside an `Effect::Save` (let `Saved`/`SaveFailed` emit the authoritative one), or have the host defer `SetTitle` effects until after the effect loop, or emit `SetTitle` before `Save`. Add the host-order regression test.

### F-TR-004 - External modification of the file is neither detected nor documented

- **Severity:** S3
- **Confidence:** high (code and docs)
- **Evidence:** `app.rs:419-432` writes without ever stat-ing or re-reading the target; there is no reload/revert event in `app.rs:39-78` and no mention of the case in `app.rs`, `build/report.md:165-183` or the plan. (The only external-change mentions in the unit are the rename-over-open-file note.)
- **Expected:** at least a documented decision ("last writer wins; no external-change detection in M1"), ideally an mtime/size check before `write_atomic` that asks the user to overwrite or reload.
- **Actual:** another program's edits to the file are silently overwritten by the next save; the user is never told.
- **Fix:** document the M1 behaviour in the report/plan now; later compare the saved file's identity (mtime/size, or a content hash) before writing and offer overwrite/reload.

### F-TR-005 - `write_atomic` replaces the target's metadata (permissions/ACL/attributes) along with its contents

- **Severity:** S3
- **Confidence:** high for the metadata loss; medium for the exact Windows API remedy
- **Evidence:** `windows/crates/kern-shell/src/file.rs:54-61` - the temp file is created with `File::create` (default umask on Unix; parent-directory-inherited ACL on Windows) and renamed over the target. Nothing copies the original's mode/owner/ACL/attributes first.
- **Expected:** saving a file changes its contents, not its access rights. A `0600` file should stay `0600`; a file with an explicit restrictive ACL should keep it.
- **Actual:** on Unix the result is typically `0644 & !umask`; on Windows the replaced file gets the temp file's inherited security descriptor and archive attribute, and any explicit ACL, read-only/hidden/system attributes of the original are lost.
- **Fix:** stat the target before writing and apply its mode (and owner when permitted) to the temp before rename on Unix; on Windows prefer `ReplaceFileW` (which is built to preserve the replaced file's identity/attributes) or copy the security descriptor/attributes to the temp file. Add a Unix permission-preservation test.

### F-TR-006 - During an interactive resize the coalesced app size leaves the newly exposed client area unpainted

- **Severity:** S3
- **Confidence:** medium (logic is clear; whether WM_PAINT is dispatched mid-drag on a given Windows version is runtime-unverified)
- **Evidence:** `win32.rs:139-158` defers `Event::Resize` while `in_size_move`; `win32.rs:239` returns 1 from `WM_ERASEBKGND` (background never erased); `win32.rs:264-290` allocates the memory bitmap from the *old* paint-plan size and `BitBlt`s only that rectangle, while `EndPaint` validates the whole invalid region.
- **Expected:** the enlarged client area is filled (background or new layout) during the drag.
- **Actual:** the strip exposed by growing the window is validated without being painted; it shows whatever was on screen until `WM_EXITSIZEMOVE` triggers the deferred resize and repaint. (`CS_HREDRAW | CS_VREDRAW` makes the whole client invalid on each size.)
- **Fix:** in `paint_frame`, get the client rect and fill it with the theme background before blitting the plan (or blit at least the client size), or apply the height/size immediately and only coalesce the expensive width rewrap.

### F-TR-007 - The new Windows CI job runs the timing-flaky `kern-bench` gate (observed failing here) and does not lock dependencies

- **Severity:** S3
- **Confidence:** high for the flake (observed), medium for how often it trips on a shared Windows runner
- **Evidence:** `.github/workflows/windows.yml:39-40` runs `cargo test --workspace`; `windows/crates/kern-bench/tests/cli_contract.rs:118-160` asserts a variance gate and failed once in this review (`left: Some(1), right: Some(0)`), then passed on rerun. The same flake is already recorded in the KU-win-017 review. Steps also omit `--locked` even though `windows/Cargo.lock` is committed.
- **Expected:** a shell-validation job that is red only for real defects.
- **Actual:** benchmark timing noise on a shared runner can fail the job, blocking the Windows signal this unit adds; dependency resolution can also drift from the committed lockfile.
- **Fix:** run `cargo test --workspace --exclude kern-bench` in this workflow (keep the benchmark gate on a dedicated machine / separate workflow), and add `--locked` to the cargo invocations. If the brief's "GNU/MSVC check" is meant as both explicit targets, add a `cargo check --workspace --target x86_64-pc-windows-msvc` step; today MSVC is only exercised implicitly by test/build.

### F-TR-008 - The randomized event soup can never generate `CloseConfirmed`, and never generates `Open`/`OpenDiscarding`, despite claiming "every event kind"

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `windows/crates/kern-shell/tests/randomized.rs:217` is `match rng.below(28)`; `SplitMix64::below` returns `0..bound` (`windows/crates/kern-core/src/rng.rs:34-40`), so the `28 => Event::CloseConfirmed(...)` arm at `randomized.rs:251-255` (and the `_` arm) is unreachable. `Event::Open` and `Event::OpenDiscarding` appear nowhere. `randomized.rs:9-12` says the soup covers "every event kind", and `build/report.md:111` says it "now includes the new events".
- **Expected:** the close-confirm transition (the central new feature) is exercised by the soup, as the docs claim.
- **Actual:** the soup never sends `CloseConfirmed`, so `close_after_save` and the save-on-close paths are only covered by the deterministic tests.
- **Fix:** use `below(29)` or an array of event constructors, add `Open`/`OpenDiscarding`, and (if a `Close` effect should end the soup) assert on the effect list rather than ignoring it.

### F-TR-009 - Dialog failures are indistinguishable from Cancel, and path prefill can truncate a surrogate pair

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `win32.rs:534-538` and `win32.rs:564-568` treat a 0 return from `GetOpenFileNameW`/`GetSaveFileNameW` as `None`; `CommDlgExtendedError` is never consulted, so an actual dialog error is silently a cancel. `win32.rs:490-502` truncates with `.take(buffer.len() - 1)` on UTF-16 units, which can end on a lone high surrogate; `path_from_buffer` then builds an ill-formed path.
- **Expected:** cancel and error are distinguishable (an error is surfaced), and the prefilled path is a valid UTF-16 string.
- **Actual:** a failed dialog does nothing; a very long path can be cut mid-surrogate.
- **Fix:** after a 0 return, call `CommDlgExtendedError()` and report a non-zero code (e.g., via the existing error effect/log); when truncating, drop a trailing high surrogate.

### F-TR-010 - The dirty model holds up to two full document copies and re-materializes the whole text on same-length edits; only part of that cost is documented

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `app.rs:134-143` (`saved_text`, `pending_save`), `app.rs:410-413` (`self.state.text() != self.saved_text` allocates a full `String` whenever the byte lengths match), `app.rs:427` (`pending_save = Some(self.state.text())`). `build/report.md:176-178` documents only the `saved_text` copy.
- **Expected:** the memory/time trade-off is an explicit, documented M1 choice.
- **Actual:** during a save the document is held twice (save point + pending text) plus the editor's own buffer; every equal-byte-length edit (replacing a character, undo/redo that preserves length) clones the document just to compare it.
- **Fix:** document `pending_save` too; later use a revision/hash identity (or compare the buffer against the saved text without materializing a `String`).

### F-TR-011 - `open_text` updates `reported_title` without emitting `SetTitle`, so public callers of `open_text`/`open_path` get a permanently stale window title

- **Severity:** S4
- **Confidence:** high
- **Evidence:** `app.rs:197-209` sets `self.reported_title = self.title()` directly (line 208). `load_path` (`app.rs:365-370`) compensates by pushing `Effect::SetTitle` anyway, but `open_path`/`open_text` are public (`app.rs:187`, `app.rs:197`) and `App::open` (`app.rs:174-184`) never emits a title effect. Because `reported_title` already equals the new title, the app will not emit one later either.
- **Expected:** one owner for the title transition - either `open_text` emits the effect or it leaves `reported_title` alone.
- **Actual:** two inconsistent paths (one redundant, one missing); an embedder calling `open_path` gets a stale title that never heals.
- **Fix:** remove the direct assignment and let `load_path`/callers emit the title, or make `open_text` return effects; at minimum document that these methods do not emit a title effect.

## Strengths

- **Clean seam.** `App` owns all file/dirty/close policy and the host only translates messages and executes effects; the state machine is fully testable headlessly. The event/effect enums are flat, exhaustive and free of impossible enum variants (`Option<PathBuf>` for dialog round trips, `CloseChoice` for the prompt, `Discard` with only the one variant that still needs it).
- **The save-point model is the right direction.** Deriving dirty from `saved_text` instead of toggling a flag, promoting the *pending* text on `Saved`, ignoring stale `Saved`/`SaveFailed` via `pending_save.take()`, and keeping undo/redo as ordinary document changes closes the whole class of optimistic-dirty bugs the KU-win-017 review found. The lifecycle tests pin each of those behaviours.
- **`write_atomic`'s core is sound.** Sibling temp on the target's filesystem, `write_all`, `sync_all`, then rename; the target is untouched by every step that can fail, and the tests force failure before the write and at the rename. The Unix directory fsync is a correct extra.
- **The Win32 host is appropriately thin and safe about borrows.** No host borrow is held across a modal call, `IsWindow` guards each effect after a nested dispatch can destroy the window, `WM_CLOSE` routes through the app, paths travel as UTF-16 buffers, surrogate-pair `WM_CHAR`s are combined, and `WM_CHAR` goes through the keymap with modifiers instead of inserting directly (fixing the KU-win-017 policy split).
- **Good test shape.** 16 focused lifecycle tests on the real filesystem with unique scratch names (independent and parallel-safe), the randomized invariant/plan checks, and the `repro.rs` regressions for accepted findings. The report's test inventory matches what actually runs.
- **Honest report.** It states that the Win32 host and CI/script are unverified on this host, and lists the synchronous save, rename-over-open-file and `saved_text` limitations rather than hiding them.

## Verdict

**Request changes (small, targeted).** The unit meets its acceptance criteria on everything runnable on this host (build, GNU check, clippy both targets, fmt, `kern-shell` tests) and the design is a real improvement over KU-win-017. Two latent state-machine holes should be fixed before the background-save host shape arrives - F-TR-001 (a close approved for save discards later edits) and F-TR-002 (Save As during a pending save re-points the document at a file never written) - and F-TR-003 is a reachable title drift of the same class as the accepted F-AR-001. F-TR-004..011 can be follow-ups, with F-TR-005 (metadata preservation) and F-TR-007 (flaky CI gate) worth doing before relying on the Windows signal. No finding is a blocker for the synchronous M1 host; the verdict is about the API contract the unit documents.
