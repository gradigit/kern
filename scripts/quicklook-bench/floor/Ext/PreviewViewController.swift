import AppKit
import Darwin
import OSLog
import QuickLookUI

/// Floor measurement: the least a view-based Quick Look extension can do.
/// Reads the file and shows its first line in a label. Logs the same timing fields as Kern's.
final class PreviewViewController: NSViewController, QLPreviewingController {
    private static let logger = Logger(subsystem: "com.gradigit.kern.quicklook", category: "timing")
    @MainActor private static var hasPrepared = false
    @MainActor private static var loadViewTiming: (Double, Double)?
    private let label = NSTextField(labelWithString: "")
    private var prepareStart: TimeInterval?
    private var fileName = ""

    override var nibName: NSNib.Name? { nil }

    override func loadView() {
        let t0 = ProcessInfo.processInfo.systemUptime
        let since = Self.msSinceProcessStart()
        let v = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 700))
        label.font = .systemFont(ofSize: 28, weight: .bold)
        label.frame = NSRect(x: 40, y: 560, width: 820, height: 60)
        label.autoresizingMask = [.width, .minYMargin]
        v.addSubview(label)
        view = v
        preferredContentSize = NSSize(width: 900, height: 700)
        if Self.loadViewTiming == nil { Self.loadViewTiming = (since, (ProcessInfo.processInfo.systemUptime - t0) * 1000) }
    }

    func preparePreviewOfFile(at url: URL) async throws {
        let start = ProcessInfo.processInfo.systemUptime
        let since = Self.msSinceProcessStart()
        let first = !Self.hasPrepared
        Self.hasPrepared = true
        prepareStart = start
        fileName = url.lastPathComponent
        let data = try Data(contentsOf: url, options: [.mappedIfSafe])
        let text = String(decoding: data.prefix(400), as: UTF8.self)
        let read = ProcessInfo.processInfo.systemUptime
        _ = view
        label.stringValue = text.split(separator: "\n").first.map(String.init) ?? "(empty)"
        let end = ProcessInfo.processInfo.systemUptime
        Self.logger.log("prepare file=\(self.fileName, privacy: .public) bytes=\(data.count, privacy: .public) firstInProcess=\(first ? 1 : 0, privacy: .public) processStartToLoadViewMs=\(first ? (Self.loadViewTiming?.0 ?? -1) : -1, format: .fixed(precision: 1), privacy: .public) loadViewMs=\(first ? (Self.loadViewTiming?.1 ?? -1) : -1, format: .fixed(precision: 2), privacy: .public) processStartToPrepareMs=\(since, format: .fixed(precision: 1), privacy: .public) readMs=\((read - start) * 1000, format: .fixed(precision: 2), privacy: .public) viewMs=0 renderMs=\((end - read) * 1000, format: .fixed(precision: 2), privacy: .public) totalMs=\((end - start) * 1000, format: .fixed(precision: 2), privacy: .public)")
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard let s = prepareStart else { return }
        Self.logger.log("appeared file=\(self.fileName, privacy: .public) sincePrepareStartMs=\((ProcessInfo.processInfo.systemUptime - s) * 1000, format: .fixed(precision: 2), privacy: .public)")
    }

    private static func msSinceProcessStart() -> Double {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0 else { return -1 }
        let st = info.kp_proc.p_un.__p_starttime
        return (Date().timeIntervalSince1970 - (Double(st.tv_sec) + Double(st.tv_usec) / 1e6)) * 1000
    }
}
