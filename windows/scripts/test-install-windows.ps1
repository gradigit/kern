# Exercise a script upgrade and uninstall without changing the user's profile.
[CmdletBinding()]
param([string]$Source)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (!$Source) { $Source = Join-Path $root 'target\release' }
$dest = Join-Path $root ("target\install-test [" + [guid]::NewGuid() + "]")
$note = Join-Path $dest 'notes.md'
$doc = Join-Path $dest 'USAGE.md'
$exe = Join-Path $dest 'Kern.exe'
$install = Join-Path $PSScriptRoot 'install-windows.ps1'
$uninstall = Join-Path $PSScriptRoot 'uninstall-windows.ps1'
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
[IO.Directory]::CreateDirectory($dest) | Out-Null
[IO.File]::WriteAllText($note, 'personal')
& $uninstall -Destination $dest
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
if (!(Test-Path -LiteralPath $exe)) { throw 'Executable missing after upgrade' }
[IO.File]::WriteAllText($doc, 'modified')
$refused = $false
try {
    & $install -Source $Source -Destination $dest -NoShortcut -NoPath
} catch {
    if ($_.Exception.Message -notlike 'Refusing to overwrite*') { throw }
    $refused = $true
}
if (!$refused) { throw 'Upgrade replaced a user-modified file' }
& $uninstall -Destination $dest
if ((Test-Path -LiteralPath $exe) -or [IO.File]::ReadAllText($note) -ne 'personal' -or
    [IO.File]::ReadAllText($doc) -ne 'modified') { throw 'Incorrect uninstall contents' }
if ($userPath -ne [Environment]::GetEnvironmentVariable('Path', 'User')) { throw 'Unexpected PATH change' }
# A pre-receipt install has an older document of unknown ownership.
Copy-Item -LiteralPath (Join-Path $Source 'kern-shell.exe') -Destination $exe
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
$backups = @(Get-ChildItem -LiteralPath $dest -Filter 'Kern-backup-*' -Directory)
if ($backups.Count -ne 1) { throw 'Missing legacy backup' }
$backupDoc = Join-Path $backups[0].FullName 'USAGE.md'
& $uninstall -Destination $dest
if ([IO.File]::ReadAllText($backupDoc) -ne 'modified') { throw 'Legacy document was lost' }
[IO.File]::Delete($backupDoc)
[IO.Directory]::Delete($backups[0].FullName, $false)
[IO.File]::Delete($note)
[IO.Directory]::Delete($dest, $false)
Write-Host 'INSTALL TEST OK'
