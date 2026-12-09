import AppKit
import XCTest
@testable import KernTextKit

/// Read-only editor mode used by the Quick Look (Finder spacebar) preview extension, plus the
/// helpers the extension shares with the app (text decoding, preference mirroring).
final class QuickLookPreviewTests: XCTestCase {

    // MARK: - Read-only editor mode

    @MainActor
    func testReadOnlyPreviewRendersButDisablesEditingUndoAndSpellcheck() {
        let vc = makePreviewController()
        vc.stringValue = "# Title\n\nSome *styled* text.\n"
        let textView = vc.textViewForTesting()

        XCTAssertTrue(textView.string.contains("Title"), "Preview should render the document")
        XCTAssertFalse(textView.string.contains("# Title"), "Preview should render WYSIWYG, not raw markdown")
        XCTAssertFalse(textView.isEditable)
        XCTAssertTrue(textView.isSelectable, "Preview text should stay selectable for copy")
        XCTAssertFalse(textView.allowsUndo)
        XCTAssertFalse(textView.isContinuousSpellCheckingEnabled)
        XCTAssertFalse(textView.isAutomaticSpellingCorrectionEnabled)

        // Moving the selection into and out of a code block must not re-enable spell checking.
        vc.stringValue = "Intro\n\n```swift\nlet x = 1\n```\n\nOutro\n"
        let ns = textView.string as NSString
        for needle in ["let x", "Outro", "Intro"] {
            let loc = ns.range(of: needle).location
            XCTAssertNotEqual(loc, NSNotFound)
            textView.setSelectedRange(NSRange(location: loc, length: 0))
            pumpRunLoop()
            XCTAssertFalse(textView.isContinuousSpellCheckingEnabled, "spell check re-enabled at \(needle)")
        }
    }

    @MainActor
    func testEditableEditorStillEditableByDefault() {
        let vc = NativeEditorViewController()
        _ = vc.view
        XCTAssertFalse(vc.isReadOnlyPreview)
        XCTAssertTrue(vc.textViewForTesting().isEditable)
    }

    @MainActor
    func testReadOnlyPreviewHidesHeadingOutlineEvenWhenPreferenceIsOn() {
        withDefault("nativeEditor.headingOutlineVisible", true) {
            let markdown = "# One\n\n## Two\n\n### Three\n"

            let editor = NativeEditorViewController()
            let editorWindow = hostInWindow(editor)
            editor.stringValue = markdown
            let editorOutline = findSubview("NativeEditor.HeadingOutline", in: editor.view)
            XCTAssertTrue(
                waitUntil { editorOutline?.isHidden == false },
                "Control: the normal editor shows the outline when the preference is on"
            )

            let preview = makePreviewController()
            let previewWindow = hostInWindow(preview)
            preview.stringValue = markdown
            let previewOutline = findSubview("NativeEditor.HeadingOutline", in: preview.view)
            XCTAssertNotNil(previewOutline)
            pumpRunLoop(seconds: 0.5)
            // NSSplitView may un-hide a collapsed pane during layout; what matters is that it takes no space.
            let outlineInvisible = previewOutline.map { $0.isHidden || $0.frame.width < 1 } ?? false
            XCTAssertTrue(
                outlineInvisible,
                "Preview must never show the outline sidebar (hidden=\(String(describing: previewOutline?.isHidden)), frame=\(String(describing: previewOutline?.frame)))"
            )

            editorWindow.close()
            previewWindow.close()
        }
    }

    @MainActor
    func testReadOnlyPreviewIgnoresCheckboxToggles() {
        let markdown = "- [ ] first task\n- [x] second task\n"

        // Control: in the editor, toggling some character position changes the document.
        let editor = NativeEditorViewController()
        _ = editor.view
        editor.stringValue = markdown
        let editorBefore = editor.attributedTextForTesting().copy() as! NSAttributedString
        var editorChanged = false
        for index in 0..<editorBefore.length {
            editor.nativeTextViewToggleCheckbox(at: index)
            if !editor.attributedTextForTesting().isEqual(to: editorBefore) {
                editorChanged = true
                break
            }
        }
        XCTAssertTrue(editorChanged, "Control: a checkbox toggle should change the editor document")

        let preview = makePreviewController()
        preview.stringValue = markdown
        let before = preview.attributedTextForTesting().copy() as! NSAttributedString
        for index in 0..<before.length {
            preview.nativeTextViewToggleCheckbox(at: index)
        }
        pumpRunLoop()
        XCTAssertTrue(preview.attributedTextForTesting().isEqual(to: before), "Preview must not toggle checkboxes")
    }

    @MainActor
    func testReadOnlyPreviewDoesNotRevealHybridSyntaxAtCaret() {
        withDefault(NativeEditorSyntaxVisibilityMode.userDefaultsKey, NativeEditorSyntaxVisibilityMode.hybrid.rawValue) {
            let preview = makePreviewController()
            let window = hostInWindow(preview)
            preview.stringValue = "This is **bold** text.\n"
            let textView = preview.textViewForTesting()
            let loc = (textView.string as NSString).range(of: "bold").location
            XCTAssertNotEqual(loc, NSNotFound)
            textView.setSelectedRange(NSRange(location: loc + 1, length: 0))
            pumpRunLoop(seconds: 0.2)
            XCTAssertFalse(textView.string.contains("**bold**"), "Preview must not expand markdown syntax at the caret")
            window.close()
        }
    }

    @MainActor
    func testReadOnlyPreviewSkipsHeadingOutlineScan() {
        let markdown = "# One\n\n## Two\n\n### Three\n"

        let editor = NativeEditorViewController()
        _ = editor.view
        editor.stringValue = markdown
        XCTAssertTrue(waitUntil { !editor.headingOutlineEntriesForTesting().isEmpty }, "Control: editor indexes headings")

        let preview = makePreviewController()
        preview.stringValue = markdown
        pumpRunLoop(seconds: 0.3)
        XCTAssertTrue(preview.headingOutlineEntriesForTesting().isEmpty, "Preview should not scan headings for a hidden sidebar")
    }

    // MARK: - Staged open in preview

    @MainActor
    func testReadOnlyPreviewStagesMidSizeDocumentsThenCompletes() {
        // Above the preview staging threshold but well below the editor's.
        let markdown = Self.midSizeMarkdown(targetChars: NativeEditorViewController.previewStagedOpenCharThreshold + 40_000)
        XCTAssertLessThan(markdown.utf16.count, 250_000)

        let editor = NativeEditorViewController()
        _ = editor.view
        editor.stringValue = markdown
        let full = editor.textViewForTesting().string
        XCTAssertTrue(full.contains("Closing paragraph"), "Control: editor renders the whole mid-size document at once")

        let preview = makePreviewController()
        let window = hostInWindow(preview)
        preview.stringValue = markdown
        let initial = preview.textViewForTesting().string
        XCTAssertTrue(initial.hasPrefix("Section 0"), "Preview shows the top of the document first")
        // Staged open: the first screen is rendered, the remainder stays raw markdown until the
        // deferred full render lands, so the initial text is not yet the final rendering.
        XCTAssertNotEqual(initial, full, "Preview should stage the first render")
        XCTAssertTrue(initial.contains("## Section"), "Unrendered remainder is still raw markdown")
        XCTAssertFalse(full.contains("## Section"), "Control: full rendering hides heading markers")

        XCTAssertTrue(
            waitUntil(timeout: 10) { preview.textViewForTesting().string == full },
            "Preview should complete to the same full rendering as the editor"
        )
        window.close()
    }

    @MainActor
    func testReadOnlyPreviewRendersSmallDocumentsInOnePass() {
        let markdown = Self.midSizeMarkdown(targetChars: NativeEditorViewController.previewStagedOpenCharThreshold / 2)
        let preview = makePreviewController()
        preview.stringValue = markdown
        XCTAssertTrue(preview.textViewForTesting().string.contains("Closing paragraph"))
    }

    private static func midSizeMarkdown(targetChars: Int) -> String {
        var parts: [String] = []
        var count = 0
        var i = 0
        while count < targetChars {
            let block = "## Section \(i)\n\nParagraph \(i) with **bold**, *italic* and `code` spans. Lorem ipsum dolor sit amet, consectetur adipiscing elit.\n\n- item a\n- item b\n\n"
            parts.append(block)
            count += block.utf16.count
            i += 1
        }
        parts[0] = parts[0].replacingOccurrences(of: "## Section 0", with: "Section 0")
        parts.append("Closing paragraph.\n")
        return parts.joined()
    }

    // MARK: - Shared text decoding

    func testDecodeMarkdownTextHandlesUTF8UTF16AndLatin1() throws {
        XCTAssertEqual(try EditorDocument.decodeMarkdownText(from: Data("# Héllo ✓".utf8)), "# Héllo ✓")

        var utf16 = Data([0xFF, 0xFE])
        utf16.append("# Hi".data(using: .utf16LittleEndian)!)
        XCTAssertEqual(try EditorDocument.decodeMarkdownText(from: utf16), "# Hi")

        // 0xE9 alone is invalid UTF-8; Latin-1 fallback maps it to "é".
        XCTAssertEqual(try EditorDocument.decodeMarkdownText(from: Data([0x63, 0x61, 0x66, 0xE9])), "café")
    }

    // MARK: - Preference mirroring (extension)

    func testPreviewDefaultsMirrorEditorKeysOnly() {
        let mirrored = KernPreviewPreferences.previewDefaults(fromAppValues: [
            "nativeEditor.themeMode": "kernGraphite",
            "nativeEditor.fontSize": 16,
            "nativeEditor.readableWidthMode": "centered",
            "AppleLanguages": ["en"],
            "NSWindow Frame KernEditorWindow": "0 0 800 600",
        ])
        XCTAssertEqual(mirrored["nativeEditor.themeMode"] as? String, "kernGraphite")
        XCTAssertEqual(mirrored["nativeEditor.fontSize"] as? Int, 16)
        XCTAssertEqual(mirrored["nativeEditor.readableWidthMode"] as? String, "centered")
        XCTAssertNil(mirrored["AppleLanguages"])
        XCTAssertNil(mirrored["NSWindow Frame KernEditorWindow"])
    }

    func testPreviewDefaultsForceOffSubprocessNetworkAndSidebarFeatures() {
        let mirrored = KernPreviewPreferences.previewDefaults(fromAppValues: [
            "nativeEditor.mermaidRenderMode": "officialExternal",
            "nativeEditor.officialMermaidRendererCommand": "/opt/homebrew/bin/npx -y @mermaid-js/mermaid-cli",
            "nativeEditor.officialMermaidUseNPX": true,
            "nativeEditor.remoteImageLoadingEnabled": true,
            "nativeEditor.headingOutlineVisible": true,
        ])
        XCTAssertEqual(mirrored["nativeEditor.mermaidRenderMode"] as? String, "rich")
        XCTAssertNil(mirrored["nativeEditor.officialMermaidRendererCommand"])
        XCTAssertNil(mirrored["nativeEditor.officialMermaidUseNPX"])
        XCTAssertEqual(mirrored["nativeEditor.remoteImageLoadingEnabled"] as? Bool, false)
        XCTAssertEqual(mirrored["nativeEditor.headingOutlineVisible"] as? Bool, false)
    }

    func testPreviewDefaultsKeepNonOfficialMermaidModes() {
        for mode in ["rich", "ascii", "auto"] {
            let mirrored = KernPreviewPreferences.previewDefaults(fromAppValues: ["nativeEditor.mermaidRenderMode": mode])
            XCTAssertEqual(mirrored["nativeEditor.mermaidRenderMode"] as? String, mode)
        }
    }

    func testPreviewDefaultsWithNoAppPreferences() {
        let mirrored = KernPreviewPreferences.previewDefaults(fromAppValues: [:])
        XCTAssertEqual(mirrored["nativeEditor.remoteImageLoadingEnabled"] as? Bool, false)
        XCTAssertEqual(mirrored["nativeEditor.headingOutlineVisible"] as? Bool, false)
        XCTAssertEqual(mirrored.count, 2)
    }

    // MARK: - Helpers

    @MainActor
    private func makePreviewController() -> NativeEditorViewController {
        let vc = NativeEditorViewController()
        vc.isReadOnlyPreview = true
        _ = vc.view
        return vc
    }

    @MainActor
    private func hostInWindow(_ vc: NSViewController, size: NSSize = NSSize(width: 900, height: 600)) -> NSWindow {
        let rect = NSRect(origin: .zero, size: size)
        let window = NSWindow(contentRect: rect, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = vc
        window.setFrame(rect, display: true)
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    @MainActor
    private func findSubview(_ id: String, in view: NSView) -> NSView? {
        if view.accessibilityIdentifier() == id { return view }
        for sub in view.subviews {
            if let found = findSubview(id, in: sub) { return found }
        }
        return nil
    }

    @MainActor
    private func waitUntil(timeout: TimeInterval = 1.5, _ condition: () -> Bool) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if condition() { return true }
            RunLoop.current.run(until: Date().addingTimeInterval(0.01))
        }
        return condition()
    }

    @MainActor
    private func pumpRunLoop(seconds: TimeInterval = 0.05) {
        RunLoop.current.run(until: Date().addingTimeInterval(seconds))
    }

    private func withDefault(_ key: String, _ value: Any, _ body: () -> Void) {
        let defaults = UserDefaults.standard
        let previous = defaults.object(forKey: key)
        defaults.set(value, forKey: key)
        defer {
            if let previous {
                defaults.set(previous, forKey: key)
            } else {
                defaults.removeObject(forKey: key)
            }
        }
        body()
    }
}
