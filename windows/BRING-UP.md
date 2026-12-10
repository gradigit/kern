# Windows bring-up checklist

Everything in `windows/` is headless-tested on Linux and type-checked for `x86_64-pc-windows-gnu`, but the Win32 host has never run on Windows. This is the exact validation sequence for a Windows machine.

## 0. Prerequisites
- Windows 10/11 x64.
- Rust stable with the MSVC toolchain: `rustup default stable-msvc`.
- Visual Studio Build Tools with "Desktop development with C++" (linker + `rc.exe`).
- Optional: `windres` (MSYS2) if you want to check the GNU target.
- PowerShell 5+.

## 1. Build
```powershell
cd windows
cargo build --release
cargo test --workspace --no-fail-fast
```
Expected: build succeeds and tests pass. The only known flake is the timing-sensitive `kern-bench cli_contract` test; rerun it alone if it fails under load.

Cross-check (from Linux or Windows with the GNU target):
```bash
cargo check --workspace --target x86_64-pc-windows-gnu
```

## 2. Launch
```powershell
.\target\release\kern-shell.exe ..\test-fixtures\stress-test.md
```
(Also try `native-editor-benchmark.md` for the 3.8 MB stress case.)

Expected: a window opens with the Markdown rendered WYSIWYG-style (monospace GDI for now), caret visible, title `stress-test.md - Kern`.

## 3. Editing matrix
- Type text; Enter; Backspace; Delete; arrow keys; Home/End; PageUp/PageDown; Ctrl+Z/Ctrl+Y.
- Select with mouse drag, shift-click, double-click word, triple-click line; Ctrl+C/X/V.
- Find: Ctrl+F, type a query, Enter/Shift+Enter, Escape.
- Replace: Ctrl+H, Tab between fields, Alt+R (one), Alt+A (all); verify one Ctrl+Z restores everything after replace-all.
- Scroll with the wheel and the scrollbar.

## 4. File matrix
- Open via dialog (Ctrl+O), Save (Ctrl+S), Save As.
- Dirty indicator: edit -> `*` in title; undo back to saved -> no `*`; close with unsaved edits -> Yes/No/Cancel prompt (test all three).
- Encodings: open a UTF-8 file, a UTF-8-BOM file, a UTF-16 LE file, and a CRLF file; save each unmodified and confirm the bytes are unchanged (`certutil -hashfile` before/after).
- Edit + save a UTF-16 file; confirm it stays UTF-16.
- Open a malformed/binary file; confirm the documented warning/lossy-save path.

## 5. IME (CJK keyboard required)
- Type Japanese/Chinese/Korean with the IME: composition underline visible, commit inserts once (no doubling), Escape cancels, Enter commits.
- Compose in an empty new document (the first composition must be visible).
- Switch IME while a composition is live.

## 6. DPI
- Run at 100%, 150%, 200%; move the window between monitors with different scaling.
- Text, caret, selection, and the find strip must stay aligned and the caret visible.

## 7. Packaging
```powershell
.\windows\scripts\package-windows.ps1
```
- Inspect the zip contents and SHA-256.
- Confirm the exe has the icon and version info in Explorer properties.
- Run the packaged exe from a clean folder.

## 8. Smoke + benchmark
```powershell
powershell -ExecutionPolicy Bypass -File windows\scripts\smoke-windows.ps1
```
- For a latency record, use the `KERN_LATENCY_LOG` mechanism documented in the bench crate and keep the machine on AC power with a fixed refresh rate.

## 9. Known gaps (not regressions)
- Renderer is GDI monospace M0: no DirectWrite shaping, no images/math/Mermaid (widgets paint as `U+FFFC`), strikethrough not painted.
- No settings UI, theme/dark mode, outline, or tabs.
- Find strip is keyboard-only (no child EDIT control).
- No installer/signing.
- No cross-editor benchmark numbers on Windows yet.

## 10. Reporting back
Capture: Windows build, DPI, IME, the exact command, a screenshot, and the full console output. File issues with the failing command and the expected vs actual behavior so they can be added as regression tests.
