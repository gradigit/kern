# Kern for Windows

Kern is a WYSIWYG Markdown editor for Windows: open a local `.md` file, edit
the rendered document directly, and save deterministic Markdown back. It is
written in Rust on a native Win32 text surface - no WebView, Electron or Tauri.

The Windows application lives in `windows/` of the Kern repository.

## Status

The Windows app is in bring-up: every headless layer builds and is tested on
any host, the whole workspace type-checks for `x86_64-pc-windows-gnu`, and the
Win32 host has not yet been validated on a real Windows machine. Rendering is
GDI monospace for now; DirectWrite/Direct2D shaping is planned quality work,
not a bring-up gate. The repository's `windows/BRING-UP.md` is the current
contract and the honest state of the port.

## Build and run

From `windows/`, with Rust stable and the MSVC toolchain:

```powershell
cargo build --release
.\target\release\kern-shell.exe ..\test-fixtures\stress-test.md
```

No argument starts an untitled document.

## Test

```powershell
cargo test --workspace --no-fail-fast
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo check --workspace --target x86_64-pc-windows-gnu
```

## Documentation

- [`USAGE.md`](USAGE.md) - how to use the app: files, shortcuts, find,
  pickers, settings, links and where a panic is logged.
- `windows/BRING-UP.md` (in the repository) - the validation sequence for the
  first Windows machine and the authoritative known-limitations list.
- `windows/benchmarks/README.md` (in the repository) - what a performance
  number means here (headless numbers are not Windows claims).

## Packaging

`scripts/package-windows.ps1` builds the release binary and produces
`target\package\Kern-<version>-windows-x64.zip` with the executable, the
licence, `README.windows.md` and `USAGE.md`, plus a SHA-256 file. There is no
installer and the build is unsigned, so SmartScreen warns on first run.

## License

Apache-2.0. See the repository `LICENSE`.
