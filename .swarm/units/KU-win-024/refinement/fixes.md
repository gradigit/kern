# KU-win-024 finding triage (2026-12-10)

## Accepted (fix now)
- **F-TR-002 (Medium) / adversarial** The package/CI step only checks that the exe exists; if `rc.exe` is not discovered on the runner, `build.rs` warns and CI silently uploads a zip without manifest/icon/version. Fix: verify the built exe's version resource (ProductName Kern, FileVersion matching the crate) before zipping; fail the package step if absent.
- **Test hardening (adversarial)** The 12 packaging tests stayed green under mutations: wrong manifest namespace/value names, wrong Common Controls token, commented-out settings, dropped OS GUIDs, corrupt PNG, commented-out rc lines. Fix: comment-aware parsing, exact namespace/value assertions, inflate every ICO PNG IDAT and compare to IHDR sizes, and assert rc directives are active (not inside comments).
- **F-TR Lows** Add `trustInfo`/`requestedExecutionLevel level="asInvoker"`; wire `gen-icon.py --check` into CI; add `rerun-if-env-changed=RC`; test the `rc.exe`/windres discovery logic; single-source the version; make the packaging script honor `-Configuration` and clean the stage dir; pin the windres target env for `RC`; fix overstated manifest comments; document or fix PNG entries for small icons.
- **Adversarial / product** `WNDCLASSW.hIcon` is null: load the embedded icon (`LoadIconW`) so the title bar and Alt-Tab show it.
- **Regression advisory** Ensure the pre-existing untracked `windows/.swarm/` scratch is not swept into the commit.

## Deferred
- MSIX/Inno/WinGet installer, code signing, auto-update, file associations - later packaging unit.
- Renderer R1/R2, benchmark harness, Windows bring-up validation - later units.

## Rejected
- None.
