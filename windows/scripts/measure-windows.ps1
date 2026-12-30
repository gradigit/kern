# Exercise the shipping binary on a local volume. Only send messages to
# the new process. No real keyboard, clipboard, profile or document access.
[CmdletBinding()]
param(
    [string]$Executable,
    [string]$Control,
    [string]$RangeProbe,
    [switch]$VerifyRanges,
    [ValidateRange(1,1000)][int]$Rounds = 3,
    [ValidateRange(1,1000)][int]$Steps = 32,
    [ValidateRange(1,20)][int]$Repeat = 1,
    [string]$Fixture,
    [ValidateRange(0,16384)][int]$WindowWidth = 0,
    [ValidateRange(0,16384)][int]$WindowHeight = 0,
    [switch]$ReferenceEdits,
    [switch]$HistoryEdits,
    [switch]$Wheel,
    [switch]$PaintTiming,
    [switch]$FindEdits,
    [switch]$FindRefresh,
    [switch]$SourceFind,
    [switch]$EditDuringFind,
    [ValidateSet('directwrite','gdi')][string]$Backend = 'directwrite'
)
$ErrorActionPreference = 'Stop'
if ($FindRefresh -or $SourceFind) { $FindEdits = $true }
if ($VerifyRanges -and !$RangeProbe) { throw '-VerifyRanges needs -RangeProbe with a built uia_probe.exe' }
$root = Split-Path -Parent $PSScriptRoot
if (!$Executable) { $Executable = Join-Path $root 'target\release\kern-shell.exe' }
if (!$Fixture) { $Fixture = Join-Path (Split-Path -Parent $root) 'test-fixtures\native-editor-benchmark.md' }
$id = [guid]::NewGuid().ToString()
$output = Join-Path $root "target\perf\$id"
$scratch = Join-Path ([IO.Path]::GetTempPath()) "KernBench-$id"
[IO.Directory]::CreateDirectory($output) | Out-Null
Write-Host "Report $output"
if (!('KernHostBench' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'measure-windows.cs')
}
$inputs = [ordered]@{ current = $Executable }
if ($Control) { $inputs['control'] = $Control }
$hashes = [ordered]@{}
try {
    [IO.Directory]::CreateDirectory($scratch) | Out-Null
    foreach ($key in $inputs.Keys) {
        $binary = Join-Path $scratch "$key.exe"
        Copy-Item -LiteralPath $inputs[$key] -Destination $binary
        $hashes[$key] = (Get-FileHash -LiteralPath $binary).Hash
    }
    if ($RangeProbe) {
        $probe = Join-Path $scratch 'uia_probe.exe'
        Copy-Item -LiteralPath $RangeProbe -Destination $probe
        $hashes['rangeProbe'] = (Get-FileHash -LiteralPath $probe).Hash
    }
    $doc = Join-Path $scratch 'fixture.md'
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Fixture).ProviderPath)
    $stream = [IO.File]::Create($doc)
    try {
        if ($ReferenceEdits) {
            $prefix = [Text.Encoding]::UTF8.GetBytes("Text at the caret.`n`nA [reference][kern-bench] in use.`n`n")
            $stream.Write($prefix,0,$prefix.Length)
        }
        if ($FindEdits) {
            $prefix = [Text.Encoding]::UTF8.GetBytes("This **editor** test uses editneedle once.`n`n")
            $stream.Write($prefix,0,$prefix.Length)
        }
        for ($i = 0; $i -lt $Repeat; ++$i) {
            if ($i) { $stream.WriteByte(10) }
            $stream.Write($bytes, 0, $bytes.Length)
        }
        if ($ReferenceEdits) {
            $suffix = [Text.Encoding]::UTF8.GetBytes("`n`n[kern-bench]: /notes`n")
            $stream.Write($suffix,0,$suffix.Length)
        }
    } finally { $stream.Dispose() }
    if ($RangeProbe) {
        $utf16Length = [IO.File]::ReadAllText($doc).Replace("`r`n","`n").Replace("`r","`n").Length
    }
    $before = (Get-FileHash -LiteralPath $doc).Hash
    $metadata = [ordered]@{
        utc = [datetime]::UtcNow.ToString('o')
        os = (Get-CimInstance Win32_OperatingSystem).Version
        cpu = (Get-CimInstance Win32_Processor).Name
        ram = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
        gpu = (Get-CimInstance Win32_VideoController).Name
        ac = [KernHostBench]::Power()
        backendRequested = $Backend
        fixture = [IO.Path]::GetFileName($Fixture)
        repeat = $Repeat
        referenceEdits = [bool]$ReferenceEdits
        historyEdits = [bool]$HistoryEdits
        paintTiming = [bool]$PaintTiming
        scrollInput = if ($Wheel) { 'wheel' } else { 'page' }
        wheelLines = [KernHostBench]::WheelLines()
        findEdits = [bool]$FindEdits
        findRefresh = [bool]$FindRefresh
        sourceFind = [bool]$SourceFind
        editDuringFind = [bool]$EditDuringFind
        measureRanges = [bool]$RangeProbe
        verifyRanges = [bool]$VerifyRanges
        bytes = (Get-Item -LiteralPath $doc).Length
        sha256 = $before
        binaries = $hashes
        requestedWidth = $WindowWidth
        requestedHeight = $WindowHeight
        steps = $Steps
        rounds = $Rounds
    }
    $metadata | ConvertTo-Json | Set-Content -Encoding UTF8 -LiteralPath (Join-Path $output 'environment.json')
    $results = Join-Path $output 'runs.csv'
    for ($round = 0; $round -lt $Rounds; ++$round) {
        $order = @($inputs.Keys)
        if ($round % 2 -eq 0) { [array]::Reverse($order) }
        foreach ($key in $order) {
            $row = [KernHostBench]::Measure($scratch, $key, $Backend, $Steps, $round, [bool]$ReferenceEdits, [bool]$FindEdits, [bool]$EditDuringFind, [bool]$FindRefresh, [bool]$SourceFind, [bool]$HistoryEdits,[bool]$VerifyRanges,[bool]$Wheel,[bool]$PaintTiming,$WindowWidth,$WindowHeight)
            if ($PaintTiming) {
                $log = Join-Path $scratch "$key-$round\paint.csv"
                Copy-Item -LiteralPath $log -Destination (Join-Path $output "$key-$round.csv")
            }
            if ($RangeProbe -and $row.RangeLength -ne $utf16Length) {
                throw "UI Automation read $($row.RangeLength) UTF-16 units, expected $utf16Length"
            }
            $row | Export-Csv -NoTypeInformation -Encoding UTF8 -Append -LiteralPath $results
            Write-Host $row
        }
    }
    if ((Get-FileHash -LiteralPath $doc).Hash -ne $before) { throw 'Benchmark modified the fixture' }
} finally {
    if (Test-Path -LiteralPath (Join-Path $scratch 'panic.log')) {
        Copy-Item -LiteralPath (Join-Path $scratch 'panic.log') -Destination $output
    }
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
