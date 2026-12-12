# KU-win-037 finding triage (2026-12-12)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 / F-RR-001 (S3/Medium)** The `RUST_BACKTRACE=1` hint (panic record and `USAGE.md`) is dead advice: the custom hook replaces the default hook but never captures a backtrace, so even debug builds lose it. Fix: capture `std::backtrace::Backtrace::capture()` in the hook and append it to the log (and reword the hint if capture is disabled).
- **F-AR-004 / F-TR-002 (S3 Windows-only / Low)** The panic hook's `MessageBoxW` runs a nested message loop while `with_host`'s `&mut Host` is live, so a dispatched `WM_PAINT`/timer can re-enter `wndproc` and alias the borrow. Fix: show the box from a joined helper thread (or post a message after dispatch returns).
- **F-AR-002 (S3)** `App::set_palette` applies unconditionally: under a Light theme the paint plan becomes the custom palette while the sheet says "Light", and an unchanged `SettingsChanged` early-returns instead of repairing it - contradicting the `theme.rs` invariant. Fix: only apply for `Custom`, and repair on unchanged settings events.
- **F-AR-003 / F-TR-003 (S3/Low)** Packaged docs link to `BRING-UP.md` and `benchmarks/README.md`, which are not staged in the zip (four dead links). Fix: stage them or remove the links from shipped docs.
- **F-AR S4 (panic record)** Concurrent panics glue records together with no thread/process/timestamp identity; a panicking display callback aborts the process (exit 134); pid-named scratch dirs make hook tests non-idempotent. Fix: one write of a complete record with timestamp/thread/pid, `catch_unwind` around the display callback, and an `AtomicU64` scratch suffix.
- **F-TR-004..006 / F-AR S4 (docs)** `USAGE` calls "Close picker" shortcut-less though the palette shows Esc; the shortcut doc test silently skips unparseable `Ctrl+...` chords (typos pass) and ignores Alt/README; `set_palette` doc contradicts behavior; USAGE overclaims ("every command", "a crash is reported", Enter-in-replace-field, short limitations list); the CI workflow comment still says the zip ships `README.md`; one sheet test hardcodes `custom_installed = false`.

## Deferred
- New document command, settings-sheet mouse, find-field editing, hover, custom palette editor, COM adapter, images/math/mermaid, accessibility, installer/signing - later units or declared limitations.

## Rejected
- None.
