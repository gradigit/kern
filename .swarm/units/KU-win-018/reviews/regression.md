# KU-win-018 regression review

- Unit: KU-win-018 (file lifecycle M1)
- Baseline commit: `f3a93de` (KU-win-017 accepted)
- Reviewed tree: uncommitted KU-win-018 changes in `~/Projects/kern`
- Date: 2026-12-09

## Verdict: pass-with-findings

No regression in the KU-win-017 shell behavior, no test was removed or weakened, the
workspace test count grew by exactly the 23 new tests (471 -> 494 passed, 1 ignored
unchanged), the GNU-target check still passes, `windows/Cargo.toml` and
`windows/Cargo.lock` are untouched, and every changed path is in OWN scope (plus
the orchestrator's `.swarm/program.md`). The findings are minor behavioral notes on
the new code, not blockers.

## Findings

### F-RR-001 - Saving now replaces the file instead of updating it (metadata loss)

- Severity: S3
- Confidence: high (code inspection; no Windows host needed to reason about it)
- Evidence: `windows/crates/kern-shell/src/file.rs:54-61` (`File::create(temp)` then
  `std::fs::rename(temp, path)`), used for every save by
  `windows/crates/kern-shell/src/win32.rs:375-389` (`Effect::Save` -> `write_atomic`).
- Expected: a save updates the document file in place, as KU-win-017's
  `std::fs::write` did: the inode, permission bits, ACLs, owner and hard links survive,
  and a symlinked document path writes through to the target.
- Actual: the target is replaced by a brand-new file created from the umask defaults.
  A `0600` file becomes `0644` (or whatever the umask allows), extended ACLs and the
  owner are dropped, hard links are broken, and saving a document opened through a
  symlink replaces the symlink with a regular file instead of updating the target.
  This is inherent to the planned temp-file + rename design, but the metadata side
  effect is not mentioned in the plan or report.
- Suggestion: copy the target's permissions onto the temp file before the rename
  (`std::fs::metadata(path)` -> `set_permissions(temp)`), and either resolve a
  symlinked target before writing or document the new behavior. Everything else
  about the atomic write (original intact on failure, fsync, sibling temp) checked
  out.

### F-RR-002 - Save As during a pending save re-paths the document without saving it

- Severity: S4 (state-machine edge case; not reachable through the Win32 host, which
  saves synchronously)
- Confidence: high for the code path, low for real-world reachability
- Evidence: `windows/crates/kern-shell/src/app.rs:318-326` sets `self.path` before
  calling `save()`, and `save()` returns early while a write is in flight
  (`app.rs:419-424`).
- Expected: choosing a Save As path either starts a write to that path or leaves the
  document path unchanged.
- Actual: when `pending_save` is `Some`, the path (and the title) switch to the new
  file, no save is requested for it, and the next `Event::Saved` promotes the *old*
  write's text to the save point - the document can end up clean at a path that was
  never written. Suggested fix: ignore `SaveAsPath` while a save is pending, or queue
  the new path and save when the pending confirmation arrives.
- Note: the host performs `write_atomic` and dispatches `Saved` inside the same
  `apply_effects` loop, so a user cannot interleave the dialog in practice; it is a
  headless-sequence inconsistency rather than a live data-loss path.

### F-RR-003 - The new Windows CI job inherits the timing-sensitive kern-bench gate

- Severity: S4
- Confidence: high that the failures are load-dependent; medium for the CI impact
- Evidence: during this review `cargo test --workspace` failed twice in
  `kern-bench` `tests/cli_contract.rs` (`exit_0_on_a_stable_run` at line 114 and
  `json_combines_with_save_and_compare_baseline` at line 156, both `Some(1)` instead of
  `Some(0)`) while another cargo build ran concurrently; the same suite passed
  (7/7) when the machine was idle, and the baseline tree also passes 7/7. Logs:
  `.swarm/scratch/KU-win-018/current-test.log`, `baseline-test.log`.
- Expected: a green workspace test run.
- Actual: the variance-gate tests are timing sensitive and flake under machine load.
  Nothing in KU-win-018 touches `kern-bench`, so this is pre-existing, not a
  regression of this unit - but `.github/workflows/windows.yml:39-40` runs
  `cargo test --workspace` on shared `windows-latest` runners, so the new CI job will
  hit the same flake.
- Suggestion: retry or isolate those tests in CI (or run the workspace tests with
  `--test-threads=1`), rather than treating a red Windows job as a shell regression.

### F-RR-004 - Temp name lengthens the path on Windows (long-path risk)

- Severity: S4
- Confidence: medium (needs a Windows host without long-path opt-in to confirm)
- Evidence: `windows/crates/kern-shell/src/file.rs:42-49` builds
  `.<name>.tmp-<pid>-<counter>` next to the target; the dialogs were deliberately
  sized for long paths (`win32.rs`, 32768-unit buffers).
- Expected: a document path that `std::fs::write` could handle still saves.
- Actual: the temp name adds roughly 10-20 characters, so a path close to `MAX_PATH`
  can fail at temp creation even though the target path itself was accepted. The
  failure is reported cleanly (SaveFailed, original intact), so it is a usability
  edge, not data loss. A shorter temp suffix (`.<name>.tmp`) would reduce it.

## Test comparison

Baseline was measured by exporting `f3a93de:windows/` into
`.swarm/scratch/KU-win-018/baseline-windows` and running the same commands there.

| Suite | Baseline (f3a93de) | Current | Delta |
|---|---|---|---|
| workspace total | 471 passed, 1 ignored | 494 passed, 1 ignored | +23 |
| kern-shell lib (unit) | 1 | 8 | +7 (`file.rs`) |
| kern-shell app.rs | 6 | 6 | 0 |
| kern-shell file_lifecycle.rs | 0 | 16 | +16 |
| kern-shell paint_plan.rs | 6 | 6 | 0 |
| kern-shell randomized.rs | 2 | 2 | 0 |
| kern-shell repro.rs | 5 | 5 | 0 |
| kern-shell subtotal | 20 | 43 | +23 |
| kern-core, kern-layout, kern-view, kern-bench | 451 passed, 1 ignored | 451 passed, 1 ignored | 0 |

Test names diffed between the two trees: 23 additions, 0 removals, and exactly one
rename (`untitled_save_reports_instead_of_writing` ->
`untitled_save_asks_for_a_path`, matching the intended Save As change).

## Checks

1. KU-win-017 repro tests preserved: all five pass.
   - Save ordering/title: `f_ar_001_a_failed_save_never_leaves_a_clean_title`,
     `f_ar_001_a_confirmed_save_clears_the_title` - byte-identical to the baseline.
   - Empty document caret: `f_ar_003_an_empty_document_paints_a_caret_line` -
     byte-identical.
   - Dirty guard on open: `f_ar_004_opening_over_a_dirty_document_is_not_silent` -
     byte-identical.
   - Dirty guard on close: `f_ar_004_closing_a_dirty_window_asks_first` - updated
     for the intended close prompt. The old assertion
     (`[ConfirmDiscard(Discard::Quit)]`) is replaced by `[ConfirmClose]`, and the
     test now additionally asserts that Cancel keeps the document text and that
     Discard closes. This is a stronger test of the same intent (ask first, keep the
     work until the answer), not a weakened one.
2. All previous suites pass (see table). The only observed failures were the
   load-dependent kern-bench ones in F-RR-003, which pass serially and at baseline.
   `cargo clippy --workspace --all-targets -- -D warnings` and
   `cargo fmt --all -- --check` are clean.
3. `windows/Cargo.toml` and `windows/Cargo.lock`: unchanged (`git status` empty for
   both). The only manifest change is one additive `windows-sys` feature
   (`Win32_UI_Controls_Dialogs`) in `windows/crates/kern-shell/Cargo.toml`, which does
   not change the lockfile.
4. GNU target: `cargo check --workspace --target x86_64-pc-windows-gnu` passes, and
   the extra `cargo clippy --workspace --all-targets --target
   x86_64-pc-windows-gnu -- -D warnings` is clean too.
5. Scope: modified/untracked paths are `.swarm/program.md` (orchestrator, allowed),
   `windows/crates/kern-shell/{Cargo.toml,src/{app,file,lib,win32}.rs,
   tests/{app,file_lifecycle,randomized,repro}.rs}`,
   `windows/scripts/smoke-windows.ps1`, `.github/workflows/windows.yml` and
   `.swarm/units/KU-win-018/`. No DENY path is touched; no other crate changed.

## Notes / limitations

- The Windows host code (`win32.rs`) and the PowerShell script are type-checked only
  on this Linux host; the dialog, message box and launch behavior need the Windows
  smoke run the report describes. That is the documented KU-win-017/018 limitation,
  not a regression.
- Intended behavior changes worth recording: `Ctrl+Shift+S` now means Save As
  (previously a plain save), `Dispatch::Quit` and `Effect::Quit` are gone
  (`Effect::Close` + `CloseChoice` replace them), and `is_shell_shortcut` is replaced
  by `shell_shortcut`. No stale references remain in the workspace.
- Scratch evidence (test logs, baseline export) lives in
  `.swarm/scratch/KU-win-018/`; no repository file was modified by this review.
