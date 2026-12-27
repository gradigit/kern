# Windows gates and an isolated native desktop check. Use -SkipLaunch
# in headless CI. To test a previously built app directly, run
# test-ui-windows.ps1 -IncludeFixtures with its executable and probe.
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

Push-Location $windowsDir
try {
    Invoke-Cargo @('fmt', '--all', '--', '--check')
    Invoke-Cargo @('clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings')
    Invoke-Cargo @('test', '--workspace', '--locked', '--no-fail-fast')
    Invoke-Cargo @('build', '--release', '--locked', '-p', 'kern-shell', '--bin', 'kern-shell', '--example', 'uia_probe')

    if (Get-Command rustup -ErrorAction SilentlyContinue) {
        $installed = & rustup target list --installed
        if ($installed -contains 'x86_64-pc-windows-gnu') {
            Invoke-Cargo @('check', '--locked', '--workspace', '--target', 'x86_64-pc-windows-gnu')
        }
        else {
            Write-Host 'skipping the GNU target check: rustup target add x86_64-pc-windows-gnu'
        }
    }

    if (-not $SkipLaunch) {
        $json = & cargo metadata --locked --no-deps --format-version 1 | Out-String
        if ($LASTEXITCODE) { throw "Cargo metadata failed with exit code $LASTEXITCODE" }
        $target = ($json | ConvertFrom-Json).target_directory
        if ($env:CARGO_BUILD_TARGET) { $target = Join-Path $target $env:CARGO_BUILD_TARGET }
        & (Join-Path $PSScriptRoot 'test-ui-windows.ps1') -IncludeFixtures `
            -Executable (Join-Path $target 'release\kern-shell.exe') `
            -UiaProbe (Join-Path $target 'release\examples\uia_probe.exe')
    }

    Write-Host 'SMOKE OK'
}
finally {
    Pop-Location
}
