#requires -Version 5.1
<#
.SYNOPSIS
    Builds the Windows release binary and packages it as a portable zip.

.DESCRIPTION
    Produces target\package\Kern-<version>-windows-<arch>.zip containing the
    release executable, license, third-party notices, Windows guides, plus a
    .sha256 file next to the zip, and prints the artifact path.

    The docs are the tracked Windows files (windows\README.windows.md and
    windows\USAGE.md), never the repository's macOS README and never a text
    generated inline here: what the zip says is what the repository says.

    The exe's version resource is verified before zipping: build.rs only
    warns when no resource compiler is found, and a package without the
    manifest, icon, link dialog and version info must fail the step instead of being
    uploaded silently.

.PARAMETER InstallerCompiler
    Optional path to Inno Setup ISCC.exe. Also build a per-user x64 installer
    from the same validated release binary and write its SHA-256 file.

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
    [string]$InstallerCompiler,
    [ValidateSet('release', 'debug')]
    [string]$Configuration = 'release'
)

$ErrorActionPreference = 'Stop'

$windowsDir = Split-Path -Parent $PSScriptRoot
$repoDir = Split-Path -Parent $windowsDir
$packageDir = Join-Path $windowsDir 'target\package'

# The crate version is the single source of truth: ask cargo, do not regex
# Cargo.toml. Out-String keeps the JSON one string even if it ever spans lines.
$metadataJson = & cargo metadata --locked --no-deps --format-version 1 --manifest-path (Join-Path $windowsDir 'Cargo.toml') | Out-String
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

$binaryDir = $metadata.target_directory
if ($env:CARGO_BUILD_TARGET) { $binaryDir = Join-Path $binaryDir $targetTriple }
$exe = Join-Path $binaryDir "$Configuration\kern-shell.exe"
$license = Join-Path $repoDir 'LICENSE'
$notices = Join-Path $windowsDir 'THIRD-PARTY-NOTICES.txt'
$runtime = & (Join-Path $PSScriptRoot 'rust-notices.ps1') -Source (Split-Path -Parent $exe)
# The Windows docs, not the repository's macOS README.
$readme = Join-Path $windowsDir 'README.windows.md'
$limitations = Join-Path $windowsDir 'LIMITATIONS.md'
$usage = Join-Path $windowsDir 'USAGE.md'
foreach ($required in @($exe, $license, $readme, $usage, $limitations, $notices, $runtime)) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) { throw "missing $required" }
}

# A same-version binary from a stale build can have an earlier resource
# file. Map the EXE as data, without running any of its code.
if (!('KernResources' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class KernResources {
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
    public static extern IntPtr LoadLibraryExW(string name, IntPtr file, uint flags);
    [DllImport("kernel32.dll", ExactSpelling=true)]
    public static extern IntPtr FindResourceW(IntPtr module, IntPtr name, IntPtr type);
    [DllImport("kernel32.dll")]
    public static extern bool FreeLibrary(IntPtr module);
}
'@
}
$versionInfo = (Get-Item -LiteralPath $exe).VersionInfo
if ($versionInfo.ProductName -ne 'Kern') {
    throw "kern-shell.exe has no Kern version resource (ProductName '$($versionInfo.ProductName)'): it was built without a resource compiler"
}
if (($versionInfo.FileVersion -ne $version -and $versionInfo.FileVersion -ne "$version.0") -or
    $versionInfo.ProductVersion -ne $version) {
    throw "kern-shell.exe file/product version '$($versionInfo.FileVersion)' / '$($versionInfo.ProductVersion)' does not match the crate version $version"
}

$resources = [KernResources]::LoadLibraryExW((Get-Item -LiteralPath $exe).FullName,[IntPtr]::Zero,2)
if ($resources -eq [IntPtr]::Zero) { throw 'Could not read Kern resources' }
try {
    foreach ($entry in @(
        @{ name='application icon'; id=101; kind=14 },
        @{ name='manifest'; id=1; kind=24 },
        @{ name='link editor'; id=210; kind=5 },
        @{ name='preferences'; id=220; kind=5 },
        @{ name='about'; id=221; kind=5 }
    )) {
        if ([KernResources]::FindResourceW($resources, [IntPtr]$entry.id, [IntPtr]$entry.kind) -eq [IntPtr]::Zero) {
            throw "Missing $($entry.name) resource in kern-shell.exe. Rebuild from windows with a clean target directory."
        }
    }
} finally {
    [void][KernResources]::FreeLibrary($resources)
}

# -SkipBuild can select an older executable or one built outside windows\.
# Check the COFF machine field before assigning an architecture to the ZIP.
$image = [IO.File]::ReadAllBytes($exe)
$header = [BitConverter]::ToInt32($image, 0x3c)
if ($header -lt 0 -or $header -gt ($image.Length - 6) -or
    [BitConverter]::ToUInt32($image, $header) -ne 0x4550) {
    throw 'Invalid Windows executable header'
}
$machine = [BitConverter]::ToUInt16($image, ($header + 4))
$machines = @{ x64 = 0x8664; x86 = 0x014c; arm64 = 0xaa64 }
if ($machine -ne $machines[$arch]) { throw "Executable architecture does not match $arch" }
# PE import names are NUL-terminated ASCII. Conservatively reject a private
# Visual C++ runtime name even when dumpbin is unavailable on this machine.
if ($arch -eq 'x64' -and [Text.Encoding]::ASCII.GetString($image) -match
    '((?:VCRUNTIME|MSVCP|CONCRT)[0-9][A-Z0-9_]*\.dll)\x00') {
    throw "Unexpected Visual C++ runtime $($Matches[1]). Rebuild from windows with .cargo\config.toml and no overriding RUSTFLAGS."
}
$image = $null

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
    if ((Get-Item -LiteralPath $stageFull -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "refusing to clean linked staging directory $stageFull"
    }
    Remove-Item -LiteralPath $stageFull -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stageFull | Out-Null

Copy-Item -LiteralPath $exe -Destination (Join-Path $stageFull 'kern-shell.exe') -Force
Copy-Item -LiteralPath $notices -Destination (Join-Path $stageFull 'THIRD-PARTY-NOTICES.txt') -Force
Copy-Item -LiteralPath $runtime -Destination (Join-Path $stageFull 'COPYRIGHT-library.html') -Force
Copy-Item -LiteralPath $license -Destination (Join-Path $stageFull 'LICENSE') -Force
Copy-Item -LiteralPath $readme -Destination (Join-Path $stageFull 'README.windows.md') -Force
Copy-Item -LiteralPath $limitations -Destination (Join-Path $stageFull 'LIMITATIONS.md') -Force
Copy-Item -LiteralPath $usage -Destination (Join-Path $stageFull 'USAGE.md') -Force

$zip = Join-Path $packageDir "$artifactName.zip"
Compress-Archive -LiteralPath $stageFull -DestinationPath $zip -Force

# Verify the actual archive against the build and the tracked documents.
# Windows PowerShell and pwsh use different ZIP path separators.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead($zip)
try {
    $expected = @($exe, $license, $readme, $usage, $limitations, $notices, $runtime)
    if ($archive.Entries.Count -ne $expected.Count) { throw 'Unexpected portable package contents' }
    foreach ($file in $expected) {
        $entryName = "$artifactName/$(Split-Path -Leaf $file)"
        $matchesInZip = @($archive.Entries | Where-Object { $_.FullName.Replace('\', '/') -ceq $entryName })
        if ($matchesInZip.Count -ne 1) { throw "Missing or duplicate archive entry $entryName" }
        $entryStream = $matchesInZip[0].Open()
        try {
            $actual = (Get-FileHash -Algorithm SHA256 -InputStream $entryStream).Hash
        } finally { $entryStream.Dispose() }
        if ($actual -ne (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash) {
            throw "Archive entry differs from input $file"
        }
    }
} finally { $archive.Dispose() }

$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash
"$hash  $(Split-Path -Leaf $zip)" | Set-Content -LiteralPath "$zip.sha256" -Encoding ASCII

Write-Host "artifact: $zip"
Write-Host "sha256:   $hash"

if ($InstallerCompiler) {
    if ($arch -ne 'x64' -or $Configuration -ne 'release') {
        throw 'The installer requires an x64 release build'
    }
    $definition = Join-Path $windowsDir 'packaging\kern.iss'
    & $InstallerCompiler /Qp "/DKernBinary=$exe" "/DRustNotices=$runtime" "/O$packageDir" $definition
    if ($LASTEXITCODE -ne 0) { throw "ISCC failed with exit code $LASTEXITCODE" }
    $installer = Join-Path $packageDir "$artifactName-setup.exe"
    $installerHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $installer).Hash
    "$installerHash  $(Split-Path -Leaf $installer)" | Set-Content -LiteralPath "$installer.sha256" -Encoding ASCII
    Write-Host "installer: $installer"
    Write-Host "sha256:    $installerHash"
}
