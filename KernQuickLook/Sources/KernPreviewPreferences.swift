import Foundation

/// Mirrors the Kern app's display preferences into this extension's registration domain,
/// so previews use the same theme, font, width and rendering options as the editor.
///
/// Values go into the volatile registration domain, so nothing is written to disk and the
/// app's own preferences are never modified. Settings that would need subprocesses or network
/// access (official Mermaid CLI renderer, remote images) are forced off: the extension is
/// sandboxed and a preview must never spawn tools or fetch URLs.
enum KernPreviewPreferences {
    static let appDefaultsSuiteName = "com.gradigit.kern"
    private static let mirroredKeyPrefix = "nativeEditor."
    private static let excludedKeyPrefixes = ["nativeEditor.officialMermaid"]

    static func mirrorKernAppPreferences(
        from appDefaults: UserDefaults? = UserDefaults(suiteName: appDefaultsSuiteName),
        into target: UserDefaults = .standard
    ) {
        target.register(defaults: previewDefaults(fromAppValues: appDefaults?.dictionaryRepresentation() ?? [:]))
    }

    static func previewDefaults(fromAppValues appValues: [String: Any]) -> [String: Any] {
        var result: [String: Any] = [:]
        for (key, value) in appValues where key.hasPrefix(mirroredKeyPrefix) {
            guard !excludedKeyPrefixes.contains(where: { key.hasPrefix($0) }) else { continue }
            result[key] = value
        }
        if (result["nativeEditor.mermaidRenderMode"] as? String) == "officialExternal" {
            result["nativeEditor.mermaidRenderMode"] = "rich"
        }
        result["nativeEditor.remoteImageLoadingEnabled"] = false
        result["nativeEditor.headingOutlineVisible"] = false
        return result
    }
}
