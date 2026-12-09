// QuickLookBench — time-to-pixels benchmark for Quick Look (Finder spacebar) previewers.
//
// Hosts the same QLPreviewPanel that Finder uses, shows each file in it, and records the panel
// window with ScreenCaptureKit. For every sample it reports:
//   - firstContentMs:      first frame after the request that shows document content
//   - visuallyCompleteMs:  first frame after which the panel no longer changes
// both measured from the moment the preview was requested (host clock, same as frame PTS).
//
// Between samples the panel is parked on a tiny .txt file (rendered by the built-in text
// previewer), so every sample starts from the same nearly-empty frame. "cold" samples kill the
// markdown extension process first; "warm" samples reuse whatever process is still alive, which is
// what pressing space on another file in Finder does. Each sample records which extension process
// actually served it, so a misconfigured election shows up in the data instead of skewing it.
//
// Build: swiftc -O -swift-version 5 QuickLookBench.swift -o quicklook-bench
// Usage: quicklook-bench --label kern --park park.txt --out samples.jsonl \
//            --mode cold --mode warm  file1.md file2.md ...
// Requires Screen Recording permission for the terminal that launches it.

import AppKit
import CoreMedia
import Foundation
import Quartz
import ScreenCaptureKit

// MARK: - Options

struct Options {
    var label = "unknown"
    var parkFile = ""
    var outPath = ""
    var modes: [String] = []
    var files: [String] = []
    var dumpDir = ""
    var warmupFile = ""
    var settleMs: Double = 800
    var timeoutMs: Double = 12_000
    var extensionProcessNames = ["KernQuickLook", "Markdown QL Extension", "QLFloorPreview"]

    static func parse() -> Options {
        var o = Options()
        var it = CommandLine.arguments.dropFirst().makeIterator()
        while let a = it.next() {
            switch a {
            case "--label": o.label = it.next() ?? o.label
            case "--park": o.parkFile = it.next() ?? ""
            case "--out": o.outPath = it.next() ?? ""
            case "--mode": if let m = it.next() { o.modes.append(m) }
            case "--warmup": o.warmupFile = it.next() ?? ""
            case "--dump-dir": o.dumpDir = it.next() ?? ""
            case "--settle-ms": o.settleMs = Double(it.next() ?? "") ?? o.settleMs
            case "--timeout-ms": o.timeoutMs = Double(it.next() ?? "") ?? o.timeoutMs
            default: o.files.append(a)
            }
        }
        if o.modes.isEmpty { o.modes = ["cold", "warm"] }
        return o
    }
}

func hostNowSeconds() -> Double { CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock())) }

func log(_ s: String) { FileHandle.standardError.write((s + "\n").data(using: .utf8)!) }

@discardableResult
func run(_ path: String, _ args: [String]) -> (Int32, String) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = args
    let pipe = Pipe()
    p.standardOutput = pipe
    p.standardError = Pipe()
    do { try p.run() } catch { return (-1, "") }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return (p.terminationStatus, String(data: data, encoding: .utf8) ?? "")
}

func runningExtensions(_ names: [String]) -> [String] {
    names.filter { run("/usr/bin/pgrep", ["-x", $0]).0 == 0 }
}

// MARK: - Frame capture

/// Downsampled luminance of the panel's content area (title bar and scroller edge cropped).
struct Frame {
    let t: Double
    let luma: [UInt8]
    let width: Int
}

/// Writes a frame's (cropped, downsampled) luma as a grayscale PNG for eyeballing results.
func writePNG(_ f: Frame, to path: String) {
    guard f.width > 0 else { return }
    let h = f.luma.count / f.width
    var bytes = f.luma
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: f.width, pixelsHigh: h,
                                     bitsPerSample: 8, samplesPerPixel: 1, hasAlpha: false, isPlanar: false,
                                     colorSpaceName: .deviceWhite, bytesPerRow: f.width, bitsPerPixel: 8),
          let dst = rep.bitmapData else { return }
    bytes.withUnsafeMutableBytes { src in dst.update(from: src.bindMemory(to: UInt8.self).baseAddress!, count: f.luma.count) }
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
}

final class PanelRecorder: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private let queue = DispatchQueue(label: "quicklook-bench.capture")
    private var stream: SCStream?
    private var frames: [Frame] = []
    private var lastStored: [UInt8]?
    private let lock = NSLock()
    private let step = 2            // sample every 2nd pixel in each axis
    private let cropTop = 60        // points: panel title bar
    private let cropRight = 28      // points: overlay scroller
    private let cropOther = 8

    func start(windowID: CGWindowID) async throws {
        var scWindow: SCWindow?
        for _ in 0..<100 {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            scWindow = content.windows.first { $0.windowID == windowID }
            if scWindow != nil { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        guard let scWindow else { throw NSError(domain: "bench", code: 1, userInfo: [NSLocalizedDescriptionKey: "panel window not shareable"]) }
        let filter = SCContentFilter(desktopIndependentWindow: scWindow)
        let config = SCStreamConfiguration()
        config.width = Int(scWindow.frame.width)      // 1x: plenty for change detection, cheap to scan
        config.height = Int(scWindow.frame.height)
        config.minimumFrameInterval = CMTime(value: 1, timescale: 120)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.showsCursor = false
        config.queueDepth = 8
        let s = SCStream(filter: filter, configuration: config, delegate: self)
        try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        try await s.startCapture()
        stream = s
    }

    func stop() async {
        try? await stream?.stopCapture()
        stream = nil
    }

    /// Returns and clears stored frames. The newest frame is kept as the baseline for the next
    /// window so a sample whose first change comes late still has a reference frame.
    func drain() -> [Frame] {
        lock.lock(); defer { lock.unlock() }
        let f = frames
        frames = f.last.map { [$0] } ?? []
        return f
    }

    /// Whether the newest stored frame shows document content (not a blank/loading panel).
    func latestHasContent() -> Bool {
        lock.lock(); defer { lock.unlock() }
        return frames.last.map { inkFraction($0.luma) > 0.004 } ?? false
    }

    func latestFrameTime() -> Double? {
        lock.lock(); defer { lock.unlock() }
        return frames.last?.t
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = attachments.first?[.status] as? Int,
              SCFrameStatus(rawValue: raw) == .complete,
              let px = CMSampleBufferGetImageBuffer(buffer) else { return }
        let t = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(buffer))
        CVPixelBufferLockBaseAddress(px, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(px, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(px) else { return }
        let w = CVPixelBufferGetWidth(px), h = CVPixelBufferGetHeight(px)
        let bpr = CVPixelBufferGetBytesPerRow(px)
        let p = base.assumingMemoryBound(to: UInt8.self)
        var luma: [UInt8] = []
        luma.reserveCapacity((w / step) * (h / step))
        var rowWidth = 0
        var y = cropTop
        while y < h - cropOther {
            var x = cropOther
            let row = p + y * bpr
            while x < w - cropRight {
                let o = x * 4
                // BGRA -> approximate luma
                let v = (Int(row[o + 2]) * 77 + Int(row[o + 1]) * 150 + Int(row[o]) * 29) >> 8
                luma.append(UInt8(v))
                x += step
            }
            if rowWidth == 0 { rowWidth = luma.count }
            y += step
        }
        // ScreenCaptureKit also delivers "complete" frames that are pixel-identical (window-server
        // ticks); keep only frames whose content visibly changed so settle detection works.
        lock.lock()
        if lastStored == nil || diffFraction(lastStored!, luma) > 0.0005 {
            frames.append(Frame(t: t, luma: luma, width: rowWidth))
            lastStored = luma
        }
        lock.unlock()
    }

    func stream(_ stream: SCStream, didStopWithError error: any Error) {
        log("capture stopped: \(error.localizedDescription)")
    }
}

// MARK: - Frame analysis

/// Fraction of pixels whose luma differs by more than `tol`.
func diffFraction(_ a: [UInt8], _ b: [UInt8], tol: Int = 24) -> Double {
    guard a.count == b.count, !a.isEmpty else { return 1 }
    var n = 0
    for i in 0..<a.count where abs(Int(a[i]) - Int(b[i])) > tol { n += 1 }
    return Double(n) / Double(a.count)
}

/// Fraction of "ink" pixels: those far from the frame's dominant (background) luma.
func inkFraction(_ a: [UInt8], tol: Int = 40) -> Double {
    guard !a.isEmpty else { return 0 }
    var hist = [Int](repeating: 0, count: 256)
    for v in a { hist[Int(v)] += 1 }
    let bg = hist.indices.max { hist[$0] < hist[$1] } ?? 0
    var n = 0
    for v in a where abs(Int(v) - bg) > tol { n += 1 }
    return Double(n) / Double(a.count)
}

struct SampleResult: Codable {
    var previewer: String
    var file: String
    var bytes: Int
    var mode: String
    var extensionRunningBefore: [String]
    var servedBy: [String]
    var firstContentMs: Double?
    var visuallyCompleteMs: Double?
    var finalInk: Double
    var frames: Int
    var ok: Bool
    var note: String
    /// Kern extension's own timing log for this file (launch/read/view/render/appear), if any.
    var phases: [String: Double]?
}

/// Reads the Kern extension's timing log lines since `since` and indexes their key=value
/// fields by previewed file name.
func kernPhaseLog(since: Date) -> [String: [String: Double]] {
    let fmt = DateFormatter()
    fmt.dateFormat = "yyyy-MM-dd HH:mm:ss"
    let (_, out) = run("/usr/bin/log", ["show", "--style", "ndjson", "--info",
                                        "--predicate", "subsystem == \"com.gradigit.kern.quicklook\"",
                                        "--start", fmt.string(from: since.addingTimeInterval(-1))])
    var byFile: [String: [String: Double]] = [:]
    for line in out.split(separator: "\n") {
        guard let obj = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
              let msg = obj["eventMessage"] as? String else { continue }
        let parts = msg.split(separator: " ")
        guard let kind = parts.first.map(String.init), kind == "prepare" || kind == "appeared" else { continue }
        var file = ""
        var fields: [String: Double] = [:]
        for part in parts.dropFirst() {
            let kv = part.split(separator: "=", maxSplits: 1).map(String.init)
            guard kv.count == 2 else { continue }
            if kv[0] == "file" { file = kv[1] } else if let v = Double(kv[1]) {
                fields[kind == "appeared" ? "appearedMs" : kv[0]] = v
            }
        }
        guard !file.isEmpty else { continue }
        byFile[file, default: [:]].merge(fields) { _, new in new }
    }
    return byFile
}

func analyze(frames: [Frame], t0: Double, park: [UInt8]?) -> (firstContentMs: Double?, completeMs: Double?, finalInk: Double, note: String) {
    let after = frames.filter { $0.t >= t0 }
    guard let final = after.last else { return (nil, nil, 0, "no frames after request") }
    let finalInk = inkFraction(final.luma)
    // A frame counts as "content" once it has visible ink and no longer looks like the parked frame.
    var first: Double?
    for f in after {
        let differsFromPark = park.map { diffFraction($0, f.luma) > 0.01 } ?? true
        if differsFromPark && inkFraction(f.luma) > 0.004 {
            first = (f.t - t0) * 1000
            break
        }
    }
    // Visually complete: earliest frame from which every later frame matches the final frame.
    var completeIdx = after.count - 1
    var i = after.count - 1
    while i >= 0 {
        if diffFraction(after[i].luma, final.luma) <= 0.003 { completeIdx = i; i -= 1 } else { break }
    }
    let complete = (after[completeIdx].t - t0) * 1000
    return (first, complete, finalInk, "")
}

// MARK: - Bench driver

@MainActor
final class Bench: NSObject, NSApplicationDelegate, QLPreviewPanelDataSource {
    let opts: Options
    var currentURL: URL
    let recorder = PanelRecorder()
    var out: FileHandle?
    var results: [SampleResult] = []

    init(opts: Options) {
        self.opts = opts
        self.currentURL = URL(fileURLWithPath: opts.parkFile)
    }

    // Responder-chain control of the shared panel (NSApp forwards to its delegate).
    override func acceptsPreviewPanelControl(_ panel: QLPreviewPanel!) -> Bool { true }
    override func beginPreviewPanelControl(_ panel: QLPreviewPanel!) { panel.dataSource = self }
    override func endPreviewPanelControl(_ panel: QLPreviewPanel!) {}

    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int { 1 }
    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { currentURL as NSURL }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { @MainActor in
            await self.runAll()
            NSApp.terminate(nil)
        }
    }

    func show(_ url: URL) {
        currentURL = url
        guard let panel = QLPreviewPanel.shared() else { return }
        panel.dataSource = self
        panel.reloadData()
        panel.refreshCurrentPreviewItem()
    }

    func sleep(ms: Double) async { try? await Task.sleep(nanoseconds: UInt64(ms * 1_000_000)) }

    /// Waits until the panel has not visibly changed for `settleMs` (or the timeout passes).
    /// With `requireContent`, a blank/loading panel never counts as settled: a previewer can sit
    /// on an empty frame for longer than `settleMs` while it is still working.
    func waitForSettle(since t0: Double, requireContent: Bool = false) async {
        let deadline = t0 + opts.timeoutMs / 1000
        while hostNowSeconds() < deadline {
            await sleep(ms: 50)
            let last = recorder.latestFrameTime() ?? t0
            guard last > t0, hostNowSeconds() - last >= opts.settleMs / 1000 else { continue }
            if !requireContent || recorder.latestHasContent() { return }
        }
    }

    func killExtensions() async {
        for name in opts.extensionProcessNames { run("/usr/bin/pkill", ["-9", "-x", name]) }
        for _ in 0..<40 where !runningExtensions(opts.extensionProcessNames).isEmpty { await sleep(ms: 50) }
    }

    func runAll() async {
        let runStart = Date()
        FileManager.default.createFile(atPath: opts.outPath, contents: nil)
        out = FileHandle(forWritingAtPath: opts.outPath)
        NSApp.activate(ignoringOtherApps: true)
        guard let panel = QLPreviewPanel.shared() else { log("no QLPreviewPanel"); return }
        show(URL(fileURLWithPath: opts.parkFile))
        panel.setFrame(NSRect(x: 120, y: 120, width: 900, height: 760), display: true)
        panel.makeKeyAndOrderFront(nil)
        await sleep(ms: 1200)
        do {
            try await recorder.start(windowID: CGWindowID(panel.windowNumber))
        } catch {
            log("capture start failed: \(error.localizedDescription)")
            return
        }
        await sleep(ms: 400)

        if !opts.warmupFile.isEmpty {
            // Unrecorded preview so "warm" samples start with a live extension process.
            show(URL(fileURLWithPath: opts.warmupFile))
            await waitForSettle(since: hostNowSeconds(), requireContent: true)
            _ = recorder.drain()
        }

        for file in opts.files {
            for mode in opts.modes {
                await sample(file: file, mode: mode, panel: panel)
            }
        }
        await recorder.stop()
        panel.orderOut(nil)

        // Attach the extension's own phase timings (Kern only; other previewers log nothing).
        let phases = kernPhaseLog(since: runStart)
        let enc = JSONEncoder()
        enc.outputFormatting = [.sortedKeys]
        for var r in results {
            r.phases = phases[r.file]
            if let d = try? enc.encode(r) {
                out?.write(d)
                out?.write("\n".data(using: .utf8)!)
            }
        }
        try? out?.close()
    }

    func sample(file: String, mode: String, panel: QLPreviewPanel) async {
        let url = URL(fileURLWithPath: file)
        // Park on the neutral item and let it settle so every sample starts from the same frame.
        show(URL(fileURLWithPath: opts.parkFile))
        let parkStart = hostNowSeconds()
        await waitForSettle(since: parkStart - 1)
        await sleep(ms: 300)
        if mode == "cold" {
            await killExtensions()
            await sleep(ms: 300)
        }
        let parkFrames = recorder.drain()
        let park = parkFrames.last?.luma
        let before = runningExtensions(opts.extensionProcessNames)

        let t0 = hostNowSeconds()
        show(url)
        await waitForSettle(since: t0, requireContent: true)
        let frames = recorder.drain()
        let servedBy = runningExtensions(opts.extensionProcessNames)

        let a = analyze(frames: frames, t0: t0, park: park)
        if !opts.dumpDir.isEmpty, let last = frames.last {
            writePNG(last, to: "\(opts.dumpDir)/\(opts.label)-\(mode)-\(url.deletingPathExtension().lastPathComponent).png")
        }
        let bytes = (try? FileManager.default.attributesOfItem(atPath: file)[.size] as? Int) ?? 0
        let ok = a.firstContentMs != nil && a.finalInk > 0.004
        let r = SampleResult(
            previewer: opts.label, file: url.lastPathComponent, bytes: bytes, mode: mode,
            extensionRunningBefore: before, servedBy: servedBy,
            firstContentMs: a.firstContentMs.map { ($0 * 10).rounded() / 10 },
            visuallyCompleteMs: a.completeMs.map { ($0 * 10).rounded() / 10 },
            finalInk: (a.finalInk * 10_000).rounded() / 10_000,
            frames: frames.filter { $0.t >= t0 }.count, ok: ok, note: a.note
        )
        results.append(r)
        log(String(format: "%@ %@ %@ first=%@ complete=%@ served=%@",
                   opts.label, mode, url.lastPathComponent,
                   a.firstContentMs.map { String(format: "%.0fms", $0) } ?? "-",
                   a.completeMs.map { String(format: "%.0fms", $0) } ?? "-",
                   servedBy.joined(separator: ",")))
    }
}

let opts = Options.parse()
guard !opts.files.isEmpty, !opts.parkFile.isEmpty, !opts.outPath.isEmpty else {
    log("usage: quicklook-bench --label NAME --park park.txt --out samples.jsonl [--mode cold|warm]... files...")
    exit(2)
}
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let bench = MainActor.assumeIsolated { Bench(opts: opts) }
app.delegate = bench
app.run()
