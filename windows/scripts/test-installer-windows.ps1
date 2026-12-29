# Compile the same payload with no shortcuts, app launch or registry changes.
# The installer and its uninstaller run only under a new test directory.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InstallerCompiler,
    [string]$Executable
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (!$Executable) { $Executable = Join-Path $root 'target\release\kern-shell.exe' }
$exe = (Resolve-Path -LiteralPath $Executable).ProviderPath
$artifacts = Join-Path $root ('target\installer-test\' + [guid]::NewGuid())
[IO.Directory]::CreateDirectory($artifacts) | Out-Null
Write-Host "Installer test artifacts $artifacts"
$dest = Join-Path $artifacts 'Kern Test'
$definition = Join-Path $root 'packaging\kern.iss'
$runtime = & (Join-Path $PSScriptRoot 'rust-notices.ps1') -Source (Split-Path -Parent $exe)
& $InstallerCompiler /Q /DKernSmokeTest "/DRustNotices=$runtime" "/DKernBinary=$exe" "/O$artifacts" /Fsmoke $definition
if ($LASTEXITCODE) { throw "ISCC failed with exit code $LASTEXITCODE" }
function Invoke-SetupProcess([string]$file, [string]$options, [string]$log, [int]$expectedExit = 0) {
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = $file
    $info.UseShellExecute = $false
    $info.Arguments = '/VERYSILENT /SUPPRESSMSGBOXES /SP- /NORESTART /LOG="' +
        (Join-Path $artifacts $log) + '" ' + $options
    $process = [Diagnostics.Process]::Start($info)
    try {
        if (!$process.WaitForExit(90000)) { throw "Setup timed out. See $log" }
        if ($process.ExitCode -ne $expectedExit) {
            throw "Setup exited $($process.ExitCode), expected $expectedExit. See $log"
        }
    } finally { $process.Dispose() }
}
$setup = Join-Path $artifacts 'smoke.exe'
$note = Join-Path $dest 'personal notes.md'
$target = Join-Path $dest 'Kern.exe'
# All conflicts must stop during PrepareToInstall, before any payload is written.
foreach ($name in 'kern-install.json','USAGE.md','THIRD-PARTY-NOTICES.txt','COPYRIGHT-library.html') {
    $existing = Join-Path $artifacts ("Conflict " + $name)
    [IO.Directory]::CreateDirectory($existing) | Out-Null
    $file = Join-Path $existing $name
    [IO.File]::WriteAllText($file, 'personal')
    Invoke-SetupProcess $setup ('/DIR="' + $existing + '"') "conflict-$name.log" 7
    if ([IO.File]::ReadAllText($file) -ne 'personal' -or
        @(Get-ChildItem -LiteralPath $existing -Force).Count -ne 1) {
        throw "Conflicting installation touched $existing"
    }
}
foreach ($pass in 1,2) {
    Invoke-SetupProcess $setup ('/DIR="' + $dest + '"') "install-$pass.log"
    if ((Get-FileHash -LiteralPath $target).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {
        throw 'Installed executable differs from the release binary'
    }
    foreach ($name in 'README.windows.md','LIMITATIONS.md','USAGE.md','LICENSE','THIRD-PARTY-NOTICES.txt','COPYRIGHT-library.html') {
        $source = switch ($name) {
            'LICENSE' { Join-Path (Split-Path -Parent $root) 'LICENSE' }
            'COPYRIGHT-library.html' { $runtime }
            default { Join-Path $root $name }
        }
        if ((Get-FileHash -LiteralPath (Join-Path $dest $name)).Hash -ne
            (Get-FileHash -LiteralPath $source).Hash) {
            throw "Installed $name differs from the source"
        }
    }
    if ($pass -eq 1) {
        [IO.File]::WriteAllText($note,'personal')
        $refused = $false
        try {
            & (Join-Path $PSScriptRoot 'install-windows.ps1') -Source (Split-Path -Parent $exe) -Destination $dest -NoShortcut -NoPath
        } catch {
            if ($_.Exception.Message -notlike '*managed by Setup*') { throw }
            $refused = $true
        }
        if (!$refused -or (Test-Path -LiteralPath (Join-Path $dest 'kern-install.json'))) {
            throw 'The script took over an existing Setup installation'
        }
    }
}
# KernSmokeTest redirects the Startup folder to this test installation.
$login = Join-Path $dest 'Kern (background).lnk'
$shell = New-Object -ComObject WScript.Shell
try {
    $link = $shell.CreateShortcut($login)
    try {
        $link.TargetPath = $target
        $link.Arguments = '--background'
        $link.Save()
    } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($link) | Out-Null }
} finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
if (!(Test-Path -LiteralPath $login)) { throw 'Missing test shortcut' }
Invoke-SetupProcess (Join-Path $dest 'unins000.exe') '' 'uninstall.log'
if ((Test-Path -LiteralPath $login) -or (Test-Path -LiteralPath $target) -or [IO.File]::ReadAllText($note) -ne 'personal') {
    throw 'Uninstaller did not respect file ownership'
}
Write-Host 'INSTALLER TEST OK'
