#requires -Version 5.1
<#
.SYNOPSIS
    Builds the Windows release binary and packages it as a portable zip.

.DESCRIPTION
    Produces target\package\Kern-<version>-windows-<arch>.zip containing the
    release executable, LICENSE, README.md and USAGE.md, plus a .sha256 file
    next to the zip, and prints the artifact path.

    The exe's version resource is verified before zipping: build.rs only
    warns when no resource compiler is found, and a package without the
    manifest, icon and version info must fail the step instead of being
    uploaded silently.

    This is the honest first artifact: portable zip, no installer and no code
    signing yet. SmartScreen warns on an unsigned download until a certificate
    exists.

.PARAMETER SkipBuild
    Reuse an existing target\<Configuration>\kern-shell.exe (CI builds it in
    an earlier step).

.PARAMETER Configuration
    Cargo profile to package: release (default) or debug.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File windows\scripts\package-windows.ps1

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File windows\scripts\package-windows.ps1 -SkipBuild
#>
[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release'
)

$ErrorActionPreference = 'Stop'

$windowsDir = Split-Path -Parent $PSScriptRoot
$repoDir = Split-Path -Parent $windowsDir
$packageDir = Join-Path $windowsDir 'target\package'

# The crate version is the single source of truth: ask cargo, do not regex
# Cargo.toml. Out-String keeps the JSON one string even if it ever spans lines.
$metadataJson = & cargo metadata --no-deps --format-version 1 --manifest-path (Join-Path $windowsDir 'Cargo.toml') | Out-String
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed with exit code $LASTEXITCODE" }
$metadata = $metadataJson | ConvertFrom-Json
$shell = $metadata.packages | Where-Object { $_.name -eq 'kern-shell' } | Select-Object -First 1
if (-not $shell) { throw 'kern-shell is not in the workspace metadata' }
$version = $shell.version

# The architecture label describes the exe cargo builds: an explicit
# CARGO_BUILD_TARGET wins, otherwise rustc's host triple.
$targetTriple = $env:CARGO_BUILD_TARGET
if (-not $targetTriple) {
    $rustcInfo = & rustc -vV
    if ($LASTEXITCODE -ne 0) { throw "rustc -vV failed with exit code $LASTEXITCODE" }
    $targetTriple = ($rustcInfo | Where-Object { $_ -like 'host: *' } | Select-Object -First 1) -replace '^host: ', ''
}
$arch = switch -Regex ($targetTriple) {
    '^x86_64' { 'x64'; break }
    '^i[3-6]86' { 'x86'; break }
    '^aarch64' { 'arm64'; break }
    default { throw "unsupported target architecture: $targetTriple" }
}
$artifactName = "Kern-$version-windows-$arch"

if (-not $SkipBuild) {
    # cargo names the debug profile `dev` but writes it to target\debug.
    $profile = if ($Configuration -eq 'debug') { 'dev' } else { 'release' }
    Push-Location $windowsDir
    try {
        & cargo build --profile $profile --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    }
    finally {
        Pop-Location
    }
}

$exe = Join-Path $windowsDir "target\$Configuration\kern-shell.exe"
$license = Join-Path $repoDir 'LICENSE'
$readme = Join-Path $repoDir 'README.md'
foreach ($required in @($exe, $license, $readme)) {
    if (-not (Test-Path $required)) { throw "missing $required" }
}

# The version resource is the proof that kern.rc was actually embedded. It is
# what a Windows user sees in file properties, and it is the only resource a
# portal script can check without mt.exe.
$versionInfo = (Get-Item -LiteralPath $exe).VersionInfo
if ($versionInfo.ProductName -ne 'Kern') {
    throw "kern-shell.exe has no Kern version resource (ProductName '$($versionInfo.ProductName)'): it was built without a resource compiler"
}
if ($versionInfo.FileVersion -ne $version -and $versionInfo.FileVersion -ne "$version.0") {
    throw "kern-shell.exe FileVersion '$($versionInfo.FileVersion)' does not match the crate version $version"
}

$stageDir = Join-Path $packageDir $artifactName
# Recreate the stage so a file dropped from this script cannot linger in a
# later zip of the same version. The path is checked to stay inside
# target\package before anything is removed.
$stageFull = [System.IO.Path]::GetFullPath($stageDir)
$packageFull = [System.IO.Path]::GetFullPath($packageDir)
if (-not $stageFull.StartsWith($packageFull + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "refusing to clean $stageFull outside $packageFull"
}
if (Test-Path -LiteralPath $stageFull) {
    Remove-Item -LiteralPath $stageFull -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stageFull | Out-Null

Copy-Item -Path $exe -Destination (Join-Path $stageFull 'kern-shell.exe') -Force
Copy-Item -Path $license -Destination (Join-Path $stageFull 'LICENSE') -Force
Copy-Item -Path $readme -Destination (Join-Path $stageFull 'README.md') -Force

$usage = @'
Kern - Windows portable build

Run:
    kern-shell.exe [path\to\document.md]

Without a path Kern asks for a file to open.

Shortcuts:
    Ctrl+O          open              Ctrl+S          save
    Ctrl+Shift+S    save as           Ctrl+F          find
    Ctrl+H          find/replace      Ctrl+C/X/V      copy / cut / paste
    Ctrl+Z / Ctrl+Y undo / redo       Ctrl+A          select all

Notes:
    - This build is unsigned: Windows SmartScreen warns on first run.
    - The app is PerMonitorV2 DPI aware and supports long paths.
    - It has not been validated on a real Windows machine yet; report
      issues with what you did, what happened and a screenshot.
'@
Set-Content -Path (Join-Path $stageFull 'USAGE.md') -Value $usage -Encoding UTF8

$zip = Join-Path $packageDir "$artifactName.zip"
Compress-Archive -Path $stageFull -DestinationPath $zip -Force

$hash = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash
"$hash  $(Split-Path -Leaf $zip)" | Set-Content -Path "$zip.sha256" -Encoding ASCII

Write-Host "artifact: $zip"
Write-Host "sha256:   $hash"
