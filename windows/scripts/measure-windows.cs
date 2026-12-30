// Windows PowerShell 5.1 also supports this driver. All clocks and message
// loops are in one managed method, outside the PowerShell pipeline.
using System;
using System.IO;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class KernHostBench {
    [DllImport("user32.dll",SetLastError=true)] static extern IntPtr SendMessageTimeoutW(
        IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern bool RedrawWindow(
        IntPtr hwnd, IntPtr rect, IntPtr region, uint flags);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool SystemParametersInfoW(
        uint action, uint unused, out uint value, uint flags);
    public static uint? WheelLines() {
        uint lines;
        if (!SystemParametersInfoW(0x0068, 0, out lines, 0)) return null; // SPI_GETWHEELSCROLLLINES
        return lines;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool SetWindowPos(
        IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus([Out] byte[] status);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowExW(
        IntPtr parent, IntPtr after, string className, string caption);
    public static int Power() {
        byte[] status = new byte[12];
        return GetSystemPowerStatus(status) ? status[0] : -1;
    }
    public class Sample {
        public string Build { get; set; }
        public int Round { get; set; }
        public string Renderer { get; set; }
        public uint Dpi { get; set; }
        public int ClientWidth { get; set; }
        public int ClientHeight { get; set; }
        public double OpenMs { get; set; }
        public long OpenPrivateBytes { get; set; }
        public double? RangeCharMs { get; set; }
        public double? RangeWordMs { get; set; }
        public double? RangeLineMs { get; set; }
        public double? RangeFindMs { get; set; }
        public double? RangeReadMs { get; set; }
        public string RangeReadStatus { get; set; }
        public int? RangeLength { get; set; }
        public double? RangeChunkMs { get; set; }
        public string RangeVerification { get; set; }
        public long? RangePrivateBytes { get; set; }
        public long PeakWorkingSet { get; set; }
        public double FirstCharMs { get; set; }
        public int TypingUndoSteps { get; set; }
        public double TypingUndoMs { get; set; }
        public double? TypingRedoMs { get; set; }
        public double? TypingUndoAgainMs { get; set; }
        public double TypeP50Ms { get; set; }
        public double TypeP95Ms { get; set; }
        public string QuerySamplesMs { get; set; }
        public string OverlapSamplesMs { get; set; }
        public double? OverlapP50Ms { get; set; }
        public double? OverlapP95Ms { get; set; }
        public double? QueryP50Ms { get; set; }
        public double? QueryMaxMs { get; set; }
        public double? QueryToEditMs { get; set; }
        public double? RefreshToEditMs { get; set; }
        public long? FindPrivateBytes { get; set; }
        public double? EnterMs { get; set; }
        public double? UndoEnterMs { get; set; }
        public double? OpenBracketMs { get; set; }
        public double? CloseBracketMs { get; set; }
        public double? ColonMs { get; set; }
        public double? UndoColonMs { get; set; }
        public double ScrollP50Ms { get; set; }
        public double ScrollP95Ms { get; set; }
        public long ScrollPrivateBytes { get; set; }
        public double BottomMs { get; set; }
        public double SourceMs { get; set; }
        public double RenderedMs { get; set; }
        public double CpuMs { get; set; }
        public string TypeSamplesMs { get; set; }
        public string ScrollSamplesMs { get; set; }
        public override string ToString() {
            return String.Format("{0} #{1}: {2:F1} ms open, {3:F1} MiB private, type {4:F2}/{5:F2}, scroll {6:F2}/{7:F2}, source {8:F1}, rendered {9:F1} ms",
                Build, Round, OpenMs, OpenPrivateBytes/1048576.0, TypeP50Ms, TypeP95Ms, ScrollP50Ms, ScrollP95Ms, SourceMs, RenderedMs);
        }
    }
    static void Send(IntPtr h, uint msg, int wp, int lp=0) {
        IntPtr result;
        if (SendMessageTimeoutW(h,msg,(IntPtr)wp,(IntPtr)lp,2,90000,out result)==IntPtr.Zero)
            throw new Exception("Window lost or unresponsive during message 0x"+msg.ToString("X")+
                                ", wParam="+wp+", Win32 error "+Marshal.GetLastWin32Error());
    }
    // Flush only the application's invalid region. The final synchronous
    // WM_NULL waits for the UI thread to finish drawing. This measures
    // message-to-paint completion, excluding DWM composition and scanout.
    static double Frame(IntPtr h, uint msg, int wp) {
        long start = Stopwatch.GetTimestamp();
        Send(h,msg,wp);
        if (!RedrawWindow(h,IntPtr.Zero,IntPtr.Zero,0x100 | 0x80)) // UPDATENOW | ALLCHILDREN (includes the active editor)
            throw new Exception("Cannot update the test window");
        Send(h,0,0);
        return (Stopwatch.GetTimestamp()-start) * 1000.0 / Stopwatch.Frequency;
    }
    static double Percentile(double[] samples, double fraction) {
        Array.Sort(samples);
        return samples[(int)Math.Ceiling(samples.Length * fraction) - 1];
    }
    static string Series(double[] samples) {
        return String.Join(" ", Array.ConvertAll(samples, x => x.ToString("F5", System.Globalization.CultureInfo.InvariantCulture)));
    }
    static void MeasureRanges(string probe, IntPtr window, Sample sample, bool verify) {
        var args = window.ToInt64() + " --measure-ranges" + (verify ? " fixture.md" : "");
        var info = new ProcessStartInfo(probe, args) {
            WorkingDirectory=Path.GetDirectoryName(probe),
            UseShellExecute=false, RedirectStandardOutput=true, CreateNoWindow=true
        };
        using (var client=Process.Start(info)) {
            var output=client.StandardOutput.ReadToEndAsync();
            if(!client.WaitForExit(120000)) {
                client.Kill();
                client.WaitForExit();
                throw new Exception("UI Automation client timed out");
            }
            if(client.ExitCode!=0) throw new Exception("UI Automation range measurement failed");
            var fields=output.Result.Trim().Split(',');
            var culture=System.Globalization.CultureInfo.InvariantCulture;
            sample.RangeCharMs=Double.Parse(fields[0],culture);
            sample.RangeWordMs=Double.Parse(fields[1],culture);
            sample.RangeLineMs=Double.Parse(fields[2],culture);
            sample.RangeFindMs=Double.Parse(fields[3],culture);
            sample.RangeReadMs=Double.Parse(fields[4],culture);
            sample.RangeReadStatus=fields[5];
            sample.RangeLength=Int32.Parse(fields[6],culture);
            if(fields[5]!="0x0") sample.RangeChunkMs=Double.Parse(fields[7],culture);
            if(verify) {
                if(fields.Length!=9 || !fields[8].StartsWith("chunks="+fields[6]+" ",StringComparison.Ordinal))
                    throw new Exception("UI Automation range contents were not verified");
                sample.RangeVerification=fields[8];
            }
        }
    }
    public static Sample Measure(string path, string build, string backend, int n, int round, bool referenceEdits, bool findEdits, bool editDuringFind, bool findRefresh, bool sourceFind, bool historyEdits, bool verifyRanges, bool wheel, bool paintTiming, int windowWidth, int windowHeight) {
        Sample sample = new Sample { Build=build, Round=round };
        string profile = Path.Combine(path,build+"-"+round);
        Directory.CreateDirectory(profile);
        var info = new ProcessStartInfo(Path.Combine(path,build+".exe"), "fixture.md") {
            UseShellExecute=false, WorkingDirectory=path
        };
        info.EnvironmentVariables["APPDATA"]=profile;
        info.EnvironmentVariables["LOCALAPPDATA"]=profile;
        info.EnvironmentVariables["KERN_PANIC_LOG"]=Path.Combine(path,"panic.log");
        info.EnvironmentVariables["KERN_TEXT_BACKEND"]=backend;
        string renderer = Path.Combine(profile,"backend.log");
        info.EnvironmentVariables["KERN_RENDER_LOG"]=renderer;
        if (paintTiming) info.EnvironmentVariables["KERN_LATENCY_LOG"]=Path.Combine(profile,"paint.csv");
        else info.EnvironmentVariables.Remove("KERN_LATENCY_LOG");
        string clean = "fixture.md - Kern";
        Stopwatch watch = Stopwatch.StartNew();
        using (Process app = Process.Start(info)) {
            try {
                while (true) {
                    app.Refresh();
                    if (app.HasExited || watch.ElapsedMilliseconds > 90000)
                        throw new Exception("Document did not open");
                    if (app.MainWindowTitle == clean) break;
                    Thread.Sleep(1);
                }
                IntPtr h=app.MainWindowHandle;
                Frame(h,0,0);
                sample.OpenMs=watch.Elapsed.TotalMilliseconds;
                sample.Dpi=GetDpiForWindow(h);
                app.Refresh();
                sample.OpenPrivateBytes=app.PrivateMemorySize64;
                // Keep cold open comparable. Apply a requested outer size
                // after startup and settle layout before the timed input.
                Rect bounds;
                if(windowWidth>0 || windowHeight>0) {
                    if(!GetWindowRect(h,out bounds) || !SetWindowPos(h,IntPtr.Zero,0,0,
                       windowWidth>0 ? windowWidth : bounds.Right-bounds.Left,
                       windowHeight>0 ? windowHeight : bounds.Bottom-bounds.Top,0x16))
                        throw new Exception("Cannot resize the test window");
                    Frame(h,0,0);
                }
                if(!GetClientRect(h,out bounds)) throw new Exception("Cannot measure the client area");
                sample.ClientWidth=bounds.Right-bounds.Left;
                sample.ClientHeight=bounds.Bottom-bounds.Top;
                string probe=Path.Combine(path,"uia_probe.exe");
                if(File.Exists(probe)) {
                    MeasureRanges(probe,h,sample,verifyRanges);
                    app.Refresh();
                    sample.RangePrivateBytes=app.PrivateMemorySize64;
                }
                sample.FirstCharMs=Frame(h,0x102,'x');
                double[] edit=new double[n], scroll=new double[n];
                for (int i=0;i<n;++i) edit[i]=Frame(h,0x102,'a'+i%26);
                app.Refresh();
                if (app.MainWindowTitle!="*"+clean) throw new Exception("Input had no effect");
                for (int i=0;i<=n && app.MainWindowTitle!=clean;++i) {
                    sample.TypingUndoMs+=Frame(h,0x111,201);
                    sample.TypingUndoSteps++;
                    app.Refresh();
                }
                if (app.MainWindowTitle!=clean) throw new Exception("Undo failed");
                if (historyEdits) {
                    if (sample.TypingUndoSteps!=1) throw new Exception("Typing should be one undo step");
                    sample.TypingRedoMs=Frame(h,0x111,202);
                    app.Refresh();
                    if (app.MainWindowTitle!="*"+clean) throw new Exception("Redo failed");
                    sample.TypingUndoAgainMs=Frame(h,0x111,201);
                    app.Refresh();
                    if (app.MainWindowTitle!=clean) throw new Exception("Could not undo after redo");
                }
                if (referenceEdits) {
                    sample.EnterMs=Frame(h,0x100,13);
                    app.Refresh();
                    if (app.MainWindowTitle!="*"+clean) throw new Exception("Enter had no effect");
                    sample.UndoEnterMs=Frame(h,0x111,201);
                    app.Refresh();
                    if (app.MainWindowTitle!=clean) throw new Exception("Undo Enter failed");
                    // Type and undo each character separately. The bracket
                    // and colon must never combine to form a new definition.
                    foreach(char c in "[]:") {
                        double elapsed=Frame(h,0x102,c);
                        if(c=='[') sample.OpenBracketMs=elapsed;
                        if(c==']') sample.CloseBracketMs=elapsed;
                        if(c==':') sample.ColonMs=elapsed;
                        app.Refresh();
                        if (app.MainWindowTitle!="*"+clean) throw new Exception("No edit for "+c);
                        elapsed=Frame(h,0x111,201);
                        if(c==':') sample.UndoColonMs=elapsed;
                        app.Refresh();
                        if(app.MainWindowTitle!=clean) throw new Exception("Cannot undo "+c);
                    }
                }
                // Keep the default page-down series comparable to earlier runs.
                // A wheel notch reuses most of the previous viewport.
                for (int i=0;i<n;++i)
                    scroll[i]=wheel ? Frame(h,0x20A,-120 << 16) : Frame(h,0x115,3);
                app.Refresh();
                sample.ScrollPrivateBytes=app.PrivateMemorySize64;
                sample.BottomMs=Frame(h,0x115,7);
                Frame(h,0x115,6); // Top
                sample.SourceMs=Frame(h,0x111,501);
                app.Refresh();
                if (app.MainWindowTitle!="fixture.md [Source] - Kern") throw new Exception("Source failed");
                sample.RenderedMs=Frame(h,0x111,501);
                app.Refresh();
                if (app.MainWindowTitle!=clean) throw new Exception("Rendered failed");
                if(sourceFind) {
                    Frame(h,0x111,501);
                    clean = "fixture.md [Source] - Kern";
                    app.Refresh();
                    if (app.MainWindowTitle!=clean) throw new Exception("Source search failed to start");
                }
                if(findEdits) {
                    Frame(h,0x111,209);
                    IntPtr editor=FindWindowExW(h,IntPtr.Zero,"KernDocumentWindow",null);
                    IntPtr query=GetDlgItem(editor,1001);
                    IntPtr replace=GetDlgItem(editor,1002);
                    IntPtr one=GetDlgItem(editor,1006);
                    IntPtr close=GetDlgItem(editor,1005);
                    if(query==IntPtr.Zero || replace==IntPtr.Zero || one==IntPtr.Zero || close==IntPtr.Zero)
                        throw new Exception("Cannot find the native Replace controls");
                    Send(replace,0x102,'z');
                    const string term="editneedle";
                    var chars=new double[term.Length];
                    var time=Stopwatch.StartNew();
                    for(int i=0;i<term.Length;++i) {
                        long started=Stopwatch.GetTimestamp();
                        Send(query,0x102,term[i]);
                        Frame(h,0,0);
                        chars[i]=(Stopwatch.GetTimestamp()-started)*1000.0/Stopwatch.Frequency;
                    }
                    // Include completion, even when matching is asynchronous.
                    Send(one,0xF5,0);
                    do {
                        app.Refresh();
                        if(app.HasExited || time.ElapsedMilliseconds>90000)
                            throw new Exception("Find did not complete the requested replacement");
                        if(app.MainWindowTitle=="*"+clean) break;
                        Thread.Sleep(1);
                    } while(true);
                    Frame(h,0,0);
                    sample.QueryToEditMs=time.Elapsed.TotalMilliseconds;
                    sample.QuerySamplesMs=Series(chars);
                    sample.QueryP50Ms=Percentile(chars,0.5);
                    sample.QueryMaxMs=chars[chars.Length-1];
                    app.Refresh();
                    sample.FindPrivateBytes=app.PrivateMemorySize64;
                    if(findRefresh) {
                        // Undo restores the only occurrence. Keep the query open
                        // and require the replacement of the newly restored hit
                        // to reach the window before stopping the clock.
                        const int documentPoint=(155<<16)|105;
                        Send(editor,0x201,1,documentPoint);
                        Send(editor,0x202,0,documentPoint);
                        time.Restart();
                        Frame(h,0x111,201);
                        app.Refresh();
                        if(app.MainWindowTitle!=clean || GetDlgItem(editor,1001)!=query)
                            throw new Exception("Undo with Find open, title "+app.MainWindowTitle+
                                ", same query control "+(GetDlgItem(editor,1001)==query));
                        // Time the command even on older releases where a
                        // focus transfer can cancel the button's mouse-up.
                        // The UI suite separately drives the real button.
                        IntPtr reply;
                        if (SendMessageTimeoutW(editor,0x111,(IntPtr)1006,one,2,90000,out reply)==IntPtr.Zero)
                            throw new Exception("Cannot send Replace after undo");
                        do {
                            app.Refresh();
                            if(app.HasExited || time.ElapsedMilliseconds>90000)
                                throw new Exception("Find did not replace the restored hit");
                            if(app.MainWindowTitle=="*"+clean) break;
                            Thread.Sleep(1);
                        } while(true);
                        Frame(h,0,0);
                        sample.RefreshToEditMs=time.Elapsed.TotalMilliseconds;
                    }
                    Send(close,0xF5,0);
                    Frame(h,0x111,201);
                    app.Refresh();
                    if(app.MainWindowTitle!=clean) throw new Exception("Cannot undo replacement");
                }
                if(editDuringFind) {
                    // Start a search then type into the document while its
                    // previous revision is being searched. A copy of the
                    // entire index on each key would show up here.
                    Frame(h,0x111,208);
                    IntPtr editor=FindWindowExW(h,IntPtr.Zero,"KernDocumentWindow",null);
                    IntPtr query=GetDlgItem(editor,1001);
                    IntPtr close=GetDlgItem(editor,1005);
                    if(query==IntPtr.Zero || close==IntPtr.Zero)
                        throw new Exception("Cannot find the native Find controls");
                    Send(query,0x102,'e');
                    const int point=(155<<16)|105;
                    Send(editor,0x201,1,point);
                    Send(editor,0x202,0,point);
                    double[] overlap=new double[n];
                    for(int i=0;i<n;++i) {
                        Thread.Sleep(4);
                        overlap[i]=Frame(h,0x102,'a'+i%26);
                    }
                    app.Refresh();
                    if(app.MainWindowTitle!="*"+clean || GetDlgItem(editor,1001)!=query)
                        throw new Exception("Typing with Find open failed");
                    sample.OverlapSamplesMs=Series(overlap);
                    sample.OverlapP50Ms=Percentile(overlap,0.5);
                    sample.OverlapP95Ms=Percentile(overlap,0.95);
                    Send(close,0xF5,0);
                    for (int i=0;i<n && app.MainWindowTitle!=clean;++i) {
                        Frame(h,0x111,201);
                        app.Refresh();
                    }
                    if(app.MainWindowTitle!=clean) throw new Exception("Cannot undo concurrent edits");
                }
                sample.PeakWorkingSet=app.PeakWorkingSet64;
                sample.CpuMs=app.TotalProcessorTime.TotalMilliseconds;
                Send(h,0x10,0);
                if (!app.WaitForExit(30000) || app.ExitCode!=0) throw new Exception("Failed to exit");
                sample.Renderer=File.ReadAllLines(renderer)[0];
                if (!sample.Renderer.Contains("paint="+backend)) throw new Exception("Unexpected renderer "+sample.Renderer);
                sample.TypeSamplesMs=Series(edit);
                sample.ScrollSamplesMs=Series(scroll);
                sample.TypeP50Ms=Percentile(edit,0.5);
                sample.TypeP95Ms=Percentile(edit,0.95);
                sample.ScrollP50Ms=Percentile(scroll,0.5);
                sample.ScrollP95Ms=Percentile(scroll,0.95);
                return sample;
            } catch (Exception failure) {
                app.Refresh();
                string state = app.HasExited ? "exit "+app.ExitCode :
                    "threads "+app.Threads.Count+", CPU "+app.TotalProcessorTime.TotalMilliseconds+" ms";
                throw new Exception(build+" round "+round+" ("+state+"): "+failure.Message, failure);
            } finally {
                if (!app.HasExited) { app.Kill(); app.WaitForExit(); }
            }
        }
    }
}
