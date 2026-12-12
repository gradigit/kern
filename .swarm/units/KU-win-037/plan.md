# KU-win-037 plan

## Approach A (chosen)
- `kern-shell/src/panic_hook.rs`: `install_panic_hook(log_path: Option<PathBuf>)` using `std::panic::set_hook`, formatting `panic at <loc>: <msg>` plus a backtrace hint, appending to the log (create dirs), and writing to stderr when available; `Once` guard for idempotency; the previous hook is not chained to avoid recursion.
- Log path: `panic_log_path()` from `LOCALAPPDATA`/`%TEMP%` on Windows, `XDG_STATE_HOME`/`~/.local/state` on Unix, overridable by env for tests.
- `ThemeChoice::Custom` fallback: when the host has no custom palette, `Palette::for_choice(Custom)` returns `Palette::dark()`; the settings sheet shows "(custom - not installed, using dark)". A test pins it.
- Docs: rewrite `USAGE.md` from the real keymap/command table; add `README.windows.md`; update `BRING-UP.md` limitations; `package-windows.ps1` stages both plus LICENSE.
- Structural tests: parse the shortcut table from `commands.rs` and assert each documented shortcut string appears in `USAGE.md`; assert `USAGE.md` does not contain the startup-dialog claim; assert the packaging script references the Windows README.

## Approach B (rejected)
- Chaining the previous panic hook: risk of infinite recursion with the default hook.

## Risks
- Panic-hook tests must not trigger a real panic in the shared test process without catching it; use `catch_unwind` and an injected log path in a temp dir under the repo scratch dir.
- Shortcut doc test could be brittle; keep it to a curated list.
- PowerShell staging can't run here; structural test on the script text only.

## Rollback
Revert the commit; docs and hook are additive.
