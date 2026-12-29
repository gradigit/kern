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
$profileDir = $dest + '.profile'
$startup = Join-Path $profileDir 'Microsoft\Windows\Start Menu\Programs\Startup'
$login = Join-Path $startup 'Kern (background).lnk'
function Invoke-TestUninstall {
    $original = $env:APPDATA
    try {
        $env:APPDATA = $profileDir
        & $uninstall -Destination $dest
    } finally { $env:APPDATA = $original }
}
function Add-TestShortcut([string]$arguments) {
    [IO.Directory]::CreateDirectory($startup) | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    try {
        $link = $shell.CreateShortcut($login)
        try {
            $link.TargetPath = $exe
            $link.Arguments = $arguments
            $link.Save()
        } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($link) | Out-Null }
    } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
    if (!(Test-Path -LiteralPath $login)) { throw 'Missing test shortcut' }
}
[IO.Directory]::CreateDirectory($dest) | Out-Null
[IO.File]::WriteAllText($note, 'personal')
Invoke-TestUninstall
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
if (!(Test-Path -LiteralPath $exe)) { throw 'Executable missing after upgrade' }
$notices = Join-Path $dest 'THIRD-PARTY-NOTICES.txt'
$runtime = Join-Path $dest 'COPYRIGHT-library.html'
$expected = & (Join-Path $PSScriptRoot 'rust-notices.ps1') -Source $Source
if ((Get-FileHash -LiteralPath $runtime).Hash -ne (Get-FileHash -LiteralPath $expected).Hash -or
    (Get-FileHash -LiteralPath $notices).Hash -ne
    (Get-FileHash -LiteralPath (Join-Path $root 'THIRD-PARTY-NOTICES.txt')).Hash) {
    throw 'Incorrect third-party notices'
}
[IO.File]::WriteAllText($doc, 'modified')
$refused = $false
try {
    & $install -Source $Source -Destination $dest -NoShortcut -NoPath
} catch {
    if ($_.Exception.Message -notlike 'Refusing to overwrite*') { throw }
    $refused = $true
}
if (!$refused) { throw 'Upgrade replaced a user-modified file' }
Add-TestShortcut '--background'
Invoke-TestUninstall
if ((Test-Path -LiteralPath $notices) -or (Test-Path -LiteralPath $runtime) -or
    (Test-Path -LiteralPath $login) -or (Test-Path -LiteralPath $exe) -or [IO.File]::ReadAllText($note) -ne 'personal' -or
    [IO.File]::ReadAllText($doc) -ne 'modified') { throw 'Incorrect uninstall contents' }
if ($userPath -ne [Environment]::GetEnvironmentVariable('Path', 'User')) { throw 'Unexpected PATH change' }
# A pre-receipt install has an older document of unknown ownership.
Copy-Item -LiteralPath (Join-Path $Source 'kern-shell.exe') -Destination $exe
& $install -Source $Source -Destination $dest -NoShortcut -NoPath
$backups = @(Get-ChildItem -LiteralPath $dest -Filter 'Kern-backup-*' -Directory)
if ($backups.Count -ne 1) { throw 'Missing legacy backup' }
$backupDoc = Join-Path $backups[0].FullName 'USAGE.md'
Add-TestShortcut 'personal.md'
Invoke-TestUninstall
if (!(Test-Path -LiteralPath $login)) { throw 'Uninstall removed an unrelated shortcut' }
[IO.Directory]::Delete($profileDir, $true)
if ([IO.File]::ReadAllText($backupDoc) -ne 'modified') { throw 'Legacy document was lost' }
[IO.File]::Delete($backupDoc)
[IO.Directory]::Delete($backups[0].FullName, $false)
[IO.File]::Delete($note)
[IO.Directory]::Delete($dest, $false)
Write-Host 'INSTALL TEST OK'
