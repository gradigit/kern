# Capture one Kern window with PrintWindow and close it.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File capture-mermaid.ps1 `
#     -Fixture C:\kern-build-046\fixtures\mermaid-fixture.md `
#     -Out C:\kern-build-046\evidence\mermaid.png
param(
    [string]$Exe = "C:\kern-build-046\target\release\kern-shell.exe",
    [Parameter(Mandatory = $true)][string]$Fixture,
    [Parameter(Mandatory = $true)][string]$Out
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinCap {
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);
  public struct RECT { public int Left, Top, Right, Bottom; }
}
"@
$process = Start-Process -FilePath $Exe -ArgumentList ('"' + $Fixture + '"') -PassThru
$deadline = (Get-Date).AddSeconds(15)
while ((Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 250
    $process.Refresh()
    if ($process.MainWindowHandle -ne 0) { break }
}
if ($process.MainWindowHandle -eq 0) {
    $process.Kill()
    throw "kern-shell never opened a window"
}
# Let the first frame (and the diagram layout) paint.
Start-Sleep -Milliseconds 1500
$hwnd = $process.MainWindowHandle
$r = New-Object WinCap+RECT
[WinCap]::GetWindowRect($hwnd, [ref]$r) | Out-Null
$w = $r.Right - $r.Left
$h = $r.Bottom - $r.Top
$bmp = New-Object System.Drawing.Bitmap $w, $h
$g = [System.Drawing.Graphics]::FromImage($bmp)
$hdc = $g.GetHdc()
$ok = [WinCap]::PrintWindow($hwnd, $hdc, 2)
$g.ReleaseHdc($hdc)
$g.Dispose()
$dir = Split-Path -Parent $Out
if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Path $dir | Out-Null }
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
$null = $process.CloseMainWindow()
if (-not $process.WaitForExit(5000)) { $process.Kill() }
Write-Output ("captured {0} {1}x{2} PrintWindow={3}" -f $Out, $w, $h, $ok)
