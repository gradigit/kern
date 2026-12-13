# Windows packaging

Three ways to get Kern onto a machine, from lightest to fullest:

1. **Portable zip** - `windows/scripts/package-windows.ps1` builds
   `Kern-<version>-windows-x64.zip` with the exe, docs and a SHA-256. No install.
2. **Per-user install script** - `windows/scripts/install-windows.ps1` copies to
   `%LOCALAPPDATA%\Programs\Kern`, adds a Start Menu shortcut and optionally the
   user `PATH`. Verified on Windows. `uninstall-windows.ps1` reverses it.
3. **Compiled installer** - `kern.iss` (Inno Setup), below.

## Compiling the installer

Inno Setup is not installed on this machine, so the installer cannot be built
here. On a Windows machine:

1. Install Inno Setup 6 (https://jrsoftware.org/isdl.php) - a manual download.
2. Build the app: `cd windows && cargo build --release -p kern-shell`.
3. Compile: `"C:\Program Files (x86)\Inno Setup 6\ISCC.exe" windows\packaging\kern.iss`.

The installer is per-user (`PrivilegesRequired=lowest`, installs under
`%LOCALAPPDATA%\Programs\Kern`) and includes the exe, docs and license, a Start
Menu shortcut, an optional desktop shortcut and an uninstaller.

## Signing

The binaries and installer are unsigned, so SmartScreen warns on first run.
With an Authenticode certificate:

```
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /a windows\target\release\kern-shell.exe
signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 /a Kern-<version>-windows-x64-setup.exe
```

Signing needs the certificate and its password - a credential only the release
owner has.
