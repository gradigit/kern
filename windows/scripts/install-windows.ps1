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
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "kern-shell.exe not found in $Source - build it first (cargo build --release -p kern-shell)" }

$Destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
if ($Destination.Contains(';') -and !$NoPath) { throw 'A PATH entry cannot contain a semicolon' }
$receipt = Join-Path $Destination 'kern-install.json'
$files = [ordered]@{
    'Kern.exe' = $exe
    'USAGE.md' = Join-Path $root 'USAGE.md'
    'README.windows.md' = Join-Path $root 'README.windows.md'
    'LIMITATIONS.md' = Join-Path $root 'LIMITATIONS.md'
    'THIRD-PARTY-NOTICES.txt' = Join-Path $root 'THIRD-PARTY-NOTICES.txt'
    'COPYRIGHT-library.html' = & (Join-Path $PSScriptRoot 'rust-notices.ps1') -Source $Source
    'LICENSE' = Join-Path (Split-Path -Parent $root) 'LICENSE'
}
$previous = $null
if (Test-Path -LiteralPath (Join-Path $Destination 'unins000.exe')) {
    throw 'This folder is managed by Setup. Upgrade with Setup or choose another destination.'
}
if (Test-Path -LiteralPath $receipt) {
    $item = Get-Item -LiteralPath $receipt -Force
    if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Invalid install receipt at $receipt"
    }
    $previous = Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json
    if ($previous.destination -ne $Destination) { throw "Unexpected install receipt in $Destination" }
}
$installed = Join-Path $Destination 'Kern.exe'
$legacy = (Test-Path -LiteralPath $installed -PathType Leaf) -and
    (Get-Item -LiteralPath $installed).VersionInfo.ProductName -eq 'Kern'
$preserve = @()
$hashes = [ordered]@{}
foreach ($name in $files.Keys) {
    $hashes[$name] = (Get-FileHash -LiteralPath $files[$name] -Algorithm SHA256).Hash
    $target = Join-Path $Destination $name
    if (Test-Path -LiteralPath $target) {
        $item = Get-Item -LiteralPath $target -Force
        if ($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to replace a directory or link at $target"
        }
        $actual = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash
        if ($actual -ne $hashes[$name] -and $actual -ne $previous.files.$name) {
            if ($previous -or !$legacy) {
                throw "Refusing to overwrite a modified or unrelated file at $target"
            }
            # Earlier scripts wrote no receipt. Preserve any differing
            # documents since we cannot know which ones the user edited.
            if ($name -ne 'Kern.exe') { $preserve += $name }
        }
    }
}
$startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$lnk = Join-Path $startMenu 'Kern.lnk'
if (!$NoShortcut) {
    $ws = New-Object -ComObject WScript.Shell
    if ((Test-Path -LiteralPath $lnk) -and $ws.CreateShortcut($lnk).TargetPath -ne $installed) {
        throw "A shortcut for another installation already exists at $lnk"
    }
}
[IO.Directory]::CreateDirectory($Destination) | Out-Null
if ($preserve.Count) {
    $backup = Join-Path $Destination ("Kern-backup-" + [guid]::NewGuid())
    [IO.Directory]::CreateDirectory($backup) | Out-Null
    foreach ($name in $preserve) {
        Copy-Item -LiteralPath (Join-Path $Destination $name) -Destination (Join-Path $backup $name)
    }
    Write-Host "Previous documents kept at $backup"
}
foreach ($name in $files.Keys) {
    Copy-Item -LiteralPath $files[$name] -Destination (Join-Path $Destination $name) -Force
}

$record = [ordered]@{
    destination = $Destination
    files = $hashes
    shortcut = [bool]$previous.shortcut
    pathAdded = [bool]$previous.pathAdded
}
function Write-InstallReceipt {
    $record | ConvertTo-Json | Set-Content -LiteralPath $receipt -Encoding UTF8
}
Write-InstallReceipt
if (!$NoShortcut) {
    [IO.Directory]::CreateDirectory($startMenu) | Out-Null
    $shortcut = $ws.CreateShortcut($lnk)
    $shortcut.TargetPath = $installed
    $shortcut.WorkingDirectory = $Destination
    $shortcut.Description = 'Kern - native WYSIWYG Markdown editor'
    $shortcut.Save()
    $record.shortcut = $true
    Write-InstallReceipt
}
if (!$NoPath) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $Destination) {
        $newPath = if ($userPath) { "$userPath;$Destination" } else { $Destination }
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
        $record.pathAdded = $true
        Write-InstallReceipt
    }
}
Write-Host "Installed $installed"
