import AppKit
import Darwin
import OSLog
import QuickLookUI

/// Quick Look (Finder spacebar) preview for Markdown files, rendered by Kern's native
/// TextKit editor in read-only mode. No WebView is involved.
///
/// Timing lines (subsystem `com.gradigit.kern.quicklook`, category `timing`) are read by
/// `scripts/quicklook-bench` to split a preview's latency into launch / read / render / appear.
final class PreviewViewController: NSViewController, QLPreviewingController {
    private static let logger = Logger(subsystem: "com.gradigit.kern.quicklook", category: "timing")
    /// First preview in this extension process (a cold launch) vs. a reused process.
    @MainActor private static var hasPreparedInProcess = false
    /// Process start -> loadView start, and loadView's own duration (first view in the process).
    @MainActor private static var loadViewTiming: (startMs: Double, durationMs: Double)?

    private let editor = NativeEditorViewController()
    private var prepareStartUptime: TimeInterval?
    private var previewedFileName = ""

    override var nibName: NSNib.Name? { nil }

    override func loadView() {
        let loadStart = ProcessInfo.processInfo.systemUptime
        let sinceProcessStart = Self.millisecondsSinceProcessStart() ?? -1
        defer {
            if Self.loadViewTiming == nil {
                Self.loadViewTiming = (sinceProcessStart, (ProcessInfo.processInfo.systemUptime - loadStart) * 1000)
            }
        }
        KernPreviewPreferences.mirrorKernAppPreferences()
        editor.isReadOnlyPreview = true

        let container = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 700))
        container.autoresizesSubviews = true
        addChild(editor)
        editor.view.frame = container.bounds
        editor.view.autoresizingMask = [.width, .height]
        container.addSubview(editor.view)
        view = container
        preferredContentSize = NSSize(width: 900, height: 700)
    }

    func preparePreviewOfFile(at url: URL) async throws {
        let start = ProcessInfo.processInfo.systemUptime
        let sinceProcessStartMs = Self.millisecondsSinceProcessStart()
        let firstInProcess = !Self.hasPreparedInProcess
        Self.hasPreparedInProcess = true
        prepareStartUptime = start
        previewedFileName = url.lastPathComponent

        let data = try Data(contentsOf: url, options: [.mappedIfSafe])
        let markdown = try EditorDocument.decodeMarkdownText(from: data)
        let decodedUptime = ProcessInfo.processInfo.systemUptime

        _ = view
        let viewReadyUptime = ProcessInfo.processInfo.systemUptime
        editor.documentURL = url
        editor.stringValue = markdown

        let end = ProcessInfo.processInfo.systemUptime
        Self.logger.log(
            "prepare file=\(self.previewedFileName, privacy: .public) bytes=\(data.count, privacy: .public) firstInProcess=\(firstInProcess ? 1 : 0, privacy: .public) processStartToLoadViewMs=\(firstInProcess ? (Self.loadViewTiming?.startMs ?? -1) : -1, format: .fixed(precision: 1), privacy: .public) loadViewMs=\(firstInProcess ? (Self.loadViewTiming?.durationMs ?? -1) : -1, format: .fixed(precision: 2), privacy: .public) processStartToPrepareMs=\(sinceProcessStartMs ?? -1, format: .fixed(precision: 1), privacy: .public) readMs=\((decodedUptime - start) * 1000, format: .fixed(precision: 2), privacy: .public) viewMs=\((viewReadyUptime - decodedUptime) * 1000, format: .fixed(precision: 2), privacy: .public) renderMs=\((end - viewReadyUptime) * 1000, format: .fixed(precision: 2), privacy: .public) totalMs=\((end - start) * 1000, format: .fixed(precision: 2), privacy: .public)"
        )
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard let start = prepareStartUptime else { return }
        let elapsed = (ProcessInfo.processInfo.systemUptime - start) * 1000
        Self.logger.log(
            "appeared file=\(self.previewedFileName, privacy: .public) sincePrepareStartMs=\(elapsed, format: .fixed(precision: 2), privacy: .public)"
        )
    }

    /// Wall-clock time since this extension process was launched, from the kernel's process table.
    private static func millisecondsSinceProcessStart() -> Double? {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0 else { return nil }
        let started = info.kp_proc.p_un.__p_starttime
        let startSeconds = Double(started.tv_sec) + Double(started.tv_usec) / 1_000_000
        return (Date().timeIntervalSince1970 - startSeconds) * 1000
    }
}
