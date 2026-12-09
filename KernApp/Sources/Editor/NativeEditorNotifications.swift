import Foundation

extension Notification.Name {
    /// Posted when editor preferences change. Lives with the editor sources so that
    /// non-app hosts (such as the Quick Look preview extension) can compile the editor.
    static let nativeEditorPreferencesDidChange = Notification.Name("NativeEditorPreferencesDidChange")
}
