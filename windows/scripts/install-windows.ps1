# Install Kern for the current user.
#
# Copies the release executable and docs into a per-user directory, creates a
# Start Menu shortcut, and optionally adds the directory to the user PATH.
# No administrator rights are needed and nothing outside the user's profile is
# touched.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File windows\scripts\install-windows.ps1
#   ... -Destination C:\some\dir   (for testing)
#   ... -NoShortcut -NoPath       (minimal copy)
[CmdletBinding()]
param(
    [string]$Source,
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\Kern'),
    [switch]$NoShortcut,
    [switch]$NoPath
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot   # windows/
if (-not $Source) { $Source = Join-Path $root 'target\release' }
$exe = Join-Path $Source 'kern-shell.exe'
if (-not (Test-Path $exe)) { throw "kern-shell.exe not found in $Source - build it first (cargo build --release -p kern-shell)" }

New-Item -ItemType Directory -Force -Path $Destination | Out-Null
Copy-Item $exe (Join-Path $Destination 'Kern.exe') -Force
foreach ($doc in 'USAGE.md', 'README.windows.md', 'LIMITATIONS.md') {
    $src = Join-Path $root $doc
    if (Test-Path $src) { Copy-Item $src (Join-Path $Destination $doc) -Force }
}
$license = Join-Path (Split-Path -Parent $root) 'LICENSE'
if (Test-Path $license) { Copy-Item $license (Join-Path $Destination 'LICENSE') -Force }
Write-Host "installed to $Destination"

if (-not $NoShortcut) {
    $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    New-Item -ItemType Directory -Force -Path $startMenu | Out-Null
    $lnk = Join-Path $startMenu 'Kern.lnk'
    $ws = New-Object -ComObject WScript.Shell
    $shortcut = $ws.CreateShortcut($lnk)
    $shortcut.TargetPath = Join-Path $Destination 'Kern.exe'
    $shortcut.WorkingDirectory = $Destination
    $shortcut.Description = 'Kern - native WYSIWYG Markdown editor'
    $shortcut.Save()
    Write-Host "shortcut: $lnk"
}

if (-not $NoPath) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $userPath) { $userPath = '' }
    if (($userPath -split ';') -notcontains $Destination) {
        $newPath = if ($userPath) { "$userPath;$Destination" } else { $Destination }
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        Write-Host "added to user PATH (open a new terminal to use it)"
    }
}
Write-Host 'done - run Kern.exe from the Start Menu or the install directory'
