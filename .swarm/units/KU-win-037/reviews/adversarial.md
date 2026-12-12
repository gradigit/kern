# KU-win-037 adversarial review - panic visibility, docs/packaging truth, `Custom` fallback

- **Unit:** KU-win-037 - panic hook + display, Windows user docs, packaging truth, `ThemeChoice::Custom` fallback
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-12
- **Scope reviewed:** `windows/crates/kern-shell/src/{panic_hook,theme,app,settings_sheet,win32}.rs`, `windows/crates/kern-shell/tests/{panic_hook,docs,packaging,settings,settings_sheet}.rs`, `windows/{USAGE.md,README.windows.md,BRING-UP.md}`, `windows/scripts/package-windows.ps1`, `KU-win-037/{brief,plan,build/report}.md`
- **Severity:** S1 = blocking (wrong results, panic, data loss, security) · S2 = major · S3 = minor but worth fixing · S4 = nit / observation
- **Verdict:** **pass-with-findings** - the fallback, the normal palette paths and the documented shortcuts survived probing, and no S1/S2 defect was found. Four S3s are worth fixing before this is called honest: the `RUST_BACKTRACE=1` hint is dead advice (the hook never prints a backtrace), `App::set_palette` overrides a built-in theme and contradicts the new invariant, the packaged docs link to files the zip does not contain, and the panic message box can re-enter the host while a `&mut Host` borrow is live (Windows-only, reasoned).

Adversarial probing used two scratch binaries (no repository source modified):

- `.swarm/scratch/KU-win-037/panic_probe.rs` - the real `panic_hook.rs` compiled against a stub `crate::config::Platform`, run once per mode (the hook is global and one-shot). Modes: unwritable log, non-string payload, panicking display callback, 8 barrier-synchronized panicking threads, environment path matrix.
- `.swarm/scratch/KU-win-037/palette_probe.rs` - compiled against the built `kern-shell` rlib (`rustc --extern kern_shell=...`), probing `App::set_palette` and the painted sheet row.

Gates re-run in this checkout: `cargo test -p kern-shell --lib --test panic_hook --test docs --test packaging --test settings --test settings_sheet` -> 124 + 1 + 5 + 32 + 23 + 23 passed, 0 failed.

## Findings

### F-AR-001 - S3 - confidence: high

**Where:** `windows/crates/kern-shell/src/panic_hook.rs:105-115` (`format_panic_record`), `:149-178` (`report_panic`), `:187-200` (the hook replaces the default one); `windows/USAGE.md:125-126`; `windows/crates/kern-shell/tests/panic_hook.rs:54`.

**Evidence:** the record says `hint: set RUST_BACKTRACE=1 and run kern-shell from a terminal for a backtrace`, and USAGE repeats it, but the installed hook never reads `RUST_BACKTRACE` and never captures a `std::backtrace::Backtrace`. Because it replaces the default hook, setting `RUST_BACKTRACE=1` now produces *no* backtrace at all - even in a debug build with a console, where the default hook would have printed one. The integration test only asserts that the hint text is present, not that a backtrace appears, so it pins the false promise.

**Repro:** `RUST_BACKTRACE=1 .swarm/scratch/KU-win-037/panic_probe nonstring` -> the record and the hint line, no stack frames (the default hook would have printed them).

**Expected / actual:** expected `RUST_BACKTRACE=1` (as the hint and USAGE say) to yield a backtrace; actual it changes nothing.

**Fix:** capture `std::backtrace::Backtrace::capture()` in the hook and append it to the record (it honours `RUST_BACKTRACE`), or stop claiming it: reword both the record and USAGE (e.g. "run a debug build under a debugger"), or only install this hook when stderr is absent and chain the default hook otherwise.

### F-AR-002 - S3 - confidence: high

**Where:** `windows/crates/kern-shell/src/app.rs:1392-1406` (`set_palette`), `:709-712` (field contract), `:1452-1475` (`with_config`), `:1878-1880` (unchanged config returns early), `:1917-1923` (`SettingsChanged` resolution), `:3997` (sheet value); `windows/crates/kern-shell/src/theme.rs:217-227` (the "built-ins can never leak" invariant); `windows/crates/kern-shell/src/win32.rs:778` (host builds its initial palette independently), `:969-996` (`Effect::SetPalette`).

**Evidence:** `set_palette` does `self.custom_palette = Some(palette); self.palette = palette;` unconditionally. Under the default Light theme this paints the host palette while the config still says Light, and the settings row still reads `Light`. Re-sending the unchanged Light config does not repair it (`apply_settings_with` returns early when `config == self.config`), and no `Effect::SetPalette` is emitted because the app palette did not change from the host's point of view. A host that follows the doc and rebuilds its brushes when it installs the palette then paints custom colors under a "Light" label; a host that does not is left with app and window palettes that disagree. `theme.rs` explicitly promises "a built-in choice always resolves to its own palette, so a stale installed palette can never leak into Light, Dark or High Contrast"; the direct API breaks that promise.

**Repro:** `.swarm/scratch/KU-win-037/palette_probe` output:

```
after set_palette: theme=Light palette_bg=Color { r: 1, g: 2, b: 3 } plan_bg=Color { r: 1, g: 2, b: 3 }
sheet theme row: label="Theme" value="Light"; painted palette_bg=Color { r: 1, g: 2, b: 3 }
after unchanged SettingsChanged: palette_bg=Color { r: 1, g: 2, b: 3 } effects=[]
```

**Expected / actual:** expected the installed palette to be remembered and only applied while the choice is `Custom` (as both doc comments say); actual it applies under any theme and the sheet then labels the paint wrongly.

**Fix:** `self.custom_palette = Some(palette); if self.config.theme == ThemeChoice::Custom { self.palette = palette; }` (the host that installs a palette owns its brushes anyway), and add a test that calls `set_palette` under a built-in theme.

### F-AR-003 - S3 - confidence: high

**Where:** `windows/scripts/package-windows.ps1:88-125` (the staged set); `windows/README.windows.md:15,40-44`; `windows/USAGE.md:130`.

**Evidence:** the zip stages exactly `kern-shell.exe`, `LICENSE`, `README.windows.md` and `USAGE.md`. The packaged README links `BRING-UP.md` (line 15 and 42) and `benchmarks/README.md` (line 44); the packaged USAGE says "The authoritative list is in [`BRING-UP.md`](BRING-UP.md)". None of those targets are in the zip, so every link is dead in the artifact users actually receive - and the README tells them the bring-up contract is in one of the missing files. `tests/packaging.rs:595-619` checks the script text and that the two docs exist in the repo, never the shipped docs' link targets against the staged set.

**Repro:** static - compare `Copy-Item` targets in the script with the link targets in the two staged docs.

**Expected / actual:** expected the packaged documentation's links to resolve inside the package; actual four dead link instances (the README's `BRING-UP.md` twice and `benchmarks/README.md` once, USAGE's `BRING-UP.md` once) over two missing targets.

**Fix:** stage `BRING-UP.md` (and, if the README keeps the link, `benchmarks/README.md`), or rewrite the shipped docs so they do not link unstaged files (inline the limitations or point at the repository).

### F-AR-004 - S3 - confidence: medium

**Where:** `windows/crates/kern-shell/src/win32.rs:111-127` (hook closure calls `MessageBoxW`), `:828-842` (`with_host` creates `&mut Host`), `:844-855` (`dispatch` holds that borrow across `app.handle`), `:857-861` (the file's own rule: no host borrow across a message-pumping effect), `:193-199` (`wndproc`).

**Evidence:** the hook runs at the panic site, before unwinding. A panic inside `host.app.handle(event)` - the most likely place for one - leaves the `&mut Host` from `with_host` live in the suspended stack frame. `MessageBoxW` starts a modal loop that dispatches messages to this thread's windows; a `WM_PAINT`, timer or activation message re-enters `wndproc`, which calls `with_host` again and materializes a second `&mut Host` for the same allocation (aliasing UB). A re-entrant `WM_PAINT` also reuses the GDI back buffer while the first frame may be mid-draw. Normal message boxes in `apply_effects` deliberately run outside any host borrow; the panic path bypasses that rule. This is Windows-only and could not be executed here.

**Repro:** static; on Windows: panic inside any `with_host` closure while a message is pending (e.g. during a paint), then observe the box's nested loop.

**Expected / actual:** expected the panic display to run outside any host borrow (after unwind, or from another thread); actual it can re-enter the host while a `&mut Host` is live. If confirmed on a real machine this is S2.

**Fix:** in the hook, only record/set a flag; show the box from a separate thread (`std::thread::spawn` + `MessageBoxW`) or after unwinding at a safe boundary (wrap the message loop or the wndproc dispatch in `catch_unwind`). A reentrancy guard in `with_host` would at least make it fail deterministically instead of silently aliasing.

### F-AR-005 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/panic_hook.rs:121-135` (`append_panic_record`: two `write_all` calls, no lock); `:105-115` (record format has no thread, process or timestamp).

**Evidence:** concurrent panics interleave: the record write and the newline write are separate syscalls, so another thread can append between them. The probe with 8 barrier-synchronized panicking threads produced records glued onto the previous hint line in every run:

```
hint: set RUST_BACKTRACE=1 and run kern-shell from a terminal for a backtracepanic at ... thread 6 panic
hint: ... backtracepanic at ... thread 0 panic
```

All 8 records were present, but two pairs share a line (`concurrent-1.log:3-4`). The record also has no thread id, so even a clean file cannot attribute a panic to a thread, and multiple app instances append to the same `%LOCALAPPDATA%\Kern\panic.log` with no process id or timestamp.

**Repro:** `KERN_SCRATCH=$PWD/.swarm/scratch/KU-win-037 .swarm/scratch/KU-win-037/panic_probe concurrent` (repeat a few times).

**Expected / actual:** expected one unambiguously separated record per panic; actual records can merge and carry no identity.

**Fix:** build `format!("{record}\n")` once and write it with a single `write_all`, optionally serializing appends with a static `Mutex` (ignore poisoning); include the thread name/id and a timestamp in the record.

### F-AR-006 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/src/panic_hook.rs:149-178` (`show(&shown)` at `:177`), `:154-158` (the "`show` must not panic" contract).

**Evidence:** a panicking display callback aborts the process: the probe exits 134 with `thread panicked while processing panic. aborting.` The contract is documented but unenforced, and the unit's own test callback contains `sink.lock().expect("shown lock")` - a poisoned mutex would turn a panic report into an abort. That is the one failure mode a crash reporter must not add.

**Repro:** `.swarm/scratch/KU-win-037/panic_probe show-panics; echo $?` -> `134`.

**Expected / actual:** expected the original panic to be reported even if the display callback misbehaves; actual the process aborts.

**Fix:** wrap `show` in `std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| show(&shown)))` inside `report_panic` (a panic that does not escape the hook cannot abort), or pin the abort contract with a deliberate test if it is intended.

### F-AR-007 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/panic_hook.rs:13-19` and `windows/crates/kern-shell/src/panic_hook.rs:293-309` (scratch dir named only by `std::process::id()`).

**Evidence:** the directories are never cleaned and the log is opened in append mode. The integration test asserts exactly one `panic at` in the log; the unit test asserts the log is exactly `"first\nsecond\n"`. On a rerun that reuses the pid (the scratch tree persists across runs and pids are recycled), both see the previous run's content and fail. The existing scratch tree already contains dozens of `panic-hook-<pid>` and `panic-hook-append-<pid>` directories.

**Repro:** pre-populate `.swarm/scratch/KU-win-037/panic-hook-append-<future pid>/nested/panic.log`, or simply run until a pid is reused.

**Expected / actual:** expected each run to start from an empty log; actual it appends to a leftover one.

**Fix:** make the directory unique per run (timestamp + counter, or a `tempfile`-style random suffix) or delete the log before the test.

### F-AR-008 - S4 - confidence: high

**Where:** `windows/crates/kern-shell/tests/docs.rs:60-70` (`documented_chords`), `:72-84` (existence only), `:127-143` (startup blacklist), `:145-174` (capability allowlist); `windows/crates/kern-shell/tests/packaging.rs:595-619`.

**Evidence:** the doc tests can pass with a false doc:

- Only backticked `Ctrl+...` spans are checked. `Alt+R`/`Alt+A`, `Shift+Tab`, `Home`/`End`, `Enter`, `Esc` and the mouse chords are unvalidated: a USAGE row `| \`Alt+R\` | Replace all |` (swapped with Alt+A) passes every test.
- Existence, not semantics: `\`Ctrl+O\` opens the command palette` passes because Ctrl+O is handled.
- The startup check is a three-phrase blacklist plus `contains("untitled")`: "Kern prompts you for a document at launch" passes.
- `SHIPPED_CAPABILITIES` is two exact strings; lowercase "rows are keyboard-only" would pass.
- `README.windows.md`, the other shipped doc, is never checked.
- The packaging test asserts script substrings; a second `Copy-Item $repoDir\README.md` elsewhere in the script would not trip the negative assertion.
- `.github/workflows/windows.yml:55-56` still says the zip carries `README.md`, and no test reads that comment.
- The Windows rule of `panic_log_path_for` is only exercised with host-absolute (Unix) bases on the Linux CI, as its own test comment admits.

**Repro:** mutate a copy of USAGE with the swapped Alt row or the "prompts you for a document" sentence and run the test logic - all assertions still hold.

**Expected / actual:** expected the tests to pin the documented table to the real keymap in both directions and to guard every shipped doc; actual they catch only the specific old falsehoods.

**Fix:** parse the USAGE tables into (chord, action) rows and compare against a code-derived binding table; assert every `keymap`/`shell_shortcut` binding is documented; validate `README.windows.md`; assert packaged-doc link targets against the staged file set; check the CI comment and the real Windows path rule under `cfg(windows)`.

### F-AR-009 - S4 - confidence: high

**Where:** `windows/USAGE.md:65` (Enter row), `:87-91` ("every command"), `:118-126` ("a crash is reported"), `:128-133` (short limitations list).

**Evidence:**

- `Enter` in the replacement field replaces the current match (`app.rs:2052-2054`), but the table says `Enter` / `Shift+Enter` always walk matches.
- The palette lists 11 registry commands (`commands.rs:154-227`), not "every command": Undo, Redo, Cut, Copy, Paste and Select all are not in it.
- Only panics are reported. A stack overflow, an abort or an access violation (plausible in the unsafe Win32 host) still disappears; the hook also says "will close" for a caught panic.
- The "short version" omits several authoritative BRING-UP limitations (find fields keyboard-only, bidi, custom-palette persistence, panic-log rotation, Latin-1 upgrade), yet the next sentence says anything not on the list is a bug.

**Expected / actual:** expected the shipped doc to claim only what the code guarantees; actual four claims are wider or narrower than the implementation.

**Fix:** say "the palette lists the command registry", "a panic is reported", document the Enter-in-replacement behavior, and point "anything not listed" at BRING-UP explicitly rather than at the summary.

## What held up

- **Panic log path selection.** Windows `LOCALAPPDATA`, Unix `XDG_STATE_HOME`, `HOME/.local/state` fallback, and empty/relative/missing values treated as unset all behave as documented; `KERN_PANIC_LOG` empty falls back, a relative value is accepted verbatim (documented), and a non-UTF-8 value (`bad\xFFname`) is carried as an `OsStr` path without loss.
- **Record formatting.** `&'static str` and `String` payloads are read, a non-string payload becomes `<non-string panic payload>`, a missing location becomes `<unknown location>`, and multi-line/odd messages do not panic.
- **Append and error reporting.** The parent directory is created, the file is never truncated, the record is synced, and an unwritable path is reported in the shown text with the path and OS error (`File exists (os error 17)` in the probe) instead of being lost.
- **One-time install.** The `Once` guard makes the second call a no-op (`false`), its path is never created and its callback never runs; the repo test would abort if the guard were broken.
- **Hook body safety.** No `unwrap`/`expect` inside the hook path, stderr write errors ignored, I/O errors returned - the only escaping-panic source is the caller's `show` (F-AR-006).
- **Palette resolution.** `for_choice`/`for_choice_with` are total; built-ins ignore an installed palette; `Custom` uses it or Dark; `Config` round-trips `custom`; `Effect::SetPalette` precedes the read-only warning; a read-only config still applies the palette in memory; the sheet label and paint agree on the normal paths (the direct-`set_palette` path is F-AR-002).
- **Docs.** USAGE is honest about startup (argument opens, no argument is untitled), every backticked Ctrl chord it contains is handled, the macOS README and the old inline heredoc are gone from the package script, and BRING-UP's overlay-mouse/panic limitations no longer deny shipped capability.
- **Scope.** Changed files are inside the unit's OWN scope; `Cargo.toml`/`Cargo.lock` are untouched.

**Verdict: pass-with-findings.** No S1/S2 defect: the `Custom` fallback is defined and painted consistently, the panic hook records and displays panics without recursive failure, and the rewritten docs are materially truer than before. The S3s are the dead `RUST_BACKTRACE=1` promise, `set_palette` leaking a palette into built-in themes (with a sheet that then lies), dead links in the packaged docs, and the Windows-only message-box reentrancy hazard; the S4s are concurrent record interleaving without identity, the unenforced no-panic contract of the display callback, pid-based scratch directories, the shortcuts/semantics the doc tests cannot catch, and the remaining USAGE overclaims.
