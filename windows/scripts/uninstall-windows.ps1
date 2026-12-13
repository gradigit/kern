# Uninstall Kern for the current user: remove the install directory, the Start
# Menu shortcut, and the PATH entry. Only touches what install-windows.ps1 made.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File windows\scripts\uninstall-windows.ps1
#   ... -Destination C:\some\dir   (must match the install destination)
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\Kern')
)
$ErrorActionPreference = 'Stop'

$lnk = Join-Path (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs') 'Kern.lnk'
if (Test-Path $lnk) { Remove-Item $lnk -Force; Write-Host "removed $lnk" }

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($userPath) {
    $parts = $userPath -split ';' | Where-Object { $_ -and $_ -ne $Destination }
    [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
}

if (Test-Path $Destination) {
    Remove-Item $Destination -Recurse -Force
    Write-Host "removed $Destination"
} else {
    Write-Host "nothing at $Destination"
}
Write-Host 'done'
