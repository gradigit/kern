// Windows PowerShell 5.1 also supports this driver. All clocks and message
// loops are in one managed method, outside the PowerShell pipeline.
using System;
using System.IO;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class KernHostBench {
    [DllImport("user32.dll")] static extern IntPtr SendMessageTimeoutW(
        IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern bool RedrawWindow(
        IntPtr hwnd, IntPtr rect, IntPtr region, uint flags);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus([Out] byte[] status);
    public static int Power() {
        byte[] status = new byte[12];
        return GetSystemPowerStatus(status) ? status[0] : -1;
    }
    public class Sample {
        public string Build { get; set; }
        public int Round { get; set; }
        public string Renderer { get; set; }
        public uint Dpi { get; set; }
        public double OpenMs { get; set; }
        public long OpenPrivateBytes { get; set; }
        public long PeakWorkingSet { get; set; }
        public double FirstCharMs { get; set; }
        public double TypeP50Ms { get; set; }
        public double TypeP95Ms { get; set; }
        public double? EnterMs { get; set; }
        public double? UndoEnterMs { get; set; }
        public double? OpenBracketMs { get; set; }
        public double? CloseBracketMs { get; set; }
        public double? ColonMs { get; set; }
        public double? UndoColonMs { get; set; }
        public double ScrollP50Ms { get; set; }
        public double ScrollP95Ms { get; set; }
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
    static void Send(IntPtr h, uint msg, int wp) {
        IntPtr result;
        if (SendMessageTimeoutW(h,msg,(IntPtr)wp,IntPtr.Zero,2,90000,out result)==IntPtr.Zero)
            throw new Exception("Window lost or unresponsive during message "+msg);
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
    public static Sample Measure(string path, string build, string backend, int n, int round, bool referenceEdits) {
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
        info.EnvironmentVariables.Remove("KERN_LATENCY_LOG");
        const string clean = "fixture.md - Kern";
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
                sample.FirstCharMs=Frame(h,0x102,'x');
                double[] edit=new double[n], scroll=new double[n];
                for (int i=0;i<n;++i) edit[i]=Frame(h,0x102,'a'+i%26);
                app.Refresh();
                if (app.MainWindowTitle!="*"+clean) throw new Exception("Input had no effect");
                for (int i=0;i<=n && app.MainWindowTitle!=clean;++i) {
                    Frame(h,0x111,201); // Undo
                    app.Refresh();
                }
                if (app.MainWindowTitle!=clean) throw new Exception("Undo failed");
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
                for (int i=0;i<n;++i) scroll[i]=Frame(h,0x115,3); // Page down
                sample.BottomMs=Frame(h,0x115,7);
                Frame(h,0x115,6); // Top
                sample.SourceMs=Frame(h,0x111,501);
                app.Refresh();
                if (app.MainWindowTitle!="fixture.md [Source] - Kern") throw new Exception("Source failed");
                sample.RenderedMs=Frame(h,0x111,501);
                app.Refresh();
                if (app.MainWindowTitle!=clean) throw new Exception("Rendered failed");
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
            } finally {
                if (!app.HasExited) { app.Kill(); app.WaitForExit(); }
            }
        }
    }
}
