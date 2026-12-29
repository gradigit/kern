# Kern for Windows

Kern edits the rendered document directly and saves local Markdown.
Use `Ctrl+Shift+R` to reveal syntax around the caret or return to rendered
editing. The Rust application uses Win32 and DirectWrite with
a GDI fallback. It runs without a browser runtime.

Press `Ctrl+Shift+M` or choose **View → Markdown Source** to edit the raw
Markdown. Use the same shortcut to return to the rendered document.

## Start editing

- **Installer** — Run `Kern-<version>-windows-x64-setup.exe` to install for
  your account. Start **Kern** from the Start menu or choose **Open with**
  on a Markdown file.
- **Portable ZIP** — Extract the archive and run `kern-shell.exe`.
- **From source** — On Windows x64, install stable Rust with the MSVC
  toolchain and Visual Studio Desktop development with C++ including the
  Windows SDK. In PowerShell, from the repository's `windows` directory, run

```powershell
cargo build --locked --release -p kern-shell --bin kern-shell
.\target\release\kern-shell.exe ..\test-fixtures\stress-test.md
```

With no argument, Kern opens an untitled document. Drop a file onto the
window or press `Ctrl+O` to open it. Use `Ctrl+S` to save. The **Format**
menu, clickable tasks, outline and command palette work on the same source.

The x64 packages include the C runtime in the executable. This build is
unsigned. Windows may show a warning. Each package has a companion
`.sha256` file for checking the download.

## Guides

- [Usage](USAGE.md) covers editing, navigation, shortcuts, settings and recovery.
- [Limitations](LIMITATIONS.md) describes supported formats and what still
  needs manual verification.
- The source checkout includes `windows/BRING-UP.md` for the native test
  matrix and `windows/packaging/README.md` for packaging.

## Validate a checkout

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --no-fail-fast
cargo build --locked --release -p kern-shell --bin kern-shell --example uia_probe
.\scripts\test-ui-windows.ps1 -UiaProbe .\target\release\examples\uia_probe.exe
```

The UI test needs an interactive Windows desktop. It creates a disposable
profile and document under `target\ui-test` and captures its own window.

## License

Kern is distributed under Apache-2.0. The `LICENSE` file is beside the
executable in a Windows package and at the root of a source checkout.
[Third-party notices](THIRD-PARTY-NOTICES.txt) cover the Rust crates.
Windows packages also include `COPYRIGHT-library.html` from the Rust toolchain.
