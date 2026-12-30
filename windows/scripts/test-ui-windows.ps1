# GUI regression gate. Targets only the window this script creates.
# No foreground keystrokes, user settings, or system clipboard are needed.
[CmdletBinding()]
param([string]$Executable, [string]$UiaProbe, [switch]$IncludeFixtures, [switch]$CheckGeometry, [switch]$CheckCaret, [switch]$CheckProduct, [switch]$CheckSpelling, [switch]$CheckPickers, [ValidateRange(1,100)][int]$PickerRounds=1, [switch]$CheckRich, [switch]$CheckDiagrams, [switch]$CheckMath, [switch]$CheckImages, [switch]$CheckFiles, [switch]$CheckExport, [switch]$CheckLarge, [switch]$CheckPreferences, [switch]$CheckLinks, [switch]$CheckTabs, [switch]$CheckSidebar, [switch]$CheckStartup)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (!$Executable) { $Executable = Join-Path $root 'target\release\kern-shell.exe' }
$artifacts = Join-Path $root ('target\ui-test\' + [guid]::NewGuid())
[IO.Directory]::CreateDirectory($artifacts) | Out-Null
Write-Host "UI artifacts $artifacts"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
if (!('KernUi' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class KernUi {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int x, y; }
    [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h,ref Point pt);
    [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    public static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string name,string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint processId);
    [StructLayout(LayoutKind.Sequential)] struct UiThread {
        public int size,flags;
        public IntPtr active,focus,capture,menu,move,owner;
        public Rect caret;
    }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint id,ref UiThread info);
    [DllImport("user32.dll")] static extern bool RedrawWindow(IntPtr h,IntPtr rect,IntPtr region,uint flags);
    public static bool ReadCaret(IntPtr frame,IntPtr owner,int expectedProcess,out Rect caret) {
        caret=new Rect();
        uint process;
        var thread=GetWindowThreadProcessId(frame,out process);
        if(thread==0 || process!=expectedProcess || owner==IntPtr.Zero)
            throw new Exception("Invalid test window for caret probe");
        if(!RedrawWindow(frame,IntPtr.Zero,IntPtr.Zero,0x180)) // UPDATENOW | ALLCHILDREN
            throw new Exception("Cannot flush the editor");
        Send(frame,0,0);
        var info=new UiThread{size=Marshal.SizeOf(typeof(UiThread))};
        if(!GetGUIThreadInfo(thread,ref info) || info.focus!=owner || info.owner!=owner) return false;
        caret=info.caret;
        return caret.right>caret.left && caret.bottom>caret.top;
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode, ExactSpelling=true)]
    public static extern uint RegisterWindowMessageW(string name);
    public static IntPtr Tray(int processId) {
        var hwnd = IntPtr.Zero;
        while((hwnd=FindWindowExW(IntPtr.Zero,hwnd,"KernBackgroundWindow",null))!=IntPtr.Zero) {
            uint pid;
            GetWindowThreadProcessId(hwnd,out pid);
            if(pid==processId) return hwnd;
        }
        return IntPtr.Zero;
    }
    public static bool HasCodeTip(int processId) {
        IntPtr tip = IntPtr.Zero;
        while ((tip=FindWindowExW(IntPtr.Zero,tip,"tooltips_class32",null))!=IntPtr.Zero) {
            uint pid;
            GetWindowThreadProcessId(tip,out pid);
            if (pid==processId && Request(tip,0x40d,0,0)>0) return true; // TTM_GETTOOLCOUNT
        }
        return false;
    }
    public static IntPtr ContextMenu(int processId) {
        var menu = IntPtr.Zero;
        while((menu=FindWindowExW(IntPtr.Zero,menu,"#32768",null))!=IntPtr.Zero) {
            uint pid;
            GetWindowThreadProcessId(menu,out pid);
            if(pid==processId && IsWindowVisible(menu)) return menu;
        }
        return IntPtr.Zero;
    }
    public static IntPtr ActiveEditor(IntPtr frame) {
        var editor = IntPtr.Zero;
        while((editor=FindWindowExW(frame,editor,"KernDocumentWindow",null))!=IntPtr.Zero)
            if(IsWindowVisible(editor)) return editor;
        return IntPtr.Zero;
    }
    public static IntPtr OtherFrame(IntPtr frame,int processId) {
        var other = IntPtr.Zero;
        while((other=FindWindowExW(IntPtr.Zero,other,"KernShellWindow",null))!=IntPtr.Zero) {
            uint pid;
            GetWindowThreadProcessId(other,out pid);
            if(pid==processId && other!=frame && IsWindowVisible(other)) return other;
        }
        return IntPtr.Zero;
    }
    [DllImport("user32.dll")] static extern IntPtr GetSubMenu(IntPtr h,int position);
    [DllImport("user32.dll")] static extern uint GetMenuState(IntPtr h,uint id,uint flags);
    public static bool CurrentTheme(IntPtr h,uint choice) {
        var view=GetSubMenu(GetMenu(h),3);
        for (int i=0;i<GetMenuItemCount(view);++i) {
            var submenu=GetSubMenu(view,i);
            if(submenu==IntPtr.Zero || GetMenuState(submenu,800,0)==0xffffffff) continue;
            IntPtr ignored;
            if(SendMessageTimeoutW(h,0x117,submenu,IntPtr.Zero,2,10000,out ignored)==IntPtr.Zero)
                throw new Exception("Cannot refresh theme menu");
            for(uint id=800;id<=834;++id) {
                uint state=GetMenuState(submenu,id,0);
                if(state==0xffffffff || (id==choice)!=((state & 8)!=0)) return false;
            }
            return true;
        }
        return false;
    }
    // The modern Save dialog may omit cmb13/edt1 while its folder
    // view is active. The filename edit lives in the first visible combo.
    static IntPtr ModernFileName(IntPtr dialog) {
        var view=FindWindowExW(dialog,IntPtr.Zero,"DUIViewWndClassName",null);
        if(view==IntPtr.Zero) return IntPtr.Zero;
        var pane=FindWindowExW(view,IntPtr.Zero,"DirectUIHWND",null);
        if(pane==IntPtr.Zero) return IntPtr.Zero;
        var sink=IntPtr.Zero;
        while((sink=FindWindowExW(pane,sink,"FloatNotifySink",null))!=IntPtr.Zero) {
            var combo=FindWindowExW(sink,IntPtr.Zero,"ComboBox",null);
            if(combo==IntPtr.Zero) continue;
            var edit=FindWindowExW(combo,IntPtr.Zero,"Edit",null);
            if(edit!=IntPtr.Zero && IsWindowVisible(edit)) return edit;
        }
        return IntPtr.Zero;
    }
    public static bool PickFile(IntPtr dialog,string path) {
        IntPtr field=GetDlgItem(dialog,1148);
        if(field!=IntPtr.Zero) {
            var combo=FindWindowExW(field,IntPtr.Zero,"ComboBox",null);
            if(combo!=IntPtr.Zero) field=FindWindowExW(combo,IntPtr.Zero,"Edit",null);
        } else field=GetDlgItem(dialog,1152);
        if(field==IntPtr.Zero || !IsWindowVisible(field)) field=ModernFileName(dialog);
        if(field==IntPtr.Zero) return false;
        IntPtr ignored;
        if(SetText(field,12,IntPtr.Zero,path,2,5000,out ignored)==IntPtr.Zero || Read(field)!=path)
            throw new Exception("File picker rejected the local path");
        return PostMessageW(dialog,0x111,(IntPtr)1,IntPtr.Zero);
    }
    public static bool PathCommands(IntPtr h,bool enabled) {
        IntPtr menu=GetSubMenu(GetMenu(h),0), result;
        if(menu==IntPtr.Zero || SendMessageTimeoutW(h,0x117,menu,IntPtr.Zero,2,10000,out result)==IntPtr.Zero)
            throw new Exception("Cannot refresh File menu");
        for(uint id=110;id<=112;++id) {
            uint state=GetMenuState(menu,id,0);
            if(state==0xffffffff || enabled != ((state & 3)==0)) return false;
        }
        return true;
    }
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetLastActivePopup(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h,int id);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageTimeoutW", ExactSpelling=true)]
    static extern IntPtr SetText(IntPtr h,uint msg,IntPtr wp,string value,uint flags,uint wait,out IntPtr result);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageTimeoutW", ExactSpelling=true)]
    static extern IntPtr ReadText(IntPtr h,uint msg,IntPtr wp,System.Text.StringBuilder value,uint flags,uint wait,out IntPtr result);
    public static string Read(IntPtr h) {
        var buf = new System.Text.StringBuilder(Math.Max(1024, Request(h,14,0,0) + 1));
        IntPtr result;
        if(ReadText(h,13,(IntPtr)buf.Capacity,buf,2,5000,out result)==IntPtr.Zero)
            throw new Exception("Control read failed");
        return buf.ToString();
    }
    public static void Choose(IntPtr dialog,int id,int index) {
        var h=GetDlgItem(dialog,id);
        IntPtr ignored;
        if(h==IntPtr.Zero || !IsWindowVisible(h) || index<0 ||
           Request(h,id==2201 ? 0x186u : 0x14eu,index,0)!=index ||
           SendMessageTimeoutW(dialog,0x111,(IntPtr)(id+65536),h,2,10000,out ignored)==IntPtr.Zero)
            throw new Exception("Settings control "+id+" failed to select "+index);
    }
    public static void Face(IntPtr dialog,string name) {
        var h=GetDlgItem(dialog,2304);
        IntPtr row;
        if(SetText(h,0x158,(IntPtr)(-1),name,2,10000,out row)==IntPtr.Zero || row.ToInt32()<0)
            throw new Exception("Missing font "+name);
        Choose(dialog,2304,row.ToInt32());
    }
    public static void Width(IntPtr dialog,int tick) {
        var h=GetDlgItem(dialog,2311);
        IntPtr ignored;
        if(h==IntPtr.Zero || SendMessageTimeoutW(h,0x405,(IntPtr)1,(IntPtr)tick,2,5000,out ignored)==IntPtr.Zero ||
           SendMessageTimeoutW(dialog,0x114,(IntPtr)8,h,2,10000,out ignored)==IntPtr.Zero)
            throw new Exception("Could not change column width");
    }
    public static void Fill(IntPtr h,int id,string text) {
        var control = GetDlgItem(h,id);
        IntPtr result;
        if(SetText(control,12,IntPtr.Zero,text,2,5000,out result)==IntPtr.Zero ||
           result==IntPtr.Zero || Read(control)!=text) throw new Exception("Field did not accept the value");
    }
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool SystemParametersInfoW(
        uint action, uint unused, out uint value, uint flags);
    public static bool HorizontalWheelEnabled() {
        uint chars;
        return !SystemParametersInfoW(0x006c,0,out chars,0) || chars!=0; // SPI_GETWHEELSCROLLCHARS
    }
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h,IntPtr dc,uint flags);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect rect);
    [StructLayout(LayoutKind.Sequential)] public struct Rect { public int left,top,right,bottom; }
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h,uint msg,IntPtr wp,IntPtr lp);
    [DllImport("user32.dll",SetLastError=true)] public static extern IntPtr SendMessageTimeoutW(IntPtr h,uint msg,IntPtr wp,IntPtr lp,uint flags,uint wait,out IntPtr result);
    public static void Send(IntPtr h,uint msg,int wp) { SendAt(h,msg,wp,0); }
    public static void SendAt(IntPtr h,uint msg,int wp,int lp) { Request(h,msg,wp,lp); }
    public static int Request(IntPtr h,uint msg,int wp,int lp) {
        IntPtr result;
        var start = System.Diagnostics.Stopwatch.GetTimestamp();
        if(SendMessageTimeoutW(h,msg,(IntPtr)wp,(IntPtr)lp,2,10000,out result)==IntPtr.Zero) {
            int code = Marshal.GetLastWin32Error();
            var elapsed = (System.Diagnostics.Stopwatch.GetTimestamp()-start)*1000/System.Diagnostics.Stopwatch.Frequency;
            throw new Exception("Window did not answer message 0x"+msg.ToString("X")+", wParam="+wp+", error "+code+", elapsed "+elapsed+" ms");
        }
        return result.ToInt32();
    }
}
'@
}
function Save-Frame([string]$name,[IntPtr]$target=$window,[int]$settleMs=180) {
    if ($settleMs -gt 0) { Start-Sleep -Milliseconds $settleMs }
    $r = New-Object KernUi+Rect
    if (![KernUi]::GetWindowRect($target,[ref]$r)) { throw 'Window lost' }
    $bitmap = [Drawing.Bitmap]::new(($r.right-$r.left),($r.bottom-$r.top))
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $dc = $graphics.GetHdc()
        try {
            if (![KernUi]::PrintWindow($target,$dc,2)) { throw 'Capture failed' }
        } finally { $graphics.ReleaseHdc($dc) }
        $bitmap.Save((Join-Path $artifacts "$name.png"),[Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}
function Assert-FlowchartLabels([string]$frame) {
    # The default light sample contains three rectangular nodes. Locate the
    # corners by their border so reflow, font metrics and chrome can vary.
    $bitmap = [Drawing.Bitmap]::new((Join-Path $artifacts "$frame.png"))
    try {
        $border = [Drawing.Color]::FromArgb(63,102,147).ToArgb()
        $count = 0
        for ($y=1; $y -lt $bitmap.Height-12; $y++) {
            for ($x=1; $x -lt $bitmap.Width-12; $x++) {
                if ($bitmap.GetPixel($x,$y).ToArgb() -ne $border -or
                    $bitmap.GetPixel(($x-1),$y).ToArgb() -eq $border -or
                    $bitmap.GetPixel($x,($y-1)).ToArgb() -eq $border) { continue }
                $r=$x+1
                $b=$y+1
                while ($r -lt $bitmap.Width -and $bitmap.GetPixel($r,$y).ToArgb() -eq $border) { $r++ }
                while ($b -lt $bitmap.Height -and $bitmap.GetPixel($x,$b).ToArgb() -eq $border) { $b++ }
                if ($r-$x -lt 12 -or $b-$y -lt 12) { continue }
                $count++
                $ink=0
                for ($j=$y+2; $j -lt $b-2; $j++) {
                    for ($i=$x+2; $i -lt $r-2; $i++) {
                        if ($bitmap.GetPixel($i,$j).G -lt 130) { $ink++ }
                    }
                }
                if ($ink -lt 12) { throw "$frame has an empty flowchart box at ($x,$y)" }
            }
        }
        if ($count -ne 3) { throw "$frame has $count flowchart boxes, expected three" }
    } finally { $bitmap.Dispose() }
}
function Invoke-CheckedTask([string]$frame = 'document') {
    # Find two solid perpendicular strokes inside the rounded blue box.
    # This checks actual pixels and does not assume a font or monitor DPI.
    $r = New-Object KernUi+Rect
    if (![KernUi]::GetWindowRect($window,[ref]$r)) { throw 'Window lost' }
    $image = [Drawing.Bitmap]::new((Join-Path $artifacts "$frame.png"))
    try {
        $blue = [Drawing.Color]::FromArgb(0,102,204).ToArgb()
        for ($y = 35; $y -lt $image.Height - 9; $y++) {
            for ($x = 10; $x -lt [Math]::Min([int]($image.Width/2)+300,$image.Width - 9); $x++) {
                if ($image.GetPixel($x,$y).ToArgb() -ne $blue) { continue }
                for ($i = 1; $i -lt 9; $i++) {
                    if ($image.GetPixel(($x+$i),$y).ToArgb() -ne $blue -or
                        $image.GetPixel($x,($y+$i)).ToArgb() -ne $blue) { break }
                }
                if ($i -ne 9) { continue }
                $pt = New-Object KernUi+Point
                $pt.x = $r.left + $x + 4
                $pt.y = $r.top + $y + 4
                if (![KernUi]::ScreenToClient($window,[ref]$pt)) { throw 'Cannot locate checkbox' }
                $xy = ($pt.y -shl 16) -bor $pt.x
                [KernUi]::SendAt($window,0x201,1,$xy)
                [KernUi]::SendAt($window,0x202,0,$xy)
                return
            }
        }
        throw 'Checked task missing in the captured frame'
    } finally { $image.Dispose() }
}
function Assert-AccessibleDocument([string]$name, [string]$expected, [string]$selection = '', [int]$start = 0, [switch]$Exercise, [switch]$Directions, [switch]$Pickers, [switch]$Recent, [string]$Controls, [IntPtr]$ControlParent = [IntPtr]::Zero, [string]$Heading, [string]$ChooseHeading, [switch]$PrependHeading, [IntPtr]$Popup = [IntPtr]::Zero, [string]$CodeLanguage = '') {
    if (!$UiaProbe) { return }
    # Rust writes UTF-8 to redirected stdout. Windows PowerShell 5.1
    # otherwise decodes native output through the current console code page.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $probeInfo = New-Object Diagnostics.ProcessStartInfo
    $probeInfo.FileName = (Resolve-Path -LiteralPath $UiaProbe).ProviderPath
    $probeInfo.Arguments = [string]$window.ToInt64()
    if ($CodeLanguage -and $Popup -eq [IntPtr]::Zero) {
        $probeInfo.Arguments = [string]([KernUi]::ActiveEditor($window)).ToInt64() + ' --code-headers'
    }
    if ($Popup -ne [IntPtr]::Zero) {
        $menu = if ($CodeLanguage) { '--code-menu' } else { '--spelling-menu' }
        $probeInfo.Arguments = "$($Popup.ToInt64()) $menu $($app.Id)"
    }
    if ($Pickers) {
        $probeInfo.Arguments = [string]([KernUi]::ActiveEditor($window)).ToInt64() + ' --pickers'
    }
    if ($Controls) {
        if ($ControlParent -eq [IntPtr]::Zero) { throw 'Missing control parent' }
        $probeInfo.Arguments = [string]$ControlParent.ToInt64() + " --controls $Controls"
    }
    if ($Recent) {
        $probeInfo.Arguments = [string]([KernUi]::ActiveEditor($window)).ToInt64() + ' --recent-picker'
    }
    if ($Heading) {
        $list = [KernUi]::GetDlgItem($window,701)
        if (!$ChooseHeading) { $ChooseHeading = '-' }
        $probeInfo.Arguments += " --sidebar $($list.ToInt64()) $ChooseHeading"
        if ($PrependHeading) { $probeInfo.Arguments += ' --prepend-heading' }
    }
    if ($CheckGeometry) { $probeInfo.Arguments += ' --geometry' }
    if ($Directions) { $probeInfo.Arguments += ' --directions' }
    if ($Exercise) { $probeInfo.Arguments += ' --exercise-accessibility' }
    $probeInfo.UseShellExecute = $false
    $probeInfo.CreateNoWindow = $true
    $probeInfo.RedirectStandardOutput = $true
    $probeInfo.StandardOutputEncoding = [Text.UTF8Encoding]::new($false, $true)
    $readyMs = $clock.ElapsedMilliseconds
    $probe = [Diagnostics.Process]::Start($probeInfo)
    $startedMs = $clock.ElapsedMilliseconds
    try {
        $read = $probe.StandardOutput.ReadToEndAsync()
        if (!$probe.WaitForExit(15000)) {
            $probe.Kill()
            if ($probe.WaitForExit(5000)) {
                [IO.File]::WriteAllText((Join-Path $artifacts "$name-partial.txt"),$read.GetAwaiter().GetResult())
            }
            throw "UI Automation probe timed out at $name"
        }
        $result = $read.GetAwaiter().GetResult().Replace("`r","")
        $exit = $probe.ExitCode
        if ($Pickers -or $Recent) {
            $result += "HostMs.Ready=$readyMs`nHostMs.Started=$startedMs`nHostMs.Finished=$($clock.ElapsedMilliseconds)`n"
        }
    } finally { $probe.Dispose() }
    [IO.File]::WriteAllText((Join-Path $artifacts "$name.txt"),$result)
    $expected = $expected.Replace("`r","")
    if ($Popup -ne [IntPtr]::Zero) {
        if ($CodeLanguage) {
            if ($exit -or !$result.Contains("CopyCode=$CodeLanguage`n")) {
                throw "Native code menu truncated the language. $result"
            }
            return
        }
        if ($exit -or $result -notmatch 'Spelling=invoked') { throw "Native menu invocation failed. $result" }
        return
    }
    if ($CodeLanguage) {
        if ($exit -or !$result.Contains("CodeRange=$CodeLanguage`n")) {
            throw "Code button or linked Markdown range missing. $result"
        }
        return
    }
    if ($Controls) {
        if ($exit -or !$result.Contains("Controls=$Controls`n")) {
            throw "UI Automation could not identify the $Controls controls (client exit $exit). $result"
        }
        return
    }
    $end = $start + $selection.Length
    if ($Heading -and !$result.Contains("SidebarSelected=$Heading`n")) {
        throw "Unexpected heading selection $result"
    }
    if ($Heading) {
        $names = if ($expected.StartsWith('# Added')) { 'Added|Alpha|Beta|Gamma' } else { 'Alpha|Beta|Gamma' }
        if (!$result.Contains("Sidebar=$names`n")) { throw "Unexpected heading names $result" }
    }
    if ($exit -or ($Recent -and $result -notmatch 'Recent=OK') -or ($Pickers -and $result -notmatch 'Pickers=OK') -or ($Directions -and $result -notmatch 'Directions=OK') -or ($Exercise -and $result -notmatch 'Exercise=OK') -or $result -notmatch 'Probe=OK' -or ($CheckGeometry -and $result -notmatch 'Geometry=OK') -or
        $result -notmatch 'TextPattern2=OK' -or $result -match 'Pattern=ERR' -or
        !$result.Contains("Value=$expected ReadOnly=BOOL(0)") -or
        !$result.Contains("DocumentText.len=$($expected.Length) ") -or
        !$result.Contains("Selection.Text=$selection`n") -or
        !$result.Contains("Selection.Offset=$start`n") -or
        !$result.Contains("Selection.EndOffset=$end`n") -or
        !$result.Contains("Caret.Offset=$end`n")) { throw "UI Automation failure $result" }
}
function Invoke-MenuItem([int]$id) { [KernUi]::Send($window,0x111,$id) }
function Read-NonemptySnapshot([string]$file,[int]$timeoutMs) {
    # Kern publishes completed files by replacement. Open one generation
    # without blocking that replacement. In particular, the Save dialog
    # can create and remove an empty file before the export worker starts.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $sharing = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
    do {
        try {
            $stream = [IO.File]::Open($file,[IO.FileMode]::Open,[IO.FileAccess]::Read,$sharing)
            try {
                $reader = [IO.StreamReader]::new($stream,[Text.Encoding]::UTF8)
                try { $text = $reader.ReadToEnd() } finally { $reader.Dispose() }
            } finally { $stream.Dispose() }
            if ($text.Length) { return $text }
            $reason = 'empty file'
        } catch [IO.IOException] {
            $reason = $_.Exception.Message
        }
        Start-Sleep -Milliseconds 40
    } while ($clock.ElapsedMilliseconds -lt $timeoutMs)
    throw "Timed out reading $file ($reason)"
}
function Read-TestPreferences {
    $file = Join-Path $artifacts 'Kern\config.json'
    return (Read-NonemptySnapshot $file 2000 | ConvertFrom-Json)
}
function Open-Settings {
    Invoke-MenuItem 105
    for ($i=0; $i -lt 100; ++$i) {
        $popup = [KernUi]::GetLastActivePopup($window)
        if ($popup -ne $window -and [KernUi]::IsWindowVisible($popup) -and
            [KernUi]::GetDlgItem($popup,2201) -ne [IntPtr]::Zero) { return $popup }
        Start-Sleep -Milliseconds 60
    }
    throw 'Missing native Settings dialog'
}
function Set-HorizontalTables([bool]$enabled) {
    $settings=Open-Settings
    [KernUi]::Choose($settings,2201,1)
    $box=[KernUi]::GetDlgItem($settings,2411)
    if (![KernUi]::IsWindowVisible($box)) { throw 'Missing table overflow control' }
    [KernUi]::Send($box,0xf5,0)
    if ([bool](Read-TestPreferences).horizontal_tables -ne $enabled) { throw 'Table overflow setting was not saved' }
    [KernUi]::Send($settings,0x111,1)
}
function Test-TableScroll([string]$expected) {
    $editor=[KernUi]::ActiveEditor($window)
    $bounds=New-Object KernUi+Rect
    if (![KernUi]::GetWindowRect($editor,[ref]$bounds)) { throw 'Missing editor bounds' }
    # Preserve the caret in the final cell. It should scroll into view
    # initially and return to the same position after Shift+wheel.
    Set-HorizontalTables $true
    [KernUi]::Send($window,0x100,9)
    Save-Frame 'table-right'
    Assert-AccessibleDocument 'table-right' $expected '' ($expected.Replace("`r",'').Length - 2)
    $point=(($bounds.top+18) -shl 16) -bor (($bounds.left+180) -band 0xffff)
    [KernUi]::SendAt($editor,0x20e,(-2400 -shl 16),$point)
    Save-Frame 'table-left'
    [KernUi]::SendAt($editor,0x20a,((-2400 -shl 16) -bor 4),$point)
    Save-Frame 'table-shift'
    $a=[Drawing.Bitmap]::new((Join-Path $artifacts 'table-right.png'))
    $b=[Drawing.Bitmap]::new((Join-Path $artifacts 'table-left.png'))
    $c=[Drawing.Bitmap]::new((Join-Path $artifacts 'table-shift.png'))
    try {
        # A DirectWrite bitmap target bypasses the GDI clip. Check both
        # margins on the rendered window, including the scrolled edge.
        $frame=New-Object KernUi+Rect
        if (![KernUi]::GetWindowRect($window,[ref]$frame)) { throw 'Missing frame' }
        $left=$bounds.left-$frame.left
        $top=$bounds.top-$frame.top
        $right=$bounds.right-$frame.left
        $dpi=[KernUi]::GetDpiForWindow($editor)/96.0
        $bg=$a.GetPixel($left+2,$top+2).ToArgb()
        for($y=$top+4;$y -lt $top+120*$dpi;$y+=2) {
            for($i=3;$i -le 30;$i+=3) {
                if ($a.GetPixel($left+$i,$y).ToArgb() -ne $bg -or
                    $b.GetPixel($right-[int](19*$dpi)-$i,$y).ToArgb() -ne $bg) {
                    throw "Text escaped the wide table viewport at $i, $y"
                }
            }
        }
        $moved=0
        $restored=0
        for($y=53;$y -lt 178;$y+=2){
            for($x=24;$x -lt $a.Width-40;$x+=2){
                $p=$a.GetPixel($x,$y).ToArgb()
                if ($p -ne $b.GetPixel($x,$y).ToArgb()) { ++$moved }
                if ($p -ne $c.GetPixel($x,$y).ToArgb()) { ++$restored }
            }
        }
        if ([KernUi]::HorizontalWheelEnabled()) {
            if ($moved -lt 100 -or $restored -gt 100) { throw "Horizontal wheel failed ($moved changed, $restored after return)" }
        } elseif ($moved -gt 100 -or $restored -gt 100) {
            throw "Wheel movement despite disabled horizontal scrolling ($moved, $restored)"
        }
    } finally { $a.Dispose(); $b.Dispose(); $c.Dispose() }
    Set-HorizontalTables $false
    Assert-Document $expected
}
function Test-About {
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]900,[IntPtr]::Zero)) { throw 'Help menu failed' }
    for ($i = 0; $i -lt 100; ++$i) {
        $dialog = [KernUi]::GetLastActivePopup($window)
        if ($dialog -ne $window -and [KernUi]::IsWindowVisible($dialog) -and
            [KernUi]::GetDlgItem($dialog,2801) -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 60
    }
    if ($i -eq 100 -or [KernUi]::Read($dialog) -ne 'About Kern') { throw 'No About dialog' }
    $version = (Get-Item -LiteralPath $info.FileName).VersionInfo.ProductVersion
    $label = [KernUi]::Read([KernUi]::GetDlgItem($dialog,2801))
    if (!$version -or $label -notlike "Kern $version for Windows*") { throw "About $label vs $version" }
    Save-Frame 'about' $dialog
    [KernUi]::Send($dialog,0x111,1)
}
function Test-EditorPreferences([IntPtr]$dialog) {
    Assert-AccessibleDocument 'uia-settings' '' -Controls settings -ControlParent $dialog
    [KernUi]::Choose($dialog,2201,2)
    Assert-AccessibleDocument 'uia-attachment-settings' '' -Controls attachments -ControlParent $dialog
    [KernUi]::Choose($dialog,2201,0)
    [KernUi]::Face($dialog,'System default')
    [KernUi]::Choose($dialog,2315,1)
    if ((Read-TestPreferences).font_design -ne 'rounded') { throw 'No Rounded design' }
    $report = Join-Path $artifacts 'appearance.log'
    $backend = Get-Content -LiteralPath $report -Tail 1
    if ($backend -like '*text-backend=directwrite*' -and $backend -like '*family=Segoe UI *' -and
        (Test-Path -LiteralPath (Join-Path $env:WINDIR 'Fonts\ARLRDBD.TTF'))) {
        throw "Rounded resolved to the default face $backend"
    }
    Save-Frame 'rounded'
    [KernUi]::Choose($dialog,2315,2)
    [KernUi]::Fill($dialog,2304,'Unavailable Kern Test')
    [KernUi]::Send($dialog,0x111,((4 -shl 16) -bor 2304))
    if ((Read-TestPreferences).font_family -ne 'Unavailable Kern Test') { throw 'Typed font preference missing' }
    $backend = Get-Content -LiteralPath $report -Tail 1
    if ($backend -like '*text-backend=directwrite*' -and $backend -notlike '*family=Georgia *') {
        throw "Missing serif fallback $backend"
    }
    [KernUi]::Face($dialog,'Consolas')
    $backend = Get-Content -LiteralPath $report -Tail 1
    if ($backend -like '*text-backend=directwrite*' -and $backend -notlike '*family=Consolas *') {
        throw "Explicit family was ignored $backend"
    }
    [KernUi]::Face($dialog,'System default')
    [KernUi]::Choose($dialog,2315,3)
    if ((Read-TestPreferences).font_design -ne 'monospaced') { throw 'No Monospaced design' }
    [KernUi]::Choose($dialog,2315,0)
    [KernUi]::Choose($dialog,2309,1)
    $prefs = Read-TestPreferences
    if ($prefs.readable_width -ne 760) { throw 'Wrong centered default' }
    [KernUi]::Width($dialog,16)
    if ((Read-TestPreferences).readable_width -ne 880) { throw 'Width slider was ignored' }
    [KernUi]::Choose($dialog,2309,0)
    [KernUi]::Choose($dialog,2309,1)
    if ((Read-TestPreferences).readable_width -ne 880) { throw 'Centered width was lost' }
    [KernUi]::Width($dialog,10)
    [KernUi]::Choose($dialog,2309,0)
    [KernUi]::Choose($dialog,2201,1)
    [KernUi]::Choose($dialog,2401,2)
    if (!(Read-TestPreferences).source_mode) { throw 'Source view not persisted' }
    [KernUi]::Choose($dialog,2401,1)
    if (!(Read-TestPreferences).reveal_syntax) { throw 'Hybrid view not persisted' }
    [KernUi]::Choose($dialog,2401,0)
    [KernUi]::Choose($dialog,2405,1)
    [KernUi]::Choose($dialog,2407,1)
    [KernUi]::Send([KernUi]::GetDlgItem($dialog,2408),0xf5,0)
    [KernUi]::Send([KernUi]::GetDlgItem($dialog,2409),0xf5,0)
    $spelling = [KernUi]::GetDlgItem($dialog,2412)
    if ($spelling -eq [IntPtr]::Zero -or ![KernUi]::IsWindowVisible($spelling) -or !(Read-TestPreferences).spellcheck) {
        throw 'Spelling must be visible and on by default'
    }
    [KernUi]::Send($spelling,0xf5,0)
    if ((Read-TestPreferences).spellcheck) { throw 'Spelling opt-out was not saved' }
    [KernUi]::Send($spelling,0xf5,0)
    if (!(Read-TestPreferences).spellcheck) { throw 'Spelling opt-in was not saved' }
    Save-Frame 'settings-editing' $dialog
    $prefs=Read-TestPreferences
    if ($prefs.ordered_tasks -or $prefs.heading_checkboxes -or $prefs.task_rendering -ne 'kern' -or
        $prefs.checkbox_hit_target -ne 'marker') { throw 'Task settings not applied' }
    Save-Frame 'task-options'
    [KernUi]::Choose($dialog,2405,0)
    [KernUi]::Choose($dialog,2407,0)
    [KernUi]::Send([KernUi]::GetDlgItem($dialog,2408),0xf5,0)
    [KernUi]::Send([KernUi]::GetDlgItem($dialog,2409),0xf5,0)
    [KernUi]::Choose($dialog,2201,0)
}
function Test-MarkdownExport {
    $settings=Open-Settings
    [KernUi]::Choose($settings,2201,3)
    [KernUi]::Choose($settings,2601,1)
    [KernUi]::Choose($settings,2605,1)
    $prefs=Read-TestPreferences
    if ($prefs.export_dialect -ne 'kern' -or $prefs.ordered_list_numbering -ne 'preserveTyped') {
        throw 'Export dialect and numbering did not persist'
    }
    [KernUi]::Choose($settings,2601,0)
    [KernUi]::Choose($settings,2605,0)
    [KernUi]::Choose($settings,2603,2)
    Save-Frame 'settings-export' $settings
    [KernUi]::Send($settings,0x111,1)
    $copy=Join-Path $artifacts 'Exported Markdown.md'
    $hash = (Get-FileHash -LiteralPath $path).Hash
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]113,[IntPtr]::Zero)) { throw 'Export command failed' }
    for ($i=0; $i -lt 130; ++$i) {
        $picker=[KernUi]::GetLastActivePopup($window)
        if ($picker -ne $window -and [KernUi]::IsWindowVisible($picker) -and [KernUi]::PickFile($picker,$copy)) { break }
        Start-Sleep -Milliseconds 70
    }
    if ($i -eq 130) { throw 'Export picker missing' }
    $exported = Read-NonemptySnapshot $copy 6000
    if (![string]::Equals($exported,$sample.Replace('## [ ] Checklist','- [ ] Checklist'),[StringComparison]::Ordinal)) {
        throw "Export changed unrelated text in $copy"
    }
    $app.Refresh()
    if ((Get-FileHash -LiteralPath $path).Hash -ne $hash -or $app.MainWindowTitle -ne 'sample.md - Kern') {
        throw 'Export modified the active document'
    }
    $settings=Open-Settings
    [KernUi]::Choose($settings,2201,3)
    [KernUi]::Choose($settings,2603,0)
    [KernUi]::Send($settings,0x111,1)
}

function Test-Theme {
    if (![KernUi]::CurrentTheme($window,800)) { throw 'System appearance was not selected' }
    Invoke-MenuItem 802
    if (![KernUi]::CurrentTheme($window,802) -or (Read-TestPreferences).theme -ne 'kern-graphite') {
        throw 'Failed to select Kern Graphite'
    }
    Save-Frame 'graphite'
    $image = [Drawing.Bitmap]::new((Join-Path $artifacts 'graphite.png'))
    try {
        if ($image.GetPixel(($image.Width-55),($image.Height-78)).ToArgb() -ne [Drawing.Color]::FromArgb(16,16,14).ToArgb() -or
            $image.GetPixel(34,($image.Height-78)).ToArgb() -ne [Drawing.Color]::FromArgb(24,24,22).ToArgb()) {
            throw 'Editor or sidebar did not apply the Graphite surface colors'
        }
    } finally { $image.Dispose() }
    $theme = Join-Path $artifacts 'local color theme.json'
    [IO.File]::WriteAllText($theme,'{"name":"Cobalt","appearance":"light","textColor":"#183386","linkColor":"#6760db","codeBlockBackground":"#ddedff","fontSize":18}')
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]834,[IntPtr]::Zero)) { throw 'Theme menu failed' }
    for ($i=0; $i -lt 100; ++$i) {
        $picker = [KernUi]::GetLastActivePopup($window)
        if ($picker -ne $window -and [KernUi]::IsWindowVisible($picker) -and [KernUi]::PickFile($picker,$theme)) { break }
        Start-Sleep -Milliseconds 70
    }
    if ($i -eq 100) { throw 'Theme file picker failed' }
    for ($i=0; $i -lt 100; ++$i) {
        Start-Sleep -Milliseconds 70
        $prefs = Read-TestPreferences
        if ($prefs.theme -eq 'custom') { break }
    }
    if ($i -eq 100 -or $prefs.custom_theme.name -ne 'Cobalt' -or $prefs.font_size -ne 18 -or
        ![KernUi]::CurrentTheme($window,833)) { throw 'Theme JSON import failed' }
    Save-Frame 'custom-theme'
    Invoke-MenuItem 505
    Invoke-MenuItem 800
    Invoke-MenuItem 833
    if ((Read-TestPreferences).font_size -ne 16 -or ![KernUi]::CurrentTheme($window,833)) {
        throw 'Re-selecting a theme overwrote the current typography'
    }
    Invoke-MenuItem 800
}
function Enter-Text([string]$value) {
    foreach ($c in $value.ToCharArray()) { [KernUi]::Send($window,0x102,[int]$c) }
}
function Read-TestCaret([IntPtr]$owner, [string]$stage) {
    $rect = New-Object KernUi+Rect
    for ($attempt=0; $attempt -lt 100; ++$attempt) {
        if ([KernUi]::ReadCaret($window,$owner,$app.Id,[ref]$rect)) { return $rect }
        Start-Sleep -Milliseconds 20
    }
    throw "No Windows caret at $stage"
}
function Test-EditorCaret {
    $editor = [KernUi]::ActiveEditor($window)
    $first = Read-TestCaret $editor 'document'
    [KernUi]::Send($window,0x100,0x27)
    $second = Read-TestCaret $editor 'right arrow'
    if ($second.left -le $first.left) { throw 'Unmoved text caret' }
    [KernUi]::Send($window,0x100,0x25)
    Invoke-MenuItem 403
    $prompt = Read-TestCaret $editor 'palette'
    Enter-Text 'open'
    $filtered = Read-TestCaret $editor 'filter'
    if ($filtered.left -le $prompt.left) { throw 'Unmoved palette caret' }
    [KernUi]::Send($window,0x100,0x1b)
    Invoke-MenuItem 208
    $query = [KernUi]::GetDlgItem($editor,1001)
    $field = Read-TestCaret $query 'Find'
    [KernUi]::Send($query,0x100,0x1b)
    $restored = Read-TestCaret $editor 'Find closed'
    if ($restored.left -ne $first.left -or $restored.top -ne $first.top) {
        throw 'Document caret did not return to the initial position'
    }
    [ordered]@{ document=$first; right=$second; palette=$prompt; filtered=$filtered; find=$field; restored=$restored } |
        ConvertTo-Json | Set-Content -Encoding utf8 -LiteralPath (Join-Path $artifacts 'caret.json')
    Write-Host 'Native caret tracked document, palette and Find focus'
}
function Test-EditorPopup([string]$name, [string]$language = '') {
    $editor = [KernUi]::ActiveEditor($window)
    if ($editor -eq [IntPtr]::Zero) { throw "Missing editor for $name" }
    if (![KernUi]::PostMessageW($editor,0x7b,$editor,[IntPtr](-1))) { throw 'Keyboard popup failed' }
    try {
        for ($i=0; $i -lt 100; $i++) {
            $popup = [KernUi]::ContextMenu($app.Id)
            if ($popup -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 40
        }
        if ($popup -eq [IntPtr]::Zero) { throw "Native $name menu did not open" }
        Save-Frame "$name-menu" $popup
        Assert-AccessibleDocument "uia-$name" '' -Popup $popup -CodeLanguage $language
        if ($language) {
            # Only inspect Copy code, leaving the desktop clipboard alone.
            [void][KernUi]::PostMessageW($editor,0x1f,[IntPtr]::Zero,[IntPtr]::Zero)
        }
        for ($i=0; $i -lt 50 -and [KernUi]::ContextMenu($app.Id) -ne [IntPtr]::Zero; $i++) {
            Start-Sleep -Milliseconds 40
        }
        if ([KernUi]::ContextMenu($app.Id) -ne [IntPtr]::Zero) { throw "$name popup did not dismiss" }
    } finally {
        if ([KernUi]::ContextMenu($app.Id) -ne [IntPtr]::Zero) {
            [void][KernUi]::PostMessageW($editor,0x1f,[IntPtr]::Zero,[IntPtr]::Zero)
        }
    }
}

function Test-CodeHeaders {
    Invoke-MenuItem 501
    Invoke-MenuItem 207
    $language = 'Very-Long-Language-Name-With-More-Than-Twenty-Four-Characters'
    $lines = @('# Code', '', '~~~TypeScript extra', 'const x = 42;', '~~~', '',
               '> ~~~Rust', '> let x = 2;', '> ~~~', '', "~~~$language other", 'last one', '~~~')
    for ($i=0; $i -lt $lines.Length; ++$i) {
        if ($i) { [KernUi]::Send($window,0x100,13) }
        Enter-Text $lines[$i]
    }
    [KernUi]::Send($window,0x100,38)
    Invoke-MenuItem 501
    Invoke-MenuItem 103
    Assert-Document ($lines -join $nl)
    Save-Frame 'code-headers'
    $editor = [KernUi]::ActiveEditor($window)
    $scale = [KernUi]::GetDpiForWindow($editor)/96.0
    [KernUi]::SendAt($editor,0x200,0,(([int](105*$scale) -shl 16) -bor [int](135*$scale)))
    Save-Frame 'code-hover' $window 45
    $rect = New-Object KernUi+Rect
    if (![KernUi]::GetWindowRect($window,[ref]$rect)) { throw 'Window lost' }
    $height = $rect.bottom - $rect.top
    $width = $rect.right - $rect.left
    try {
        if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,400,$height,22)) { throw 'Resize failed' }
        Save-Frame 'code-narrow'
        if (![KernUi]::HasCodeTip($app.Id)) { throw 'Missing tooltip for clipped code language' }
        Assert-AccessibleDocument 'uia-code-button' '' -CodeLanguage $language
        Test-EditorPopup 'code' $language
    } finally {
        if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,$width,$height,22)) { throw 'Restore failed' }
    }
    Invoke-MenuItem 103
    Assert-Document ($lines -join $nl)
}

function Test-SpellingPopup {
    # Optional because a matching English dictionary must be installed.
    if (!$UiaProbe) { throw 'CheckSpelling requires -UiaProbe and an English dictionary' }
    Invoke-MenuItem 207
    Enter-Text 'A speling'
    Start-Sleep -Milliseconds 850
    Test-EditorPopup 'spelling'
    Invoke-MenuItem 103
    Assert-Document 'A spelling'
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document 'A speling'
    Invoke-MenuItem 207
}
function Wait-Autosave([string]$expected) {
    for ($attempt=0; $attempt -lt 100; $attempt++) {
        Start-Sleep -Milliseconds 100
        $app.Refresh()
        if (!$app.MainWindowTitle.StartsWith('*') -and [IO.File]::ReadAllText($path) -ceq $expected) { return }
    }
    throw 'Timed out waiting for autosave'
}
function Assert-Document([string]$expected) {
    $actual = [IO.File]::ReadAllText($path)
    if ($actual -cne $expected) { throw "Unexpected bytes on disk. Expected '$expected', got '$actual'" }
}
function Open-LinkEditor {
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]305,[IntPtr]::Zero)) { throw 'Link menu failed' }
    for ($attempt=0; $attempt -lt 100; ++$attempt) {
        $popup = [KernUi]::GetLastActivePopup($window)
        if ($popup -ne $window -and [KernUi]::IsWindowVisible($popup) -and
            [KernUi]::GetDlgItem($popup,2102) -ne [IntPtr]::Zero) { return $popup }
        Start-Sleep -Milliseconds 50
    }
    throw 'Missing link editor'
}
function Close-LinkEditor([IntPtr]$popup,[int]$button) {
    if (![KernUi]::PostMessageW($popup,0x111,[IntPtr]$button,[IntPtr]::Zero)) { throw 'Link response failed' }
    # EndDialog returns before the owner resumes and applies the change.
    for ($i=0; $i -lt 100; ++$i) {
        if (![KernUi]::IsWindowVisible($popup)) { [KernUi]::Send($window,0,0); return }
        Start-Sleep -Milliseconds 50
    }
    $front = [KernUi]::GetLastActivePopup($window)
    throw "Link editor did not close on $button. Current popup $([KernUi]::Read($front)), address $([KernUi]::Read([KernUi]::GetDlgItem($popup,2102)))"
}
function Test-Links {
    Enter-Text 'Label'
    Invoke-MenuItem 207
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]306,[IntPtr]::Zero)) { throw 'Image picker failed' }
    for ($attempt=0; $attempt -lt 120; ++$attempt) {
        $picker = [KernUi]::GetLastActivePopup($window)
        if ($picker -ne $window -and [KernUi]::IsWindowVisible($picker) -and
            [KernUi]::Read($picker) -eq 'Insert image') { break }
        Start-Sleep -Milliseconds 100
    }
    if ($attempt -eq 120) { throw 'Missing native image picker' }
    [void][KernUi]::PostMessageW($picker,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
    for ($attempt=0; $attempt -lt 120 -and [KernUi]::IsWindowVisible($picker); ++$attempt) {
        Start-Sleep -Milliseconds 50
    }
    if ($attempt -eq 120) { throw 'Image picker did not close' }
    [KernUi]::Send($window,0,0)
    $dlg = Open-LinkEditor
    if ([KernUi]::IsWindowVisible([KernUi]::GetDlgItem($dlg,2103))) { throw 'Can remove an absent link' }
    [KernUi]::Fill($dlg,2102,'https://example.org')
    Assert-AccessibleDocument 'uia-link-controls' '' -Controls link -ControlParent $dlg
    Close-LinkEditor $dlg 1
    Invoke-MenuItem 103
    Assert-Document '[Label](https://example.org)'
    Invoke-MenuItem 207
    # Straddle the old readback clamp and the default Windows input limit.
    # Compare ordinal UTF-16, including a surrogate pair at the old boundary.
    $supplementary = [char]::ConvertFromUtf32(0x1f3a8)
    $label = ('A' * 31999) + $supplementary + 'end'
    $target = 'https://example.org/' + ('x' * 33000) + $supplementary + 'final'
    $dlg = Open-LinkEditor
    foreach ($id in 2101,2102) {
        if ([KernUi]::Request([KernUi]::GetDlgItem($dlg,$id),0xd5,0,0) -lt $target.Length) {
            throw "Edit $id has a short input limit"
        }
    }
    [KernUi]::Fill($dlg,2101,$label)
    [KernUi]::Fill($dlg,2102,$target)
    Close-LinkEditor $dlg 1
    Invoke-MenuItem 103
    $expected = "[$label]($target)"
    if (![string]::Equals([IO.File]::ReadAllText($path), $expected, [StringComparison]::Ordinal)) {
        throw 'Link was truncated on save'
    }
    Invoke-MenuItem 207
    $dlg = Open-LinkEditor
    if (![string]::Equals([KernUi]::Read([KernUi]::GetDlgItem($dlg,2101)), $label, [StringComparison]::Ordinal) -or
        ![string]::Equals([KernUi]::Read([KernUi]::GetDlgItem($dlg,2102)), $target, [StringComparison]::Ordinal)) {
        throw 'Link was truncated on reopen'
    }
    Close-LinkEditor $dlg 1
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document '[Label](https://example.org)'
    Invoke-MenuItem 207
    $dlg = Open-LinkEditor
    if (![KernUi]::IsWindowVisible([KernUi]::GetDlgItem($dlg,2103))) { throw 'Missing remove action' }
    [KernUi]::Fill($dlg,2101,'Changed')
    Close-LinkEditor $dlg 1
    Invoke-MenuItem 103
    Assert-Document '[Changed](https://example.org)'
    Invoke-MenuItem 207
    $dlg = Open-LinkEditor
    [KernUi]::Fill($dlg,2102,'cancelled')
    Close-LinkEditor $dlg 2
    Invoke-MenuItem 103
    Assert-Document '[Changed](https://example.org)'
    Invoke-MenuItem 207
    Close-LinkEditor (Open-LinkEditor) 2103
    Invoke-MenuItem 103
    Assert-Document 'Changed'
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document '[Changed](https://example.org)'
    Invoke-MenuItem 207
    Enter-Text '![Alt](picture.png)'
    Invoke-MenuItem 207
    $dlg = Open-LinkEditor
    [KernUi]::Fill($dlg,2101,'An image')
    [KernUi]::Fill($dlg,2102,'Photos/My picture.png')
    Assert-AccessibleDocument 'uia-image-controls' '' -Controls image -ControlParent $dlg
    Close-LinkEditor $dlg 1
    Invoke-MenuItem 103
    Assert-Document '![An image](<Photos/My picture.png>)'
    Invoke-MenuItem 207
    foreach ($prefix in '', '!') {
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        Enter-Text '[Photo]: old.png'
        [KernUi]::Send($window,0x100,13)
        [KernUi]::Send($window,0x100,13)
        Enter-Text ($prefix + '[Photo][]')
        Invoke-MenuItem 501
        [KernUi]::Send($window,0x100,0x24)
        $dlg = Open-LinkEditor
        if ([KernUi]::Read([KernUi]::GetDlgItem($dlg,2102)) -cne 'old.png') {
            throw 'Missing address for collapsed reference'
        }
        [KernUi]::Fill($dlg,2102,'new.png')
        Close-LinkEditor $dlg 1
        Invoke-MenuItem 103
        $head = '[Photo]: old.png' + $nl + $nl + $prefix
        Assert-Document ($head + '[Photo](new.png)')
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document ($head + '[Photo][]')
        Invoke-MenuItem 207
    }
    Write-Host 'Link and image edits verified'
}
$path = Join-Path $artifacts 'sample.md'
$sample = @'
# Field notes

A **bold idea**, an *aside*, ~~old text~~ and `inline code`.

- [x] Check the first draft
- [ ] Review the changes

## Relationships

```mermaid
flowchart LR
    A[Read] --> B[Edit]
    B --> C[Save]
```

A short formula $x^2 + y^2$ and a [link](https://example.com).

## [ ] Checklist

| Item | Owner | Status |
| --- | --- | --- |
| Notes | Alex | Done |
| Review changes | Sam | Open |

```rust
fn main() {
    println!("Hello, Kern!");
}
```

> A local document, ready to share.
'@
[IO.File]::WriteAllText($path,$sample)
$info = New-Object Diagnostics.ProcessStartInfo
$info.FileName = (Resolve-Path -LiteralPath $Executable).ProviderPath
$info.UseShellExecute = $false
$info.WorkingDirectory = $artifacts
$info.Arguments = 'sample.md'
$info.EnvironmentVariables['KERN_RENDER_LOG'] = Join-Path $artifacts 'appearance.log'
$info.EnvironmentVariables['APPDATA'] = $artifacts
# Isolate the CLI tests even if the calling environment has a real renderer.
foreach ($key in @($info.EnvironmentVariables.Keys)) {
    if ($key -like 'KERN_OFFICIAL_MERMAID_*') { $info.EnvironmentVariables.Remove($key) }
}
$diagramCache = Join-Path $artifacts 'diagram cache'
$info.EnvironmentVariables['KERN_OFFICIAL_MERMAID_CACHE_DIR'] = $diagramCache
$info.EnvironmentVariables['KERN_PANIC_LOG'] = Join-Path $artifacts 'panic.log'
$info.EnvironmentVariables['KERN_LATENCY_LOG'] = Join-Path $artifacts 'sample-latency.csv'
$app = [Diagnostics.Process]::Start($info)
try {
    for ($i = 0; $i -lt 150; $i++) {
        $app.Refresh()
        if ($app.HasExited) { throw "Early exit $($app.ExitCode)" }
        if ($app.MainWindowTitle -eq 'sample.md - Kern') { break }
        Start-Sleep -Milliseconds 100
    }
    if ($app.MainWindowTitle -ne 'sample.md - Kern') { throw "Unexpected title $($app.MainWindowTitle)" }
    $window = $app.MainWindowHandle
    if ([KernUi]::GetMenuItemCount([KernUi]::GetMenu($window)) -ne 7) { throw 'Missing native menus' }
    if ($CheckPreferences) { Test-About; Test-Theme }
    if ($CheckExport -or $CheckFiles) { Test-MarkdownExport }
    # The pixel tests look for the blue of the original Windows light theme.
    Invoke-MenuItem 830
    Save-Frame 'document'
    if ($CheckCaret) { Test-EditorCaret }
    if ($CheckPreferences) {
        $prefsPath = Join-Path $artifacts 'Kern\config.json'
        # Partial wheel deltas add up to one step, plus the View command.
        Invoke-MenuItem 503
        foreach ($delta in @(40,40,40)) {
            [KernUi]::Send($window,0x20a,(($delta -shl 16) -bor 8))
        }
        for ($attempt=0; $attempt -lt 60; $attempt++) {
            Start-Sleep -Milliseconds 100
            if (Test-Path -LiteralPath $prefsPath) {
                $prefs = Read-TestPreferences
                if ($prefs.font_size -eq 18) { break }
            }
        }
        if ($attempt -eq 60) { throw 'Zoom preference did not reach 18' }
        Save-Frame 'zoom'
        Invoke-MenuItem 504
        Invoke-MenuItem 505
        $settings = Open-Settings
        Test-EditorPreferences $settings
        [KernUi]::Face($settings,'Georgia')
        Save-Frame 'settings' $settings
        [KernUi]::Send($settings,0x111,1)
        $prefs = Read-TestPreferences
        if ($prefs.font_family -ne 'Georgia' -or $prefs.font_size -ne 16) { throw 'Font update failed' }
        Save-Frame 'serif'
        if (![KernUi]::PostMessageW($window,0x111,[IntPtr]506,[IntPtr]::Zero)) { throw 'Font menu failed' }
        for ($attempt=0; $attempt -lt 100; $attempt++) {
            Start-Sleep -Milliseconds 100
            $popup = [KernUi]::GetLastActivePopup($window)
            if ($popup -ne $window -and [KernUi]::GetDlgItem($popup,2) -ne [IntPtr]::Zero) { break }
        }
        if ($attempt -eq 100) { throw 'No font dialog' }
        [KernUi]::Send($popup,0x111,2)
        $settings = Open-Settings
        [KernUi]::Face($settings,'Segoe UI')
        [KernUi]::Send($settings,0x111,2)
        $prefs = Read-TestPreferences
        if ($prefs.font_family -ne 'Segoe UI') { throw 'Font not restored' }
        Assert-Document $sample
    }
    if ($CheckProduct) {
        Invoke-MenuItem 502
        Save-Frame 'hybrid'
        $prefs = Read-TestPreferences
        if (!$prefs.reveal_syntax) { throw 'Hybrid mode not saved' }
        Invoke-MenuItem 502
        $prefs = Read-TestPreferences
        if ($prefs.reveal_syntax) { throw 'Rendered mode not restored' }
        # A keystroke at the first visible position belongs in the title.
        Enter-Text 'X'
        Invoke-MenuItem 103
        Assert-Document ($sample.Replace('# Field','# XField'))
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document $sample
    }
    Assert-AccessibleDocument 'uia-open' $sample
    if ($CheckPickers) {
        if (!$UiaProbe) { throw 'CheckPickers needs the native UIA client (-UiaProbe)' }
        for ($round=1; $round -le $PickerRounds; ++$round) {
            $suffix = if ($round -eq 1) { '' } else { "-$round" }
            Invoke-MenuItem 403
            if ($round -eq 1) { Save-Frame 'commands' }
            $elapsed=[Diagnostics.Stopwatch]::StartNew()
            Assert-AccessibleDocument "uia-pickers$suffix" $sample -Pickers
            $headings=$elapsed.ElapsedMilliseconds
            Invoke-MenuItem 403
            $elapsed.Restart()
            Assert-AccessibleDocument "uia-recent$suffix" $sample -Recent
            Write-Host "UI Automation commands, recent files and headings verified ($round, $headings ms, $($elapsed.ElapsedMilliseconds) ms)"
        }
    }
    if ($CheckProduct -and $UiaProbe) {
        $mixed = [IO.File]::ReadAllText((Join-Path $root 'crates\kern-shell\tests\common\directions.md'))
        Assert-AccessibleDocument 'uia-bidi' $mixed -Directions
        Save-Frame 'directions'
        [KernUi]::Send($window,0x100,0x25)
        Assert-AccessibleDocument 'uia-left' $mixed '' 1
        [KernUi]::Send($window,0x100,0x27)
        Assert-AccessibleDocument 'uia-right' $mixed
        Invoke-MenuItem 201
        Assert-AccessibleDocument 'uia-bidi-restored' $sample
        $chosen = [string][char]0xD55C + [char]::ConvertFromUtf32(0x1F642)
        $replacement = "**Kern** $chosen`n`n" + ("row`n`n" * 1300) + "outside`n`n" + ("tail`n`n" * 80) + 'end'
        if ($sample.Contains("`r`n")) { $replacement = $replacement.Replace("`n","`r`n") }
        Assert-AccessibleDocument 'uia-change' $replacement $chosen 9 -Exercise
        $app.Refresh()
        if (!$app.MainWindowTitle.StartsWith('*')) { throw 'UIA edit did not mark the document dirty' }
        Assert-Document $sample
        Invoke-MenuItem 201
        Assert-AccessibleDocument 'uia-undo' $sample
        Invoke-MenuItem 202
        Invoke-MenuItem 103
        Assert-Document $replacement
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document $sample
        if ($CheckFiles) {
            Invoke-MenuItem 107
            Assert-AccessibleDocument 'uia-autosave' $replacement $chosen 9 -Exercise
            Wait-Autosave $replacement
            Invoke-MenuItem 201
            Wait-Autosave $sample
            Invoke-MenuItem 107
        }
    }
    if ($CheckFiles) {
        # Auto reload only a clean document. Probe the live buffer, then
        # check an idle save and conflict refusal without touching user files.
        $updated = 'Changed on disk'
        [IO.File]::WriteAllText($path,$updated)
        Start-Sleep -Milliseconds 4250
        Assert-AccessibleDocument 'uia-reload' $updated
        Invoke-MenuItem 107
        Invoke-MenuItem 207
        Enter-Text 'Autosave checkpoint'
        Wait-Autosave 'Autosave checkpoint'
        Invoke-MenuItem 207
        Enter-Text 'keep mine'
        [IO.File]::WriteAllText($path,'The other editor wrote this')
        Start-Sleep -Milliseconds 4250
        Assert-Document 'The other editor wrote this'
        Assert-AccessibleDocument 'uia-conflict' 'keep mine' '' 9
        Save-Frame 'conflict'
        Invoke-MenuItem 107
        Invoke-MenuItem 201
        $app.Refresh()
        if ($app.MainWindowTitle.StartsWith('*')) {
            # Replacing a selection starts a separate undo group.
            Invoke-MenuItem 201
        }
        [IO.File]::WriteAllText($path,$sample)
        Invoke-MenuItem 106
        Assert-AccessibleDocument 'uia-manual-reload' $sample
        $prefs = Read-TestPreferences
        if ($prefs.autosave) { throw 'Autosave preference failed to persist' }
    }
    $nl = if ($sample.Contains("`r")) { "`r`n" } else { "`n" }
    Invoke-MenuItem 501
    $app.Refresh()
    if ($app.MainWindowTitle -ne 'sample.md [Source] - Kern') { throw 'Source view did not open cleanly' }
    Save-Frame 'source'
    [KernUi]::Send($window,0x100,13)
    Invoke-MenuItem 103
    Assert-Document ($nl + $sample)
    Invoke-MenuItem 501
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document $sample
    $app.Refresh()
    if ($app.MainWindowTitle -ne 'sample.md - Kern') { throw 'Rendered view did not recover after undo' }
    Invoke-CheckedTask
    Invoke-MenuItem 103
    Assert-Document ($sample.Replace('[x]','[ ]'))
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document $sample
    $prefs = Read-TestPreferences
    if ($prefs.recent_files[0] -ne $path) { throw 'Recent file did not preserve the launch directory' }
    # Use the native EDIT selection and character messages. Middle-of-query
    # edits and the Tab hand-off must not mutate the document behind the bar.
    Invoke-MenuItem 208
    $editor = [KernUi]::ActiveEditor($window)
    if ($editor -eq [IntPtr]::Zero) { throw 'Missing native document' }
    $query = [KernUi]::GetDlgItem($editor,1001)
    if ($query -eq [IntPtr]::Zero) { throw 'Missing native Find field' }
    foreach ($c in 'fXrst'.ToCharArray()) { [KernUi]::Send($query,0x102,[int]$c) }
    [KernUi]::SendAt($query,0xB1,1,2)
    [KernUi]::Send($query,0x102,[int][char]'i')
    [KernUi]::Send($query,0x100,9)
    $replacement = [KernUi]::GetDlgItem($editor,1002)
    if ($replacement -eq [IntPtr]::Zero) { throw 'Missing native Replace field' }
    foreach ($c in 'next'.ToCharArray()) { [KernUi]::Send($replacement,0x102,[int]$c) }
    Save-Frame 'find'
    $rect = New-Object KernUi+Rect
    if (![KernUi]::GetWindowRect($window,[ref]$rect)) { throw 'Window lost' }
    $height = $rect.bottom - $rect.top
    $width = $rect.right - $rect.left
    if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,460,$height,22)) { throw 'Resize failed' }
    Save-Frame 'find-narrow'
    if ($CheckProduct) { Assert-AccessibleDocument 'uia-find-fields' '' -Controls find -ControlParent $editor }
    # At higher scale factors the sample diagram may be below the fold.
    if ($CheckGeometry -and [KernUi]::GetDpiForWindow($window) -eq 96 -and $height -ge 680) {
        Assert-FlowchartLabels 'find-narrow'
    }
    if (![KernUi]::IsWindowVisible($query) -or ![KernUi]::IsWindowVisible($replacement)) {
        throw 'Resize hid the Find fields'
    }
    if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,$width,$height,22)) { throw 'Restore failed' }
    # Transfer focus back to the document before pressing Replace. Focus
    # changes during the native button press must let the click complete.
    $documentPoint = (155 -shl 16) -bor 105
    [KernUi]::SendAt($editor,0x201,1,$documentPoint)
    [KernUi]::SendAt($editor,0x202,0,$documentPoint)
    # BM_CLICK on the native Replace and Close buttons.
    foreach ($id in 1006,1005) {
        $button = [KernUi]::GetDlgItem($editor,$id)
        if ($button -eq [IntPtr]::Zero) { throw "Missing search button $id" }
        [KernUi]::Send($button,0xF5,0)
    }
    if ([KernUi]::GetDlgItem($editor,1001) -ne [IntPtr]::Zero) {
        throw 'Close click lost after focus moved from the editor'
    }
    Invoke-MenuItem 103
    Assert-Document ($sample.Replace('first draft','next draft'))
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document $sample
    if ($CheckProduct) {
        # Send F3 through the real message pump without injecting any
        # keystrokes into other applications. Verify the selection via UIA.
        if (![KernUi]::PostMessageW($editor,0x100,[IntPtr]0x72,[IntPtr]1)) { throw 'F3 failed' }
        for ($i=0; $i -lt 150; ++$i) {
            $query = [KernUi]::GetDlgItem($editor,1001)
            if ($query -ne [IntPtr]::Zero -and [KernUi]::IsWindowVisible($query) -and [KernUi]::Read($query) -eq 'first') { break }
            Start-Sleep -Milliseconds 20
        }
        if ($i -eq 150) { throw 'Find did not reopen with its last query' }
        $at = $sample.Replace("`r",'').IndexOf('first')
        Assert-AccessibleDocument 'uia-f3' $sample 'first' $at
        foreach ($command in 211,212,213,210) { Invoke-MenuItem $command }
        Assert-AccessibleDocument 'uia-find-selection' $sample 'first' $at
        [KernUi]::SendAt($query,0xB1,0,-1)
        foreach ($c in 'the'.ToCharArray()) { [KernUi]::Send($query,0x102,[int]$c) }
        if (![KernUi]::PostMessageW($query,0x100,[IntPtr]0x72,[IntPtr]1)) { throw 'F3 in Find field failed' }
        Start-Sleep -Milliseconds 100
        Assert-AccessibleDocument 'uia-find-focus' $sample 'the' ($sample.Replace("`r",'').IndexOf('the first'))
        [KernUi]::Send($query,0x100,27)
    }
    foreach ($screen in [Windows.Forms.Screen]::AllScreens) {
        $area = $screen.WorkingArea
        if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,$area.Left+20,$area.Top+20,900,700,20)) { throw 'Move failed' }
        Start-Sleep -Milliseconds 250
        Write-Host "Monitor $($screen.DeviceName) DPI $([KernUi]::GetDpiForWindow($window))"
    }
    Invoke-MenuItem 402
    Save-Frame 'outline'
    [KernUi]::Send($window,0x100,27)
    Invoke-MenuItem 207
    if ($CheckSpelling) { Test-SpellingPopup }
    $text = [string][char]0xD55C + [char]0xAE00 + [char]::ConvertFromUtf32(0x1F642)
    if ($CheckProduct) {
        # Give Windows enough idle time to mark the spelling mistake.
        # Underlining must never change what the editor saves.
        $withTypo = 'Please check this speling. ' + $text
        Enter-Text $withTypo
        Save-Frame 'spelling' $window 750
        Invoke-MenuItem 103
        Assert-Document $withTypo
        Invoke-MenuItem 207
        # True inline editing, deleting a combined glyph, and one undo.
        Enter-Text 'a'
        Enter-Text ([char]::ConvertFromUtf32(0x1F469) + [char]0x200D + [char]::ConvertFromUtf32(0x1F4BB))
        [KernUi]::Send($window,0x100,8)
        Invoke-MenuItem 103
        Assert-Document 'a'
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document ('a' + [char]::ConvertFromUtf32(0x1F469) + [char]0x200D + [char]::ConvertFromUtf32(0x1F4BB))
        Invoke-MenuItem 207
        [KernUi]::Send($window,0x100,8)
        Invoke-MenuItem 301
        Enter-Text 'two words'
        Invoke-MenuItem 301
        Enter-Text ' plain'
        Invoke-MenuItem 103
        Assert-Document '**two words** plain'
        Test-CodeHeaders
        # Apply one style across a heading, task, link and both table cells.
        # Enter the literal Markdown in Source so Enter cannot continue a list.
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        $lines = @('# Header', '', ('> - [ ] ' + $text), '', '[Link](url)', '', '| a | b |', '|---|---|', '| c | d |')
        for ($i=0; $i -lt $lines.Length; ++$i) {
            if ($i) { [KernUi]::Send($window,0x100,13) }
            Enter-Text $lines[$i]
        }
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        Invoke-MenuItem 301
        Invoke-MenuItem 103
        $bold = @('# **Header**', '', ("> - [ ] **$text**"), '', '[**Link**](url)', '', '| **a** | **b** |', '|---|---|', '| **c** | **d** |') -join $nl
        Assert-Document $bold
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document ($lines -join $nl)
        Invoke-MenuItem 202
        Invoke-MenuItem 103
        Assert-Document $bold
        Invoke-MenuItem 301
        Invoke-MenuItem 103
        Assert-Document ($lines -join $nl)
        Invoke-MenuItem 207
        # Find just the punctuation. An impossible emphasis operation must
        # preserve that selection and the saved text and briefly explain why.
        Enter-Text 'a?b'
        Invoke-MenuItem 103
        Invoke-MenuItem 208
        $query = [KernUi]::GetDlgItem($editor,1001)
        [KernUi]::SendAt($query,0xB1,0,-1)
        [KernUi]::Send($query,0x102,[int][char]'?')
        [KernUi]::Send($query,0x100,27)
        Assert-AccessibleDocument 'format-before' 'a?b' '?' 1
        Invoke-MenuItem 301
        Save-Frame 'format-notice'
        Assert-AccessibleDocument 'format-after' 'a?b' '?' 1
        Invoke-MenuItem 103
        Assert-Document 'a?b'
        Invoke-MenuItem 207
        # Exercise the actual keystroke route. Start a second numbered item,
        # switch to a task, nest it under a two-digit parent and outdent it.
        Enter-Text '10. parent'
        [KernUi]::Send($window,0x100,13)
        Enter-Text '- [x] child'
        [KernUi]::Send($window,0x100,9)
        $nested = '10. parent' + $nl + '    - [x] child'
        Invoke-MenuItem 103
        Assert-Document $nested
        Assert-AccessibleDocument 'list-nested' $nested '' ($nested.Replace("`r",'').Length)
        Save-Frame 'list-nested'
        [KernUi]::Send($window,0x100,36) # Home
        Enter-Text ' '
        [KernUi]::Send($window,0x100,8)
        Invoke-MenuItem 103
        Assert-Document ('10. parent' + $nl + '- [ ] child')
        [KernUi]::Send($window,0x100,8)
        Invoke-MenuItem 103
        Assert-Document ('10. parent' + $nl + 'child')
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document ('10. parent' + $nl + '- [ ] child')
        Invoke-MenuItem 207
        Enter-Text '  - test'
        Invoke-MenuItem 103
        [KernUi]::Send($window,0x100,9)
        Save-Frame 'list-notice'
        Assert-AccessibleDocument 'list-notice' '  - test' '' 8
        Invoke-MenuItem 103
        Assert-Document '  - test'
        Invoke-MenuItem 207
        Enter-Text '10. parent'
        [KernUi]::Send($window,0x100,13)
        [KernUi]::Send($window,0x100,9)
        Invoke-MenuItem 103
        Assert-Document ('10. parent' + $nl + '    1. ')
        Enter-Text 'child'
        [KernUi]::Send($window,0x100,13)
        Enter-Text 'next'
        Invoke-MenuItem 103
        Assert-Document ('10. parent' + $nl + '    1. child' + $nl + '    2. next')
        Invoke-MenuItem 207
        Enter-Text '- parent'
        [KernUi]::Send($window,0x100,13)
        [KernUi]::Send($window,0x100,9)
        Invoke-MenuItem 103
        Assert-Document ('- parent' + $nl + '  - ')
        Save-Frame 'empty-child'
        Enter-Text 'child'
        Invoke-MenuItem 103
        Assert-Document ('- parent' + $nl + '  - child')
        Invoke-MenuItem 207
    }
    if ($CheckRich) {
        # Save real paragraph markers and forced lines inside a single
        # table row. The hidden-window test drives Shift+Enter itself.
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        $breaks = @('# Field notes', '', 'First line\', 'Second line  ', 'Third line', '',
            '| Route | Time | Notes |', '| --- | ---: | :---: |',
            '| North<br>South | 18<br>24 | Same row |',
            '| East<br><br>West | 32 | `code<br>text` |')
        for ($n = 0; $n -lt $breaks.Length; $n++) {
            if ($n -gt 0) { [KernUi]::Send($window,0x100,13) }
            Enter-Text $breaks[$n]
        }
        Invoke-MenuItem 501
        Invoke-MenuItem 103
        Assert-Document ($breaks -join $nl)
        Save-Frame 'line-breaks'
        # Type a complete table in source view. Tab through the fitted last
        # cell to create a row, edit the blank first cell and undo both.
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        $table = '| A | B |' + $nl + '| --- | --- |' + $nl + '| one | two |'
        foreach ($row in $table.Split([char]10)) {
            if ($row.StartsWith('| ---') -or $row.StartsWith('| one')) { [KernUi]::Send($window,0x100,13) }
            Enter-Text ($row.TrimEnd([char]13))
        }
        Invoke-MenuItem 501
        [KernUi]::Send($window,0x100,9)
        Enter-Text 'three'
        Invoke-MenuItem 103
        Assert-Document ($table + $nl + '| three |  |')
        Save-Frame 'grid'
        Invoke-MenuItem 201
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document $table
        # Check that each narrow column wraps independently, that a second
        # column keeps its aligned start and that Tab still adds a full row.
        Invoke-MenuItem 501
        Invoke-MenuItem 207
        $rows = @('| Topic | Description | Total |','| --- | --- | ---: |',
            '| Kern | A native editor with **wrapped cells**, [a link](https://example.org) and `one|two` in code. | 1200 |',
            '| A longer label | One phrase that continues to a second line. | 5 |')
        $wrapped = $rows -join $nl
        for ($n=0; $n -lt $rows.Length; $n++) {
            if ($n -ne 0) { [KernUi]::Send($window,0x100,13) }
            Enter-Text $rows[$n]
        }
        Invoke-MenuItem 501
        if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,580,$height,22)) { throw 'Table resize failed' }
        Save-Frame 'wrapped-table'
        [KernUi]::Send($window,0x100,9)
        Enter-Text 'New'
        [KernUi]::Send($window,0x100,9)
        $edited = $wrapped + $nl + '| New |  |  |'
        Invoke-MenuItem 103
        Assert-Document $edited
        Assert-AccessibleDocument 'wrapped-table-edit' $edited '' ($edited.Replace("`r",'').Length - 5)
        Test-TableScroll $edited
        if (![KernUi]::SetWindowPos($window,[IntPtr]::Zero,0,0,$width,$height,22)) { throw 'Table restore failed' }
        Invoke-MenuItem 207
    }
    if ($CheckLinks) { Test-Links }
    Enter-Text '- [x] first'
    [KernUi]::Send($window,0x100,13)
    Enter-Text 'second'
    Invoke-MenuItem 103
    Assert-Document ("- [x] first" + $nl + "- [ ] second")
    Invoke-MenuItem 207
    Enter-Text '## [x] Finished'
    [KernUi]::Send($window,0x100,13)
    Enter-Text '[] one'
    [KernUi]::Send($window,0x100,13)
    Enter-Text 'two'
    Save-Frame 'tasks'
    if ($UiaProbe) {
        Assert-AccessibleDocument 'uia-tasks' '' -Controls tasks -ControlParent ([KernUi]::ActiveEditor($window))
        Invoke-MenuItem 103
        Assert-Document ("## [x] Finished" + $nl + $nl + "[x] one" + $nl + "[] two")
        Invoke-MenuItem 201
        Invoke-MenuItem 103
        Assert-Document ("## [x] Finished" + $nl + $nl + "[] one" + $nl + "[] two")
    }
    Invoke-CheckedTask 'tasks'
    Invoke-MenuItem 103
    Assert-Document ("## [ ] Finished" + $nl + $nl + "[] one" + $nl + "[] two")
    Invoke-MenuItem 207
    Enter-Text $text
    Invoke-MenuItem 207
    Invoke-MenuItem 301
    Invoke-MenuItem 103
    Assert-Document "**$text**"
    Assert-AccessibleDocument 'uia-formatted' "**$text**" $text 2
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    Assert-Document $text
    Invoke-MenuItem 202
    [IO.File]::WriteAllText($path,'external')
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]103,[IntPtr]::Zero)) { throw 'Save message failed' }
    for ($i = 0; $i -lt 80; $i++) {
        $popup = [KernUi]::GetLastActivePopup($window)
        if ($popup -ne $window -and [KernUi]::GetDlgItem($popup,7) -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 100
    }
    if ($i -eq 80) { throw 'Missing save conflict prompt' }
    [KernUi]::Send($popup,0x111,7)
    Assert-Document 'external'
    $app.Refresh()
    if (!$app.MainWindowTitle.StartsWith('*')) { throw 'Declined overwrite lost dirty state' }
    [IO.File]::WriteAllText($path,$text)
    Invoke-MenuItem 103
    Assert-Document "**$text**"
    if (!$app.CloseMainWindow() -or !$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Unclean exit' }
    if (Test-Path (Join-Path $artifacts 'panic.log')) { throw 'Panic recorded' }
} catch {
    if ($app.HasExited) {
        Write-Warning "Kern exited during the test with status $($app.ExitCode)"
    } else {
        $app.Refresh()
        Write-Warning "Kern responding after failure = $($app.Responding)"
    }
    throw
} finally {
    if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
    $app.Dispose()
}



function Test-SessionQuery([IntPtr]$frame, [bool]$ready) {
    # Send only to the test frame. No system shutdown or sign-out is requested.
    $before = [KernUi]::ActiveEditor($frame)
    foreach ($flag in 0,1,[int]::MinValue) {
        $allowed = [KernUi]::Request($frame,0x11,0,$flag) # WM_QUERYENDSESSION
        if ([bool]$allowed -ne $ready) { throw "Unexpected end session decision ($flag)" }
        if ($allowed) { [KernUi]::SendAt($frame,0x16,0,$flag) } # WM_ENDSESSION, canceled
        if ($before -ne [KernUi]::ActiveEditor($frame)) { throw 'Shutdown query switched tabs' }
    }
}

function Assert-WindowTitle([string]$expected) {
    for ($n=0; $n -lt 80; ++$n) {
        $title = [KernUi]::Read($window)
        if ($title -ceq "$expected - Kern") { return }
        Start-Sleep -Milliseconds 50
    }
    throw "Wrong document, expected $expected, got $title"
}
function Confirm-Unsaved([int]$button) {
    for ($n=0; $n -lt 100; ++$n) {
        $popup = [KernUi]::GetLastActivePopup($window)
        if ($popup -ne $window -and [KernUi]::IsWindowVisible($popup) -and
            [KernUi]::GetDlgItem($popup,7) -ne [IntPtr]::Zero -and
            [KernUi]::GetDlgItem($popup,2) -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 50
    }
    if ($n -eq 100) { throw 'Window closed without an expected prompt' }
    [KernUi]::Send($popup,0x111,$button)
}
function Wait-OtherWindow {
    for ($n=0; $n -lt 80; ++$n) {
        $other = [KernUi]::OtherFrame($window,$app.Id)
        if ($other -ne [IntPtr]::Zero) { return $other }
        Start-Sleep -Milliseconds 50
    }
    throw 'New window did not appear'
}
function Close-OtherWindow([IntPtr]$other) {
    if (![KernUi]::PostMessageW($other,0x10,[IntPtr]::Zero,[IntPtr]::Zero)) { throw 'Close failed' }
    for ($n=0; $n -lt 100; ++$n) {
        if (![KernUi]::IsWindowVisible($other)) { break }
        Start-Sleep -Milliseconds 50
    }
    if ($n -eq 100 -or $app.HasExited) { throw 'Closing the other window lost the session' }
}
function Test-ProviderClose([IntPtr]$editor, [scriptblock]$close) {
    if (!$UiaProbe) { & $close; return }
    # Keep an actual cross-process range alive while the owner is destroyed.
    $watch = New-Object Diagnostics.ProcessStartInfo
    $watch.FileName = (Resolve-Path -LiteralPath $UiaProbe).ProviderPath
    $watch.Arguments = [string]$editor.ToInt64() + ' --watch-close'
    $watch.UseShellExecute = $false
    $watch.CreateNoWindow = $true
    $watch.RedirectStandardInput = $true
    $watch.RedirectStandardOutput = $true
    $client = [Diagnostics.Process]::Start($watch)
    try {
        $ready = $client.StandardOutput.ReadLineAsync()
        if (!$ready.Wait(15000) -or $ready.Result -cne 'Watching=OK') { throw 'Could not retain a live editor range' }
        & $close
        $client.StandardInput.WriteLine('closed')
        if (!$client.WaitForExit(15000) -or $client.ExitCode -ne 0 -or
            $client.StandardOutput.ReadToEnd().Trim() -cne 'Disconnected=OK') {
            throw 'Closed document retained a live provider'
        }
        Assert-WindowTitle 'first.md'
        Assert-AccessibleDocument 'uia-after-close' 'Edited one' '' 10
    } finally {
        if (!$client.HasExited) { $client.Kill(); $client.WaitForExit() }
        $client.Dispose()
    }
}
function Invoke-QuickOpen([string]$name) {
    if (![KernUi]::PostMessageW($window,0x111,[IntPtr]401,[IntPtr]::Zero)) { throw 'Quick Open failed' }
    for ($i=0; $i -lt 200; ++$i) {
        $picker = [KernUi]::GetLastActivePopup($window)
        if ($picker -ne $window -and [KernUi]::IsWindowVisible($picker) -and
            [KernUi]::Read($picker) -eq 'Quick Open') {
            if (!$name) {
                [KernUi]::Send($picker,0x111,2)
                break
            }
            if ([KernUi]::PickFile($picker,$name)) { break }
        }
        Start-Sleep -Milliseconds 50
    }
    if ($i -eq 200) { throw 'Quick Open did not show a native file chooser' }
    for ($i=0; $i -lt 200; ++$i) {
        if (![KernUi]::IsWindowVisible($picker)) { return }
        Start-Sleep -Milliseconds 50
    }
    throw "Quick Open did not resolve the relative filename '$name' in the active document folder"
}

function Test-Tabs {
    $first = Join-Path $artifacts 'first.md'
    $folder = Join-Path $artifacts 'Open here'
    [void][IO.Directory]::CreateDirectory($folder)
    $second = Join-Path $folder 'second.md'
    [IO.File]::WriteAllText((Join-Path $folder 'neighbor.md'),'Beside the second tab')
    [IO.File]::WriteAllText($first,'First draft')
    [IO.File]::WriteAllText($second,'Second draft')
    # Selecting the first file again must not create another document.
    $info.Arguments = 'first.md "Open here\second.md" first.md'
    $app = [Diagnostics.Process]::Start($info)
    try {
        for ($i=0; $i -lt 150; ++$i) {
            $app.Refresh()
            if ($app.HasExited) { throw 'Window exited while opening documents' }
            $window = $app.MainWindowHandle
            if ($window -ne [IntPtr]::Zero -and $app.MainWindowTitle -eq 'first.md - Kern' -and
                [KernUi]::GetDlgItem($window,700) -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        if ($i -eq 150) { throw 'Missing startup tabs' }
        Assert-WindowTitle 'first.md'
        if (![KernUi]::PathCommands($window,$true)) { throw 'Saved document missing File commands' }
        $firstEditor = [KernUi]::ActiveEditor($window)
        if ($firstEditor -eq [IntPtr]::Zero) { throw 'Missing first editor' }
        Test-SessionQuery $window $true
        # Only bare filenames are supplied. Switching tabs must override
        # both the process working directory and the last dialog location.
        Invoke-MenuItem 612
        Assert-WindowTitle 'second.md'
        Invoke-QuickOpen 'neighbor.md'
        Assert-WindowTitle 'neighbor.md'
        Assert-AccessibleDocument 'uia-quick-open' 'Beside the second tab'
        Invoke-MenuItem 109
        Assert-WindowTitle 'second.md'
        Invoke-MenuItem 611
        Invoke-QuickOpen 'first.md'
        Assert-WindowTitle 'first.md'
        if ([KernUi]::ActiveEditor($window) -ne $firstEditor) { throw 'Quick Open duplicated a tab' }
        if ($CheckPreferences) {
            Invoke-MenuItem 833
            if (![KernUi]::CurrentTheme($window,833)) { throw 'Custom theme not restored on relaunch' }
            Invoke-MenuItem 601
            if (![KernUi]::CurrentTheme($window,833)) { throw 'Hidden page missed a theme change' }
            Invoke-MenuItem 830
            Invoke-MenuItem 602
            if (![KernUi]::CurrentTheme($window,830)) { throw 'Inactive page restored stale theme' }
            Invoke-MenuItem 833
            $settings = Open-Settings
            [KernUi]::Send([KernUi]::GetDlgItem($settings,2316),0xf5,0)
            [KernUi]::Send($settings,0x111,1)
            $prefs = Read-TestPreferences
            if ($prefs.custom_theme -or $prefs.theme -ne 'system' -or $prefs.font_size -ne 16 -or
                ![KernUi]::CurrentTheme($window,800)) { throw 'Clear custom theme lost state' }
        }
        Invoke-MenuItem 207
        Enter-Text 'Edited one'
        Assert-WindowTitle '*first.md'
        Invoke-QuickOpen ''
        Assert-WindowTitle '*first.md'
        Invoke-MenuItem 403
        Enter-Text 'Open recent file'
        [KernUi]::Send($window,0x100,13)
        Enter-Text 'second.md'
        Save-Frame 'recent-files'
        [KernUi]::Send($window,0x100,13)
        Assert-WindowTitle 'second.md'
        Invoke-MenuItem 611
        Assert-WindowTitle '*first.md'
        if ([KernUi]::ActiveEditor($window) -ne $firstEditor) { throw 'Recent files replaced the dirty tab' }
        Assert-AccessibleDocument 'uia-recent-return' 'Edited one' '' 10
        Invoke-MenuItem 601
        Assert-WindowTitle 'second.md'
        $secondEditor = [KernUi]::ActiveEditor($window)
        if ($secondEditor -eq [IntPtr]::Zero -or $secondEditor -eq $firstEditor) { throw 'Tab did not switch' }
        Test-SessionQuery $window $false # the unsaved first tab is hidden
        Invoke-MenuItem 207
        Enter-Text 'Edited two'
        Invoke-MenuItem 207
        Assert-WindowTitle '*second.md'
        Save-Frame 'tabs'
        Test-SessionQuery $window $false
        Assert-AccessibleDocument 'uia-tab' 'Edited two' 'Edited two'
        if (![KernUi]::PostMessageW($window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)) { throw 'Close failed' }
        Confirm-Unsaved 7
        Confirm-Unsaved 2
        Assert-WindowTitle '*second.md'
        if ([IO.File]::ReadAllText($first) -cne 'First draft' -or [IO.File]::ReadAllText($second) -cne 'Second draft') {
            throw 'Cancel modified an original file'
        }
        Invoke-MenuItem 602
        Assert-WindowTitle '*first.md'
        $returned = [KernUi]::ActiveEditor($window)
        if ($returned -ne $firstEditor) { throw "Closing lost a tab after Cancel ($firstEditor vs $secondEditor, now $returned)" }
        # Replacing a nonempty selection and the following typing group
        # are separate undo units. Replay both in the original editor.
        Invoke-MenuItem 201
        Invoke-MenuItem 201
        Assert-WindowTitle 'first.md'
        Invoke-MenuItem 202
        Invoke-MenuItem 202
        Invoke-MenuItem 103
        if ([IO.File]::ReadAllText($first) -cne 'Edited one') { throw 'Tab history lost' }
        Invoke-MenuItem 612
        Assert-WindowTitle '*second.md'
        Assert-AccessibleDocument 'uia-tab-returned' 'Edited two' 'Edited two'
        Invoke-MenuItem 603
        $other = Wait-OtherWindow
        Assert-WindowTitle 'first.md'
        if ([KernUi]::ActiveEditor($other) -ne $secondEditor) { throw 'Move recreated the editor' }
        Test-SessionQuery $window $true
        Test-SessionQuery $other $false
        # File > Exit must preflight all windows and leave the first one
        # open if a later document cancels.
        if (![KernUi]::PostMessageW($window,0x111,[IntPtr]199,[IntPtr]::Zero)) { throw 'Exit failed' }
        $firstWindow = $window
        $window = $other
        Confirm-Unsaved 2
        Assert-WindowTitle '*second.md'
        $window = $firstWindow
        Assert-WindowTitle 'first.md'
        [KernUi]::Send($other,0x111,103)
        if ([IO.File]::ReadAllText($second) -cne 'Edited two') { throw 'Detached tab lost edits' }
        Test-SessionQuery $other $true
        Write-Host 'Session queries preserved selection, detached tabs and unsaved edits'
        Test-ProviderClose $secondEditor { Close-OtherWindow $other }
        Invoke-MenuItem 101
        $other = Wait-OtherWindow
        if ([KernUi]::Read($other) -ne 'Untitled - Kern') { throw 'Missing New Window' }
        # A system key message with the Alt context bit, scoped to this window.
        [KernUi]::SendAt($other,0x104,0x73,0x203e0001)
        for ($i=0; $i -lt 100 -and [KernUi]::IsWindowVisible($other); ++$i) { Start-Sleep -Milliseconds 50 }
        if ($i -eq 100 -or $app.HasExited) { throw 'Alt+F4 failed to close the second window' }
        Assert-WindowTitle 'first.md'
        Invoke-MenuItem 108
        Assert-WindowTitle 'Untitled'
        if (![KernUi]::PathCommands($window,$false)) { throw 'Untitled document has File path commands' }
        Test-ProviderClose ([KernUi]::ActiveEditor($window)) { Invoke-MenuItem 109 }
        Assert-WindowTitle 'first.md'
        Invoke-MenuItem 108
        Invoke-MenuItem 604
        Assert-WindowTitle 'Untitled'
        if ([KernUi]::GetDlgItem($window,700) -ne [IntPtr]::Zero) { throw 'Unexpected extra tabs' }
        $normal = New-Object KernUi+Rect
        $screen = New-Object KernUi+Rect
        $restored = New-Object KernUi+Rect
        [void][KernUi]::GetWindowRect($window,[ref]$normal)
        Invoke-MenuItem 605
        [void][KernUi]::GetWindowRect($window,[ref]$screen)
        if ($normal.Equals($screen)) { throw 'Full screen did not change dimensions' }
        Invoke-MenuItem 605
        [void][KernUi]::GetWindowRect($window,[ref]$restored)
        if (!$normal.Equals($restored)) { throw 'Full screen lost window placement' }
        Invoke-MenuItem 607
        if (![KernUi]::IsZoomed($window)) { throw 'Window failed to maximize' }
        Invoke-MenuItem 607
        if ([KernUi]::IsZoomed($window)) { throw 'Window failed to restore' }
        Invoke-MenuItem 101
        $other = Wait-OtherWindow
        [KernUi]::Send($other,0x111,606)
        if (![KernUi]::IsIconic($other)) { throw 'Window failed to minimize' }
        Invoke-MenuItem 199
        if (!$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Tab exit failed' }
        if (Test-Path (Join-Path $artifacts 'panic.log')) { throw 'Panic in tab loop' }
        Write-Host 'Window and tab lifecycles verified'
    } finally {
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
        $app.Dispose()
    }
}
if ($CheckTabs) { Test-Tabs }

# Use the same on-screen range reported to accessibility clients. The
# messages target the editor directly without injecting desktop input.
function Test-DocumentLinks {
    if (!$UiaProbe) { return }
    $CheckGeometry = $true
    $folder = Join-Path $artifacts 'example.com'
    [void][IO.Directory]::CreateDirectory($folder)
    $path = Join-Path $artifacts 'index.md'
    $target = Join-Path $folder 'Team Notes.md'
    $doc = '[Open the guide](./example.com/Team%20Notes.md#teamnotes-plan)'
    $text = "Intro`n`n## Team_Notes - Plan`n`nOriginal"
    [IO.File]::WriteAllText($path,$doc)
    [IO.File]::WriteAllText($target,$text)
    $info.Arguments = 'index.md'
    $app = [Diagnostics.Process]::Start($info)
    try {
        for ($i=0; $i -lt 150; ++$i) {
            $app.Refresh()
            if ($app.HasExited) { throw 'Window exited during link load' }
            $window = $app.MainWindowHandle
            if ($window -ne [IntPtr]::Zero -and $app.MainWindowTitle -eq 'index.md - Kern') { break }
            Start-Sleep -Milliseconds 100
        }
        if ($i -eq 150) { throw 'Link source did not load' }
        $source = [KernUi]::ActiveEditor($window)
        function Follow-Document([string]$name) {
            Assert-WindowTitle 'index.md'
            if ([KernUi]::ActiveEditor($window) -ne $source) { throw 'Lost source tab' }
            Assert-AccessibleDocument $name $doc
            $output = [IO.File]::ReadAllText((Join-Path $artifacts "$name.txt"))
            if ($output -notmatch 'Geometry=OK [^\n]* First=\[([^\]]+)\]') { throw 'Missing geometry for link' }
            $rect = @($Matches[1].Split(',') | ForEach-Object { [double]::Parse($_,[Globalization.CultureInfo]::InvariantCulture) })
            $p = New-Object KernUi+Point
            $p.x = $rect[0] + $rect[2] * 0.5
            $p.y = $rect[1] + $rect[3] * 0.5
            if (![KernUi]::ScreenToClient($source,[ref]$p)) { throw 'Cannot locate rendered link' }
            $xy = ($p.y -shl 16) -bor $p.x
            [KernUi]::SendAt($source,0x201,9,$xy)
            [KernUi]::SendAt($source,0x202,8,$xy)
        }
        Follow-Document 'uia-link-source'
        Assert-WindowTitle 'Team Notes.md'
        $opened = [KernUi]::ActiveEditor($window)
        if ($opened -eq $source) { throw 'Document link replaced its source' }
        $tabs = [KernUi]::GetDlgItem($window,700)
        if ([KernUi]::Request($tabs,0x1304,0,0) -ne 2) { throw 'Missing linked tab' }
        Assert-AccessibleDocument 'uia-link-heading' $text '' ($text.IndexOf('Team'))
        # Move to the beginning and shift the target with one unsaved edit.
        Invoke-MenuItem 207
        [KernUi]::Send($opened,0x100,0x25)
        Enter-Text 'X'
        Assert-WindowTitle '*Team Notes.md'
        Invoke-MenuItem 611
        Follow-Document 'uia-link-return'
        Assert-WindowTitle '*Team Notes.md'
        if ([KernUi]::ActiveEditor($window) -ne $opened -or
            [KernUi]::Request($tabs,0x1304,0,0) -ne 2) { throw 'Duplicated the linked document' }
        Assert-AccessibleDocument 'uia-link-live' ('X'+$text) '' (1+$text.IndexOf('Team'))
        if ([IO.File]::ReadAllText($target) -cne $text) { throw 'Navigation saved an edited target' }
        Invoke-MenuItem 201
        Assert-WindowTitle 'Team Notes.md'
        Invoke-MenuItem 109
        Assert-WindowTitle 'index.md'
        Assert-AccessibleDocument 'uia-link-original' $doc
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Link test exit failed' }
        Write-Host 'Local document navigation and unsaved heading verified'
    } finally {
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
        $app.Dispose()
    }
}
if ($CheckLinks) { Test-DocumentLinks }

function Test-Sidebar {
    $path = Join-Path $artifacts 'outline.md'
    $doc = "# Alpha`n`nFirst`n`n### **Beta**`n`n> ## Gamma`n`n`t## Code, absent from the outline`n"
    $beta = $doc.IndexOf('Beta')
    [IO.File]::WriteAllText($path,$doc)
    $info.Arguments = 'outline.md'
    $app = [Diagnostics.Process]::Start($info)
    try {
        for ($i=0; $i -lt 150; ++$i) {
            $app.Refresh()
            if ($app.HasExited) { throw 'Window exited during outline load' }
            $window = $app.MainWindowHandle
            if ($window -ne [IntPtr]::Zero -and $app.MainWindowTitle -eq 'outline.md - Kern') { break }
            Start-Sleep -Milliseconds 100
        }
        if ($i -eq 150) { throw 'Outline did not load' }
        Assert-WindowTitle 'outline.md'
        $editor = [KernUi]::ActiveEditor($window)
        $list = [KernUi]::GetDlgItem($window,701)
        if (![KernUi]::IsWindowVisible($list) -or [KernUi]::Request($list,0x1004,0,0) -ne 3) { throw 'Missing heading list' }
        Save-Frame 'outline'
        # F6 focuses the first row. Down and Enter must navigate through
        # the virtual control to the start of Beta, inside both markers.
        foreach ($target in @(@($editor,117),@($list,40),@($list,13))) {
            if (![KernUi]::PostMessageW($target[0],0x100,[IntPtr]$target[1],[IntPtr]::Zero)) { throw 'Outline key failed' }
        }
        Start-Sleep -Milliseconds 180
        Assert-AccessibleDocument 'uia-heading' $doc '' $beta -Heading 'Beta'
        if ($UiaProbe) {
            # Escape must cancel keyboard browsing. The virtual list moved
            # down, but the caret must still be on Beta.
            foreach ($target in @(@($editor,117),@($list,40),@($list,27))) {
                if (![KernUi]::PostMessageW($target[0],0x100,[IntPtr]$target[1],[IntPtr]::Zero)) { throw 'Outline cancel failed' }
            }
            Start-Sleep -Milliseconds 100
            Assert-AccessibleDocument 'uia-heading-cancel' $doc '' $beta -Heading 'Beta'

            Assert-AccessibleDocument 'uia-heading-choose' $doc '' ($doc.IndexOf('Gamma')) -Heading 'Gamma' -ChooseHeading 'Gamma'
            Assert-AccessibleDocument 'uia-heading-return' $doc '' $beta -Heading 'Beta' -ChooseHeading 'Beta'
            $added = "# Added`n`n$doc"
            Assert-AccessibleDocument 'uia-heading-shift' $added '' $added.Length -Heading 'Beta' -PrependHeading
            Invoke-MenuItem 201
            Assert-AccessibleDocument 'uia-heading-undo' $doc '' $beta -Heading 'Beta'
            Invoke-MenuItem 108
            Invoke-MenuItem 109
            Assert-AccessibleDocument 'uia-heading-tab' $doc '' $beta -Heading 'Beta'
            # Switching from an empty tab recreates the native control.
            $list = [KernUi]::GetDlgItem($window,701)
        }
        Enter-Text 'X'
        Invoke-MenuItem 103
        Assert-Document ($doc.Insert($beta,'X'))
        Invoke-MenuItem 501
        Assert-WindowTitle 'outline.md [Source]'
        if ([KernUi]::Request($list,0x1004,0,0) -ne 3) { throw 'Outline lost headings in source mode' }
        Invoke-MenuItem 207
        Enter-Text 'body'
        if ([KernUi]::GetDlgItem($window,701) -ne [IntPtr]::Zero) { throw 'Empty list still visible' }
        Invoke-MenuItem 207
        Enter-Text '## Back'
        $list = [KernUi]::GetDlgItem($window,701)
        if (![KernUi]::IsWindowVisible($list) -or [KernUi]::Request($list,0x1004,0,0) -ne 1) { throw 'Heading not rediscovered in source view' }
        Invoke-MenuItem 507
        $prefs = Read-TestPreferences
        if ($prefs.heading_outline -ne $false -or [KernUi]::IsWindowVisible($list)) { throw 'Sidebar preference not saved' }
        Invoke-MenuItem 507
        Invoke-MenuItem 501
        Invoke-MenuItem 103
        Assert-Document '## Back'
        Invoke-MenuItem 108
        if ([KernUi]::GetDlgItem($window,701) -ne [IntPtr]::Zero) { throw 'New tab inherited headings' }
        Invoke-MenuItem 109
        if (![KernUi]::IsWindowVisible([KernUi]::GetDlgItem($window,701))) { throw 'Heading list lost on tab switch' }
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw 'Outline exit failed' }
        Write-Host 'Heading sidebar verified'
    } finally {
        if (!$app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
        $app.Dispose()
    }
}
if ($CheckSidebar) { Test-Sidebar }

function New-RasterFixture {
    # Each raster is produced locally in the test directory. The sideways
    # JPEG has an EXIF orientation of 6, which must swap its dimensions.
    $bitmap = [Drawing.Bitmap]::new(64,32)
    $surface = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $surface.Clear([Drawing.Color]::FromArgb(236,35,14))
        foreach ($fmt in 'Png','Jpeg','Bmp','Gif','Tiff') {
            $file = Join-Path $artifacts "test.$fmt"
            $bitmap.Save($file,[Drawing.Imaging.ImageFormat]::$fmt)
            if ($fmt -eq 'Jpeg') {
                $jpeg = [IO.File]::ReadAllBytes($file)
                [byte[]]$app1 = @(255,225,0,34,69,120,105,102,0,0,73,73,42,0,8,0,0,0,1,0,18,1,3,0,1,0,0,0,6,0,0,0,0,0,0,0)
                [IO.File]::WriteAllBytes($file,[byte[]]($jpeg[0..1] + $app1 + $jpeg[2..($jpeg.Length-1)]))
            }
        }
    } finally { $surface.Dispose(); $bitmap.Dispose() }
    $content = @'
# Image checks

![PNG](test.Png)   ![JPEG](test.Jpeg)   ![BMP](test.Bmp)   ![GIF](test.Gif)   ![TIFF](test.Tiff)

> [!NOTE] Native by design
> The camera photo rotates upright. All five files stay local.

> [!TIP] Try a shortcut
> Use **Tab** to go to the next cell.

| Month | Drafts | Published |
| --- | ---: | ---: |
| January | 21 | 15 |
| February | 6 | 3 |

```swift
let message = "Hello, Kern!" // editable
print(message)
```
'@
    [IO.File]::WriteAllText((Join-Path $artifacts 'raster.md'),$content)
}
function Test-WebImages {
    # Only the private loopback server sees this URL. Do not enable the
    # setting on a real document or on a fixture containing external links.
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $plain = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $webApp=$null
    try {
        $listener.Start()
        $plain.Start()
        $name='web-local.md'
        $dest = "https://127.0.0.1:$($listener.LocalEndpoint.Port)/picture.png"
        $blocked = "http://127.0.0.1:$($plain.LocalEndpoint.Port)/blocked.png"
        $folder = Join-Path $artifacts 'previews'
        [void][IO.Directory]::CreateDirectory($folder)
        $path = Join-Path $folder $name
        $body = "# Web images`n`n![Test]($dest) ![Plain]($blocked)`n`n![Parent](../test.Png) ![Encoded](%2E%2E%2Ftest.Png)`n"
        [IO.File]::WriteAllText($path,$body)
        $hash = (Get-FileHash -LiteralPath $path).Hash
        $info.Arguments = "previews\$name"
        $webApp = [Diagnostics.Process]::Start($info)
        for ($i=0;$i -lt 120;++$i) {
            $webApp.Refresh()
            if ($webApp.HasExited) { throw 'Local web test exited early' }
            if ($webApp.MainWindowTitle -eq "$name - Kern") { break }
            Start-Sleep -Milliseconds 80
        }
        if ($i -eq 120) { throw 'Local web test failed to start' }
        $window = $webApp.MainWindowHandle
        function Has-WebPixels([string]$frame) {
            Save-Frame $frame
            $bitmap = [Drawing.Bitmap]::new((Join-Path $artifacts "$frame.png"))
            try {
                $count=0
                for ($y=65;$y -lt [Math]::Min(330,$bitmap.Height);$y+=4) {
                    for ($x=12;$x -lt $bitmap.Width;$x+=4) {
                        $c=$bitmap.GetPixel($x,$y)
                        if ($c.R -gt 215 -and $c.G -lt 65 -and $c.B -lt 55) { $count++ }
                    }
                }
                return ($count -gt 75)
            } finally { $bitmap.Dispose() }
        }
        if ((Has-WebPixels 'web-default') -or $listener.Pending() -or $plain.Pending()) {
            throw 'Unexpected request or parent-folder pixels before opt-in'
        }
        $dialog=Open-Settings
        [KernUi]::Choose($dialog,2201,2)
        $check=[KernUi]::GetDlgItem($dialog,2500)
        Save-Frame 'settings-attachments' $dialog
        [KernUi]::Send($check,0xf5,0)
        if (!(Read-TestPreferences).remote_images) { throw 'Web image opt-in lost' }
        for ($attempt=0;$attempt -lt 120 -and !$listener.Pending();++$attempt) { Start-Sleep -Milliseconds 50 }
        if (!$listener.Pending()) { throw 'Visible HTTPS image did not initiate a connection' }
        $client=$listener.AcceptTcpClient()
        try {
            # Read only the TLS record header. No private test certificate
            # or change to the machine's trust store is needed.
            $client.ReceiveTimeout=3500
            $stream=$client.GetStream()
            if ($stream.ReadByte() -ne 22 -or $stream.ReadByte() -ne 3) {
                throw 'Expected a TLS handshake for the HTTPS image'
            }
            if ((Has-WebPixels 'web-pending') -or $plain.Pending()) {
                throw 'Loaded a parent-folder image or attempted HTTP while opted in'
            }
            [KernUi]::Send($check,0xf5,0)
        } finally { $client.Dispose() }
        if ((Has-WebPixels 'web-off') -or (Read-TestPreferences).remote_images -or $plain.Pending()) {
            throw 'Unexpected preview or request after opt-out'
        }
        [KernUi]::Send($dialog,0x111,1)
        if (!$webApp.CloseMainWindow() -or !$webApp.WaitForExit(8000) -or $webApp.ExitCode -ne 0 -or
            (Get-FileHash -LiteralPath $path).Hash -ne $hash) { throw 'Web image test did not close cleanly' }
        Write-Host 'Image previews verified with opt-in TLS, blocked HTTP and parent-folder paths'
    } finally {
        $plain.Stop()
        $listener.Stop()
        if ($webApp) {
            if (!$webApp.HasExited) { $webApp.Kill(); [void]$webApp.WaitForExit(5000) }
            $webApp.Dispose()
        }
    }
}

function Test-RasterFrame {
    $bitmap = [Drawing.Bitmap]::new((Join-Path $artifacts 'raster.md-top.png'))
    try {
        # Search for a horizontal cross section of the five red rectangles.
        # Text colors cannot satisfy either minimum height or width.
        for ($y=55; $y -lt [Math]::Min(330,$bitmap.Height); $y+=4) {
            $lengths = @()
            $count = 0
            for ($x=8; $x -lt $bitmap.Width; $x+=2) {
                $pixel = $bitmap.GetPixel($x,$y)
                if ($pixel.R -gt 200 -and $pixel.B -lt 55 -and $pixel.G -lt 70) {
                    $count++
                } else {
                    if ($count -ge 10) { $lengths += $count }
                    $count = 0
                }
            }
            if ($lengths.Length -eq 5 -and $lengths[1] -lt $lengths[0]*0.65 -and
                $lengths[1] -gt $lengths[0]*0.35 -and $lengths[4] -eq $lengths[0]) { return $true }
        }
        return $false
    } finally { $bitmap.Dispose() }
}
function Assert-RasterFrame {
    # The title is ready before the asynchronous decoders have run. Check
    # the actual pixels on each frame, keeping the last capture on failure.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $attempt = 0
    do {
        if ($app.HasExited) { throw 'Raster window exited during image loading' }
        Save-Frame 'raster.md-top' -settleMs 40
        ++$attempt
        if (Test-RasterFrame) {
            Write-Host "Verified all five image formats after $attempt capture(s) in $($clock.ElapsedMilliseconds) ms"
            return
        }
    } while ($clock.ElapsedMilliseconds -lt 6000)
    throw "PNG, rotated JPEG, BMP, GIF or TIFF pixels missing from raster.md-top.png after $attempt captures"
}

function Test-OfficialDiagrams {
    # A real process exercises the argument boundary and the asynchronous
    # cache while keeping the test offline and independent of Node or browsers.
    $cli = Join-Path $artifacts 'Test renderer.exe'
    $prefsPath = Join-Path $artifacts 'Browser options.json'
    [IO.File]::WriteAllText($prefsPath,'{}')
    $picture = Join-Path $artifacts 'test-render.png'
    $image = [Drawing.Bitmap]::new(118,38)
    $graphics = [Drawing.Graphics]::FromImage($image)
    try {
        $graphics.Clear([Drawing.Color]::FromArgb(244,19,157))
        $image.Save($picture,[Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $image.Dispose() }
    Add-Type -OutputAssembly $cli -OutputType ConsoleApplication -TypeDefinition @'
using System;
using System.IO;
public static class TestRenderer {
    public static int Main(string[] a) {
        if(a.Length!=14 || a[0]!="flag with spaces" || a[1]!="-i" || a[3]!="-o" ||
           a[5]!="-b" || a[6]!="transparent" || a[7]!="-w" || Int32.Parse(a[8])<280 ||
           a[9]!="-t" || (a[10]!="default" && a[10]!="dark") || a[11]!="-q" ||
           a[12]!="-p" || !File.Exists(a[13])) return 2;
        var root=Path.GetDirectoryName(a[13]);
        var body=File.ReadAllText(a[2]);
        if(!body.StartsWith("sequenceDiagram") && !body.StartsWith("flowchart LR")) return 3;
        File.AppendAllText(Path.Combine(root,"invocations.txt"),body.Split('\n')[0]+"\n");
        File.Copy(Path.Combine(root,"test-render.png"),a[4]);
        return 0;
    }
}
'@
    $dialog=Open-Settings
    [KernUi]::Choose($dialog,2201,2)
    $command = '"'+$cli+'" "flag with spaces"'
    [KernUi]::Fill($dialog,2505,$command)
    [KernUi]::Fill($dialog,2507,$prefsPath)
    [KernUi]::Send($dialog,0x111,1)
    $config = (Read-TestPreferences).official_mermaid
    if ($config.command -ne $command -or $config.puppeteer_config_file -ne $prefsPath -or $config.use_npx) {
        throw 'Official renderer preferences did not round trip'
    }
    $dialog=Open-Settings
    [KernUi]::Choose($dialog,2201,2)
    [KernUi]::Choose($dialog,2503,3)
    for ($i=0; $i -lt 130; ++$i) {
        if ([IO.Directory]::Exists($diagramCache) -and [IO.Directory]::GetFiles($diagramCache,'*.png').Length -eq 2) {break}
        Start-Sleep -Milliseconds 100
    }
    if ($i -eq 130) { throw 'Official renderer did not populate both previews' }
    Save-Frame 'diagrams-official'
    $render = [Drawing.Bitmap]::new((Join-Path $artifacts 'diagrams-official.png'))
    try {
        $found=0
        for ($y=50; $y -lt $render.Height; $y+=6) {
            for ($x=8; $x -lt $render.Width; $x+=10) {
                if ($render.GetPixel($x,$y).ToArgb() -eq [Drawing.Color]::FromArgb(244,19,157).ToArgb()) { $found++ }
            }
        }
        if ($found -lt 100) { throw 'Both official previews were not painted' }
    } finally { $render.Dispose() }
    [KernUi]::Choose($dialog,2503,0)
    [KernUi]::Choose($dialog,2503,3)
    Save-Frame 'diagrams-cached'
    if ([IO.File]::ReadAllLines((Join-Path $artifacts 'invocations.txt')).Length -ne 2) { throw 'CLI repeated on cache hit' }
    [KernUi]::Choose($dialog,2503,0)
    $unrelated = Join-Path $diagramCache 'personal.png'
    [IO.File]::Copy($picture,$unrelated)
    [KernUi]::Send($dialog,0x111,2509)
    for ($i=0; $i -lt 100; ++$i) {
        if ([KernUi]::Read([KernUi]::GetDlgItem($dialog,2510)) -eq 'Removed 2 cached diagrams.') {break}
        Start-Sleep -Milliseconds 50
    }
    if ($i -eq 100 -or ![IO.File]::Exists($unrelated) -or [IO.Directory]::GetFileSystemEntries($diagramCache).Length -ne 1) {
        throw 'CLI cache cleanup incorrect'
    }
    [KernUi]::Fill($dialog,2505,'')
    [KernUi]::Fill($dialog,2507,'')
    [KernUi]::Send($dialog,0x111,1)
}

function Test-ReplaceAndUndo([string]$needle, [string]$value, [string]$expected) {
    # Rapid typing and an immediate Replace All exercise the queued action
    # before the Markdown projection has necessarily finished.
    Invoke-MenuItem 209
    $editor = [KernUi]::ActiveEditor($window)
    $query = [KernUi]::GetDlgItem($editor,1001)
    $replacement = [KernUi]::GetDlgItem($editor,1002)
    if ($query -eq [IntPtr]::Zero -or $replacement -eq [IntPtr]::Zero) { throw "Missing Find bar in $name" }
    foreach ($c in $needle.ToCharArray()) { [KernUi]::Send($query,0x102,[int]$c) }
    foreach ($c in $value.ToCharArray()) { [KernUi]::Send($replacement,0x102,[int]$c) }
    $all = [KernUi]::GetDlgItem($editor,1007)
    if (![KernUi]::IsWindowVisible($all)) { throw 'Missing Replace All button' }
    [KernUi]::Send($all,0xF5,0)
    for ($i = 0; $i -lt 500; ++$i) {
        $app.Refresh()
        if ($app.MainWindowTitle.StartsWith('*')) { break }
        Start-Sleep -Milliseconds 20
    }
    if ($i -eq 500) { throw "Replace All did not finish in $name" }
    [KernUi]::Send([KernUi]::GetDlgItem($editor,1005),0xF5,0)
    Invoke-MenuItem 103
    if (![string]::Equals([IO.File]::ReadAllText($file), $expected, [StringComparison]::Ordinal)) {
        throw "Replace All lost a match or changed formatting in $name"
    }
    Invoke-MenuItem 201
    Invoke-MenuItem 103
    if ((Get-FileHash -LiteralPath $file).Hash -ne $hash) { throw "Replace All undo failed in $name" }
}
function Test-DiagramModes {
    $dialog=Open-Settings
    [KernUi]::Choose($dialog,2201,2)
    Save-Frame 'settings-attachments' $dialog
    foreach ($mode in 'ascii','auto','rich') {
        $id = [Array]::IndexOf(@('rich','ascii','auto'),$mode)
        [KernUi]::Choose($dialog,2503,$id)
        if ((Read-TestPreferences).mermaid_mode -ne $mode) { throw "Mermaid mode $mode lost" }
        Save-Frame "diagrams-$mode"
    }
    [KernUi]::Send($dialog,0x111,1)
    if ((Get-FileHash (Join-Path $artifacts 'diagrams-rich.png')).Hash -eq
        (Get-FileHash (Join-Path $artifacts 'diagrams-ascii.png')).Hash) { throw 'Mermaid renderer never changed' }
}

if ($IncludeFixtures -or $CheckImages -or $CheckLarge -or $CheckRich -or $CheckDiagrams -or $CheckMath) {
    $fixtures = Join-Path (Split-Path -Parent $root) 'test-fixtures'
    Copy-Item -LiteralPath (Join-Path $fixtures 'benchmark-test-image.png') -Destination $artifacts
    $cases = @(
        'native-editor-smoke.md', 'readme-showcase.md', 'readme-mermaid-modes.md',
        'cross-editor-benchmark.md', 'stress-test.md', 'ultimate-stress-test.md',
        'mega-stress-test.md', 'native-editor-benchmark.md'
    )
    if (!$IncludeFixtures) { $cases = @() }
    if ($CheckImages) { New-RasterFixture; Test-WebImages; $cases = @('raster.md') + $cases }
    if ($CheckRich) {
        $quoted = @'
# Field notes

> [!NOTE] A change of route
> Keep the map open.
>
> The river path is clear.
>
> - First stop
> - Second stop
>
> [!WARN]+ Weather
>
> Check the forecast before setting out.

> A separate quotation.

> > [!hint]- Pack light
> >
> > Carry the **spare jacket**.
> >
> > Save the rest for later.

> [!TIP](guide.md)
'@
        [IO.File]::WriteAllText((Join-Path $artifacts 'callouts.md'),$quoted)
        $cases = @('callouts.md') + $cases
    }
    if ($CheckRich -or $CheckMath) {
        $equations = @'
# Equations

Inline $E = mc^2$ and $\sqrt{xy} + \frac{a}{bc}$ with text.

Nested $\sqrt[3]{\frac{a}{\alpha + xy}}$ and $\frac{\alpha + xy}{c}$.

$$
\begin{aligned} a &= b + c \\ x &= y^2 + \alpha \\ z &= \sqrt{1 + \beta} \end{aligned}
$$

| Term | Formula |
| --- | --- |
| Power | $a_{n} = 2^{n+1}$ |
| Sum | $\sum_{i=1}^{n} x_i$ |

## Long expression

'@
        $equations += "`n" + '$' + ('x+1=' * 11000) + '\Omega$' + "`n`nEnd of equations."
        [IO.File]::WriteAllText((Join-Path $artifacts 'math.md'), $equations)
        $cases = @('math.md') + $cases
    }
    if ($CheckRich -or $CheckDiagrams) {
        $diagram = @'
# Edit a document

```mermaid
sequenceDiagram
    participant W as Writer
    participant K as Kern
    participant D as Disk
    W->>+K: Type
    K->>K: Layout
    K->>D: Save
    D-->>-K: Saved
    K-->>W: Ready
```

```mermaid
flowchart LR
    A[Draft] --> B{Review}
    B -->|Yes| C[Publish]
    B -->|No| D[Revise]
```

End of sample.
'@
        [IO.File]::WriteAllText((Join-Path $artifacts 'diagrams.md'),$diagram)
        $cases = @('diagrams.md') + $cases
    }
    if ($CheckLarge) {
        # The first emoji straddles the normal page size. Keep every
        # generated file in this run's private artifacts directory.
        $emoji = [char]::ConvertFromUtf32(0x1f469) + [char]0x200d + [char]::ConvertFromUtf32(0x1f4bb)
        $line = ('x' * 2047) + $emoji + ('Long words ' * 100000)
        $code = '```rust' + "`n" + ("let x = 1;`n" * 100000) + '```' + "`n`n# Tail"
        [IO.File]::WriteAllText((Join-Path $artifacts 'giant-line.md'),$line)
        [IO.File]::WriteAllText((Join-Path $artifacts 'giant-fence.md'),$code)
        $rich = '**Opening bold** and [a link](https://example.org) with `inline code` ' +
            ('A long *emphasized* sentence. ' * 2400) + '[last](./next.md)' + "`n`n# Closing heading"
        [IO.File]::WriteAllText((Join-Path $artifacts 'giant-rich.md'),$rich)
        $cases = @('giant-line.md','giant-fence.md','giant-rich.md') + $cases
    }
    foreach ($name in $cases) {
        # Exercise only the copied file. Navigation uses scrollbar requests
        # so no global keyboard state or physical mouse movement is needed.
        $file = Join-Path $artifacts $name
        if ($name -notin @('callouts.md','math.md','diagrams.md','raster.md','giant-line.md','giant-fence.md','giant-rich.md')) { Copy-Item -LiteralPath (Join-Path $fixtures $name) -Destination $file }
        $hash = (Get-FileHash -LiteralPath $file).Hash
        $log = Join-Path $artifacts "$name-latency.csv"
        $info.Arguments = $name
        $info.EnvironmentVariables['KERN_LATENCY_LOG'] = $log
        $app = [Diagnostics.Process]::Start($info)
        try {
            for ($i = 0; $i -lt 600; $i++) {
                $app.Refresh()
                if ($app.HasExited) { throw "Early exit while opening $name" }
                if ($app.MainWindowTitle -eq "$name - Kern") { break }
                Start-Sleep -Milliseconds 100
            }
            if ($i -eq 600) { throw "Window not ready for $name" }
            $window = $app.MainWindowHandle
            if ($name -eq 'raster.md') { Assert-RasterFrame } else { Save-Frame "$name-top" }
            if ($name -eq 'diagrams.md') { Test-DiagramModes; Test-OfficialDiagrams }
            [KernUi]::Send($window,0x115,7)
            Save-Frame "$name-end"
            [KernUi]::Send($window,0x115,6)
            Enter-Text 'q'
            $app.Refresh()
            if (!$app.MainWindowTitle.StartsWith('*')) { throw "Missing dirty title for $name" }
            Invoke-MenuItem 201
            $app.Refresh()
            if ($app.MainWindowTitle -ne "$name - Kern") { throw "Undo failed in $name" }
            Invoke-MenuItem 103
            if ((Get-FileHash -LiteralPath $file).Hash -ne $hash) { throw "Byte round trip failed in $name" }

            # Save a real change, then undo across views. Select All and Left
            # reach byte zero even if the first rendered block follows a blank line.
            $original = [IO.File]::ReadAllText($file)
            Invoke-MenuItem 501
            $app.Refresh()
            if ($app.MainWindowTitle -ne "$name [Source] - Kern") { throw "Missing source view in $name" }
            Invoke-MenuItem 207
            [KernUi]::Send($window,0x100,37)
            Enter-Text 'q'
            Invoke-MenuItem 103
            if (![string]::Equals([IO.File]::ReadAllText($file), ('q' + $original), [StringComparison]::Ordinal)) {
                throw "Edited source differs in $name"
            }
            Invoke-MenuItem 501
            Invoke-MenuItem 201
            $app.Refresh()
            if ($app.MainWindowTitle -ne "*$name - Kern") { throw "Undo should be dirty after save in $name" }
            Invoke-MenuItem 103
            if ((Get-FileHash -LiteralPath $file).Hash -ne $hash) { throw "Source undo failed in $name" }
            if ($name -eq 'giant-rich.md') {
                Test-ReplaceAndUndo 'emphasized' 'updated' ($original.Replace('*emphasized*','*updated*'))
            }
            if ($name -eq 'callouts.md') {
                Test-ReplaceAndUndo 'spare jacket' 'blue scarf' ($original.Replace('spare jacket','blue scarf'))
            }
            if ($name -eq 'math.md') {
                # Search the visible Greek symbol. Saving must preserve both
                # enclosing fractions, the indexed root and all other text.
                $needle = [string][char]0x03b1 + ' + xy'
                Test-ReplaceAndUndo $needle 'den' ($original.Replace('\alpha + xy','den'))
            }
            if (!$app.CloseMainWindow() -or !$app.WaitForExit(15000) -or $app.ExitCode -ne 0) {
                throw "Unclean exit for $name"
            }
            if (!(Test-Path -LiteralPath $log) -or (Test-Path -LiteralPath (Join-Path $artifacts 'panic.log'))) {
                throw "Check latency or panic log for $name"
            }
            Write-Host "Verified $name ($hash)"
        } finally {
            if (!$app.HasExited) { $app.Kill() }
            $app.Dispose()
        }
    }
}
function Test-Startup {
    # All writes, including the Startup shortcut, belong to this fresh
    # profile. Never send messages to a window outside the launched PID.
    $artifacts = Join-Path $artifacts 'startup'
    $caller = Join-Path $artifacts 'other folder'
    [IO.Directory]::CreateDirectory($caller) | Out-Null
    [IO.File]::WriteAllText((Join-Path $caller 'forwarded file.md'),'Opened from Explorer')
    $shortcut = Join-Path $artifacts 'Microsoft\Windows\Start Menu\Programs\Startup\Kern (background).lnk'
    $info = New-Object Diagnostics.ProcessStartInfo
    $info.FileName = (Resolve-Path -LiteralPath $Executable).ProviderPath
    $info.WorkingDirectory = $artifacts
    $info.UseShellExecute = $false
    $info.EnvironmentVariables['APPDATA'] = $artifacts
    $info.EnvironmentVariables['LOCALAPPDATA'] = $artifacts
    $info.EnvironmentVariables['KERN_PANIC_LOG'] = Join-Path $artifacts 'panic.log'
    function Wait-Frame {
        for ($i=0; $i -lt 150; ++$i) {
            if ($app.HasExited) { throw "Background app exited $($app.ExitCode)" }
            $other = [KernUi]::OtherFrame([IntPtr]::Zero,$app.Id)
            if ($other -ne [IntPtr]::Zero -and [KernUi]::ActiveEditor($other) -ne [IntPtr]::Zero) { return $other }
            Start-Sleep -Milliseconds 60
        }
        throw 'No foreground window'
    }
    function Assert-Hidden {
        if ($app.HasExited -or [KernUi]::Tray($app.Id) -eq [IntPtr]::Zero -or
            [KernUi]::OtherFrame([IntPtr]::Zero,$app.Id) -ne [IntPtr]::Zero) { throw 'Expected only the tray' }
    }
    function Set-Background([bool]$enabled) {
        $settings = Open-Settings
        [KernUi]::Choose($settings,2201,4)
        $box = [KernUi]::GetDlgItem($settings,2700)
        if (![KernUi]::IsWindowVisible($box)) { throw 'Startup setting missing' }
        [KernUi]::Send($box,0xf5,0)
        if ([bool](Read-TestPreferences).keep_running -ne $enabled -or
            (Test-Path -LiteralPath $shortcut) -ne $enabled -or
            ([KernUi]::Tray($app.Id) -ne [IntPtr]::Zero) -ne $enabled) { throw 'Background state mismatch' }
        if ($enabled) { Save-Frame 'settings-startup' $settings }
        [KernUi]::Send($settings,0x111,1)
    }
    function Invoke-Launch([string]$arguments) {
        $info.Arguments = $arguments
        $info.WorkingDirectory = $caller
        $other = [Diagnostics.Process]::Start($info)
        try {
            if (!$other.WaitForExit(8500) -or $other.ExitCode -ne 0) { throw "Second launch failed $arguments" }
        } finally {
            if (!$other.HasExited) { $other.Kill(); $other.WaitForExit() }
            $other.Dispose()
        }
    }
    $app = [Diagnostics.Process]::Start($info)
    try {
        $window = Wait-Frame
        if ([KernUi]::Tray($app.Id) -ne [IntPtr]::Zero -or (Test-Path -LiteralPath $shortcut)) { throw 'Background enabled by default' }
        Set-Background $true
        $shell = New-Object -ComObject WScript.Shell
        try {
            $link = $shell.CreateShortcut($shortcut)
            try {
                if ($link.TargetPath -ne $info.FileName -or $link.Arguments -cne '--background') {
                    throw "Wrong startup shortcut $($link.TargetPath) $($link.Arguments)"
                }
            } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($link) | Out-Null }
        } finally { [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) | Out-Null }
        $tray = [KernUi]::Tray($app.Id)
        Close-OtherWindow $window
        Assert-Hidden
        [KernUi]::Send($tray,[KernUi]::RegisterWindowMessageW('TaskbarCreated'),0)
        [KernUi]::SendAt($tray,0x802f,0,0x10400) # NOTIFYICON_VERSION_4, NIN_SELECT
        $window = Wait-Frame
        Close-OtherWindow $window
        Invoke-Launch '"forwarded file.md"'
        $window = Wait-Frame
        Assert-WindowTitle 'forwarded file.md'
        Enter-Text 'X'
        Assert-WindowTitle '*forwarded file.md'
        if (![KernUi]::PostMessageW($tray,0x111,[IntPtr]2902,[IntPtr]::Zero)) { throw 'Tray exit failed' }
        Confirm-Unsaved 2
        Assert-WindowTitle '*forwarded file.md'
        Invoke-MenuItem 201
        Assert-WindowTitle 'forwarded file.md'
        Close-OtherWindow $window
        Assert-Hidden
        [KernUi]::Send($tray,0x111,2902)
        if (!$app.WaitForExit(6000) -or $app.ExitCode -ne 0) { throw 'Tray exit left a process' }
    } finally {
        if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
        $app.Dispose()
    }
    $info.Arguments = '--background'
    $info.WorkingDirectory = $artifacts
    $app = [Diagnostics.Process]::Start($info)
    try {
        for ($n=0; $n -lt 150 -and !$app.HasExited; ++$n) {
            if ([KernUi]::Tray($app.Id) -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 60
        }
        Assert-Hidden
        Invoke-Launch '--background'
        Assert-Hidden
        Invoke-Launch ''
        $window = Wait-Frame
        Close-OtherWindow $window
        [KernUi]::Send([KernUi]::Tray($app.Id),0x111,2901)
        $window = Wait-Frame
        Set-Background $false
        [KernUi]::Send($window,0x10,0)
        if (!$app.WaitForExit(6000) -or $app.ExitCode -ne 0) { throw 'Disabling startup left a process' }
    } finally {
        if (!$app.HasExited) { $app.Kill(); $app.WaitForExit() }
        $app.Dispose()
    }
    Invoke-Launch '--background'
    if (Test-Path -LiteralPath (Join-Path $artifacts 'panic.log')) { throw 'Background failure logged' }
}
if ($CheckStartup) { Test-Startup }
Write-Host 'UI TEST OK'
