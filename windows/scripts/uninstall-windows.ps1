# Uninstall Kern for the current user: remove installed files, the Start
# Menu shortcut, a matching Startup shortcut and the PATH entry.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File windows\scripts\uninstall-windows.ps1
#   ... -Destination C:\some\dir   (must match the install destination)
[CmdletBinding()]
param(
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Programs\Kern')
)
$ErrorActionPreference = 'Stop'

$Destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
$receipt = Join-Path $Destination 'kern-install.json'
if (!(Test-Path -LiteralPath $receipt -PathType Leaf)) {
    Write-Host "No script installation receipt at $Destination. No changes made."
    return
}
$record = Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json
if ($record.destination -ne $Destination) { throw 'Install receipt does not match this folder' }

# This optional shortcut is created by the running application. Match
# both the file and the arguments before touching anything in Startup.
$startup = if ($env:APPDATA -eq [Environment]::GetFolderPath('ApplicationData')) {
    [Environment]::GetFolderPath('Startup')
} else {
    Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Startup'
}
if ($startup) {
    $login = Join-Path $startup 'Kern (background).lnk'
    if (Test-Path -LiteralPath $login -PathType Leaf) {
        $shell = New-Object -ComObject WScript.Shell
        try {
            $link = $shell.CreateShortcut($login)
            try {
                if ($link.TargetPath -eq (Join-Path $Destination 'Kern.exe') -and $link.Arguments -ceq '--background') {
                    Remove-Item -LiteralPath $login -Force
                }
            } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($link) | Out-Null }
        } catch {
            Write-Warning "Keeping Startup shortcut $login. $($_.Exception.Message)"
        } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
    }
}

# Use a fixed allowlist. Never take deletion paths from a writable receipt.
foreach ($name in 'Kern.exe', 'USAGE.md', 'README.windows.md', 'LIMITATIONS.md', 'LICENSE', 'THIRD-PARTY-NOTICES.txt', 'COPYRIGHT-library.html') {
    $file = Join-Path $Destination $name
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { continue }
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -eq $record.files.$name) {
        Remove-Item -LiteralPath $file -Force
    } else {
        Write-Warning "Keeping modified file $file"
    }
}
$lnk = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Kern.lnk'
if ($record.shortcut -and (Test-Path -LiteralPath $lnk -PathType Leaf)) {
    $ws = New-Object -ComObject WScript.Shell
    if ($ws.CreateShortcut($lnk).TargetPath -eq (Join-Path $Destination 'Kern.exe')) {
        Remove-Item -LiteralPath $lnk -Force
    }
}
if ($record.pathAdded) {
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -contains $Destination) {
        $parts = $userPath -split ';' | Where-Object { $_ -ne $Destination }
        [Environment]::SetEnvironmentVariable('Path', ($parts -join ';'), 'User')
    }
}
Remove-Item -LiteralPath $receipt -Force
if (!(Get-ChildItem -LiteralPath $Destination -Force)) {
    [IO.Directory]::Delete($Destination, $false)
}
Write-Host 'Kern uninstalled'
