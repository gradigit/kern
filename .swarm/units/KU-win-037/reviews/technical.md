# Technical review - KU-win-037

Unit: docs + packaging truth + panic visibility + `ThemeChoice::Custom` fallback.
Reviewer role: technical (read-only review; no repo files modified).
Date: 2026-12-12.

## Verification run on this host

Reproduced from `windows/` (logs under `.swarm/scratch/KU-win-037/`):

| Gate | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo test --workspace --no-fail-fast` | exit 0 - 76 "test result: ok" blocks, 1,165 passed, 0 failed (matches the build report exactly) |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (only the pre-existing `windres` warning) |

The build report's gate section is accurate; nothing was overstated there.

## Findings

### F-TR-001 - The backtrace hint promises something the installed hook never produces
- Severity: Medium
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/panic_hook.rs:109-115` (record ends with `hint: set RUST_BACKTRACE=1 ... for a backtrace`), `panic_hook.rs:187-200` (`install_panic_hook` replaces the hook through `set_hook`), `windows/USAGE.md:125-126` ("Set `RUST_BACKTRACE=1` and run from a terminal for a full backtrace").
- Expected: a user following the hint gets a backtrace (or the hint names a mechanism that actually works).
- Actual: `RUST_BACKTRACE` is only honored by the default panic hook (and by `Backtrace::capture()`). The custom hook neither prints nor captures a backtrace, so it fully replaces the only code that would have honored the variable. Running from a terminal does not change that; the release GUI build also has no console unless stderr is redirected. The hint is therefore dead advice in exactly the binary it is shown in.
- Fix: in `report_panic`, capture `std::backtrace::Backtrace::capture()` and append it when enabled (it respects `RUST_BACKTRACE`, needs no new dependency), or reword the hint to "run under a debugger" and correct `USAGE.md`. Capturing is the better fix because it makes the hint true.

### F-TR-002 - The panic message box pumps messages while `&mut Host` is alive
- Severity: Low
- Confidence: Medium
- Evidence: `windows/crates/kern-shell/src/win32.rs:114-127` (`MessageBoxW` inside the panic hook), `win32.rs:835-842` (`with_host` hands out `&mut *pointer`), `win32.rs:849-855` (`dispatch` runs `host.app.handle(event)` inside that borrow), `win32.rs:857-862` (the host's own rule: no borrow held across an effect that pumps messages).
- Expected: the message-pumping rule holds on the panic path too - no modal box while a `&mut Host` is borrowed.
- Actual: a panic inside `app.handle` runs the hook with the borrow still live. `MessageBoxW`'s modal loop dispatches messages to the same thread, and because the box has a null owner the app window is not disabled, so a click/paint can re-enter `wndproc` and `with_host` creates a second `&mut Host` (aliasing UB under Stacked Borrows); a nested panic aborts without a second box.
- Fix: show the box from a joined helper thread (the GUI thread stays blocked and never pumps), or defer display until after unwinding; at minimum document the accepted tradeoff next to the hook installation.

### F-TR-003 - Packaged docs link to files the package does not contain
- Severity: Low
- Confidence: High
- Evidence: `windows/scripts/package-windows.ps1:91-95` and `:122-125` (only `kern-shell.exe`, `LICENSE`, `README.windows.md`, `USAGE.md` are staged), `windows/README.windows.md:15` and `:42-45`, `windows/USAGE.md:130`.
- Expected: every link in a shipped document resolves inside the zip.
- Actual: the shipped README links `BRING-UP.md` and `benchmarks/README.md`, and the shipped USAGE calls `BRING-UP.md` authoritative - none of those files are in the zip, so the links are dead for package users.
- Fix: stage `BRING-UP.md` (and either stage `benchmarks/README.md` or drop that link), or make the references plain text in the docs.

### F-TR-004 - USAGE lists `Close picker` as shortcut-less, but the palette shows `Esc`
- Severity: Low
- Confidence: High
- Evidence: `windows/USAGE.md:89-91`, `windows/crates/kern-shell/src/commands.rs:214-220` (`detail: Some("Esc")`), `windows/USAGE.md:83` (Escape closes a picker).
- Expected: the parenthetical names commands that really have no chord.
- Actual: `Close picker` is displayed with `Esc`, and Escape does close the picker.
- Fix: drop it from the parenthetical (keep `Quit` and `Clear recent files`).

### F-TR-005 - The shortcut doc test silently skips unparseable `Ctrl+...` chords
- Severity: Low
- Confidence: High
- Evidence: `windows/crates/kern-shell/tests/docs.rs:60-70` (`filter(|span| span.starts_with("Ctrl+") && key_event(span).is_some())`), `tests/docs.rs:72-84`, `build/report.md:100-101` ("no invented shortcut").
- Expected: a backticked `Ctrl+...` span that is not a recognized mouse gesture fails the test (a typo like `Ctrl+Shfit+P`, an invented key like `Ctrl+Frobnicate`).
- Actual: any chord `key_event` cannot parse is dropped before validation, so the documented set can contain a misspelled or invented shortcut and the test still passes; the report's "no invented shortcut" is stronger than the test.
- Fix: keep an explicit allowlist for non-key gestures (`Ctrl+click`) and assert every other backticked `Ctrl+...` span parses and resolves through `shell_shortcut`/`keymap`.

### F-TR-006 - `set_palette` paints custom colors under a built-in theme, contradicting its doc
- Severity: Low
- Confidence: High
- Evidence: `windows/crates/kern-shell/src/app.rs:1392-1406` (doc: "It stays in effect while the theme choice is `Custom`"; body assigns `self.palette = palette` unconditionally), `app.rs:3957` (the paint plan uses `self.palette`), `app.rs:1467` and `:1917` (the paths that do resolve through `for_choice_with`).
- Expected: with `theme: Light`, `App::palette()` and the paint plan are `LIGHT` even if a custom palette was remembered.
- Actual: after `set_palette(custom)` the app paints custom colors while `config.theme` and the settings sheet still say Light; the mismatch lasts until the next settings event.
- Fix: `self.palette = Palette::for_choice_with(self.config.theme, Some(palette))` (still remembering it in `custom_palette`), or document that `set_palette` forces the palette until the next settings change and make the sheet reflect it.

## Strengths

- **Panic hook structure is sound.** `panic_log_path_for` is a pure selection over `(Platform, four env values)` with both platforms' rules tested from any host and no environment mutation; `panic_log_path` adds the override cleanly. `append_panic_record` creates the directory, appends without truncating, syncs, and returns I/O errors instead of panicking inside a hook. stderr is written with an ignored error rather than `eprintln!`. The `Once` guard and the "do not chain the previous hook" decision are explicitly documented and tested.
- **The panic-hook integration test is well isolated.** It lives in its own integration binary with one test, injects the log path instead of racing on env, uses `catch_unwind`, and proves the second install is a no-op with a callback that would abort the process if it were ever chained. The display sink is checked for one record naming the log path.
- **`Custom` fallback is honest at every layer.** `for_choice_with` keeps a stale installed palette out of Light/Dark/High Contrast; `with_config` and `SettingsChanged` both resolve through it; the host palette is remembered so returning to `Custom` restores it; the sheet says `Custom (not installed, using Dark)` only when it is actually true. The seeded oracles in `tests/settings.rs` and `tests/settings_sheet.rs` are written out independently of `for_choice`, and the policy is documented in `theme.rs` (module, variant, function), `settings_sheet.rs`, `USAGE.md` and `BRING-UP.md`.
- **Docs and packaging moved from generated text to tracked truth.** The inline USAGE heredoc that claimed a startup dialog is gone; packaging copies tracked files and fails when one is missing; `BRING-UP.md` was refreshed for 036's overlay mouse and the panic log instead of keeping stale denials; the docs tests derive from `COMMANDS`, `shell_shortcut` and `keymap` rather than duplicating the keymap.
- **The report is candid.** It separates "actually run here" from "type-checked only" and "not verifiable here at all", and the test count and gate output reproduce exactly.

## Design assessment (the explicit questions)

- **Panic hook for a GUI app?** Yes - log file + message box + defensive stderr is the right shape for a `windows_subsystem = "windows"` binary, and installing it before window creation is correct. The gaps are F-TR-001 (hint), F-TR-002 (modal re-entrancy), and the lack of a timestamp/version in the record.
- **Latency/telemetry path?** No. The latency log is an opt-in, size-capped CSV with a fixed timing schema; a panic is not a timing event, would corrupt the columns, and would be absent when the log is off. A separate panic log is the right call.
- **App version in the record?** Worth adding (one `env!("CARGO_PKG_VERSION")` and a timestamp make an appended record self-describing), but the exe's version resource and the bring-up capture list already record it, so this is an improvement, not a defect.
- **Theme fallback policy?** It is principled in the sense that matters: the painted theme is always defined and the UI never claims a theme it is not painting. The choice of Dark is arbitrary (and `Palette::default()` is still Light), but it is specified, documented and tested; the label is what makes it honest.

## Open questions (non-blocking)

- The panic record carries no timestamp or version; with an append-only log, two crashes are hard to order or attribute. Consider `Kern <version> <timestamp>` in the record.
- `append_panic_record` writes the record and the newline in two calls; concurrent panics on different threads could interleave. The GUI host spawns no threads today, so this is latent.
- The hook does not terminate after displaying. On the UI thread the `extern "system"` boundary aborts anyway, but the box says "will close" - that would be wrong for a panic on another thread. Decide abort-vs-continue before adding threads or automation.
- The integration test's scratch directory is keyed only by process id and is never truncated; a recycled PID would break the exact-count assertions. Truncating the log at test start (or a unique suffix) removes the flake.
- `tests/docs.rs` covers `USAGE.md` and `BRING-UP.md` only; the new shipped `README.windows.md` has no consistency test, and the Ctrl-only parser does not check `Alt+R`/`Alt+A`/`Tab`/`Enter`/`Esc`.
- `USAGE.md` has no section for IME composition, the status line or DPI behavior (the deleted inline USAGE mentioned DPI awareness and long paths). Consider a short section or a pointer.
- In the find strip, Enter in the replacement field replaces one match, but the USAGE table says Enter walks matches; add the nuance.
- `Compress-Archive -Path $stageFull` most likely embeds the stage folder as the zip root; confirm on Windows whether the intended layout is flat or nested (uncertain, cannot run PowerShell here).
- `.swarm/program.md` is modified in the working tree outside this unit's OWN scope (swarm bookkeeping, "in progress"); make sure it is committed as orchestration state, not attributed to the unit.

## Verdict

**ACCEPT with non-blocking findings.** All acceptance criteria are met and reproduced on this host (release build, 1,165 workspace tests, clippy `-D warnings`, fmt, GNU-target check), the panic hook and `Custom` fallback are real improvements, and the docs/packaging work replaces generated claims with tracked truth. F-TR-001 is the one I would fix before the unit lands (it is small: capture the backtrace or reword the hint and USAGE); F-TR-002 should at least be recorded as a known design risk; F-TR-003 through F-TR-006 are low-severity polish.
