# Smoke validation of the Kern Windows shell on a real Windows host.
#
# What it runs, from windows/ on the native (MSVC) toolchain:
#   1. cargo fmt --all -- --check
#   2. cargo clippy --workspace --all-targets --locked -- -D warnings
#   3. cargo test --workspace --locked
#   4. cargo build --release --locked
#   5. launches target\release\kern-shell.exe with
#      ..\test-fixtures\stress-test.md, waits 3 s, and expects the process to
#      still be running (it is a GUI app: if it exits, the window never
#      opened); then closes it through WM_CLOSE and expects a clean exit.
#   6. if the rustup GNU target is installed, also
#      cargo check --workspace --target x86_64-pc-windows-gnu
#
# Expected exit path: every step exits 0 and the script ends with "SMOKE OK".
# Any failure throws and PowerShell exits non-zero.
#
# What it does NOT do: type, click, drive dialogs or compare pixels. GUI
# automation is out of scope; the unit report lists the manual matrix for
# that. On a windowless session (CI) pass -SkipLaunch.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File windows\scripts\smoke-windows.ps1
#   powershell -ExecutionPolicy Bypass -File windows\scripts\smoke-windows.ps1 -SkipLaunch

[CmdletBinding()]
param(
    # Build and test only: no window is created (headless sessions, CI).
    [switch]$SkipLaunch
)

$ErrorActionPreference = 'Stop'

# Native commands do not throw on a non-zero exit: check every one of them.
function Invoke-Cargo {
    param([string[]]$CargoArgs)
    Write-Host ("cargo " + ($CargoArgs -join ' '))
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw ("cargo " + ($CargoArgs -join ' ') + " failed with exit code $LASTEXITCODE")
    }
}

$windowsDir = Split-Path -Parent $PSScriptRoot
$repoDir = Split-Path -Parent $windowsDir

Push-Location $windowsDir
try {
    Invoke-Cargo @('fmt', '--all', '--', '--check')
    Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
    Invoke-Cargo @('test', '--workspace', '--locked')
    Invoke-Cargo @('build', '--release', '--locked')

    if (Get-Command rustup -ErrorAction SilentlyContinue) {
        $installed = & rustup target list --installed
        if ($installed -contains 'x86_64-pc-windows-gnu') {
            Invoke-Cargo @('check', '--workspace', '--target', 'x86_64-pc-windows-gnu')
        }
        else {
            Write-Host 'skipping the GNU target check: rustup target add x86_64-pc-windows-gnu'
        }
    }

    if (-not $SkipLaunch) {
        $exe = Join-Path $windowsDir 'target\release\kern-shell.exe'
        if (-not (Test-Path $exe)) { throw "missing $exe" }
        $fixture = Join-Path $repoDir 'test-fixtures\stress-test.md'
        if (-not (Test-Path $fixture)) { throw "missing fixture $fixture" }

        Write-Host "launching $exe with $fixture"
        $process = Start-Process -FilePath $exe -ArgumentList ('"' + $fixture + '"') -PassThru
        if ($process.WaitForExit(3000)) {
            throw "kern-shell exited during startup with code $($process.ExitCode)"
        }
        # The window is up. The opened fixture is clean, so WM_CLOSE closes
        # without a prompt.
        $null = $process.CloseMainWindow()
        if (-not $process.WaitForExit(10000)) {
            $process.Kill()
            throw 'kern-shell did not exit after WM_CLOSE'
        }
        # A crash on close must fail the smoke, not print success.
        if ($process.ExitCode -ne 0) {
            throw "kern-shell exited with code $($process.ExitCode)"
        }
        Write-Host 'kern-shell opened the fixture and exited cleanly (code 0)'
    }

    Write-Host 'SMOKE OK'
}
finally {
    Pop-Location
}
