# The binary built by cargo uses the standard library from the active
# toolchain. A portable copy already has that toolchain's notices beside it.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Source)
$ErrorActionPreference = 'Stop'
$local = Join-Path $Source 'COPYRIGHT-library.html'
if (Test-Path -LiteralPath $local -PathType Leaf) {
    return (Resolve-Path -LiteralPath $local).ProviderPath
}
$sysroot = & rustc --print sysroot
if ($LASTEXITCODE) { throw "rustc --print sysroot failed with exit code $LASTEXITCODE" }
$notice = Join-Path $sysroot 'share\doc\rust\COPYRIGHT-library.html'
if (!(Test-Path -LiteralPath $notice -PathType Leaf)) {
    throw 'The active Rust toolchain is missing COPYRIGHT-library.html'
}
return $notice
