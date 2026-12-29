# Packaging Kern for Windows

Run the commands from `windows\` in PowerShell. Use the stable MSVC toolchain
and a Windows SDK with `rc.exe`. The package script reads the application
version from Cargo and checks the executable's version resources.

The x64 MSVC build uses [Cargo configuration](../.cargo/config.toml) to
link the C runtime into Kern. Start Cargo in `windows\` so it discovers
this file. If a previous build references `VCRUNTIME140.dll`, rebuild
from that directory without a `RUSTFLAGS` override. The packaging script
checks the executable's architecture and looks for Visual C++ runtime DLL
names before staging, including when `-SkipBuild` is used.

If background mode is enabled, choose **Exit** on the notification icon
before upgrading or removing Kern. Both uninstallers remove the per-user
`Kern (background).lnk` Startup shortcut only when its target and
`--background` argument match this installation. The test scripts use
private Startup directories.

## Portable ZIP and per-user installer

```powershell
.\scripts\package-windows.ps1
```

For both packages, pass the path to Inno Setup's compiler. The definition
uses `x64compatible`, so use Inno Setup 6.3 or later. This example uses 7.

```powershell
$iscc = Join-Path $env:ProgramFiles 'Inno Setup 7\ISCC.exe'
.\scripts\package-windows.ps1 -InstallerCompiler $iscc
.\scripts\test-install-windows.ps1
.\scripts\test-installer-windows.ps1 -InstallerCompiler $iscc
```

`-SkipBuild` packages an existing release build. The script honors
`CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET`. For a custom build directory
pass `-Source <release-directory>` to the script test and
`-Executable <path-to-kern-shell.exe>` to the installer test.

Under `target\package\` the archive is `Kern-<version>-windows-x64.zip`
and the installer is `Kern-<version>-windows-x64-setup.exe`. Each has a
`.sha256` companion. Both include the same executable, README, usage guide,
limitations, license, third-party crate notices and Rust standard library
notices. Setup calls the installed binary `Kern.exe`.

After changing dependencies, run `python scripts/gen-notices.py` and
commit `THIRD-PARTY-NOTICES.txt`. CI checks the file against the locked
Windows release dependency tree. When packaging with `-SkipBuild`, use
the toolchain that built the binary so `COPYRIGHT-library.html` matches.

The package script reopens the ZIP and checks the name and SHA-256 of each
entry against its input before writing the archive checksum.

Setup installs in `%LOCALAPPDATA%\Programs\Kern` by default. It creates a
Start menu entry, offers an optional desktop shortcut and registers Kern
under **Open with** for `.md` and `.markdown`. It leaves the default editor
alone. Uninstall from Windows Settings. The installer test runs the payload
twice in a disposable directory, verifies all five installed files, and runs the
uninstaller. It also checks that Setup refuses a script installation or a
file name collision on a fresh install, and that the PowerShell script
refuses a folder managed by Setup. This build of the test installer
disables shell registration, shortcuts and launching the app.

## Local development install

```powershell
.\scripts\install-windows.ps1 -NoShortcut -NoPath
.\scripts\uninstall-windows.ps1
```

Omit the switches to create a Start menu shortcut and add the directory to
the current user's PATH. Pass the same `-Destination` to both scripts when
using a custom directory. The scripts record ownership in `kern-install.json`.
An upgrade from a pre-receipt copy backs up changed documents. Later upgrades
refuse to overwrite modified files. Uninstall keeps modified and unrelated
files. Use the same installation method for upgrades.

## Release signing

Local builds are unsigned. A release owner with an Authenticode signing
identity should sign the application before packaging, run the package
command with `-SkipBuild`, sign the final setup executable and regenerate
its checksum. Verify both signatures and checksums before distribution.
