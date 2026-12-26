import AppKit
import ScreenCaptureKit
import YondaCore

/// One local application window for an explicit picture reply. No stream, audio, input,
/// or sharing service is needed. Never substitute a display, even if the app has quit.
@MainActor
package struct LocalWindow {
    package let id: CGWindowID
    package let title: String
    private let process: pid_t
    private let app: String

    private init(_ window: SCWindow, owner: SCRunningApplication) {
        id = window.windowID
        process = owner.processID
        app = owner.bundleIdentifier
        title = window.title.flatMap { $0.isEmpty ? nil : $0 } ?? owner.applicationName
    }

    private static func windows() async throws -> [SCWindow] {
        try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true).windows
    }

    package static func matching(_ name: String) async throws -> [Self] {
        guard !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return [] }
        let windows = try await windows()
        return windows.compactMap { window in
            guard window.windowLayer == 0, window.frame.width > 0, window.frame.height > 0,
                let owner = window.owningApplication, owner.processID != ProcessInfo.processInfo.processIdentifier
            else { return nil }
            let running = NSRunningApplication(processIdentifier: owner.processID)
            let names = [owner.applicationName, owner.bundleIdentifier, running?.localizedName,
                         running?.bundleURL?.deletingPathExtension().lastPathComponent]
            guard names.contains(where: { $0?.caseInsensitiveCompare(name) == .orderedSame }) else { return nil }
            return LocalWindow(window, owner: owner)
        }
    }

    package func capture() async throws -> CGImage {
        guard let window = try await Self.windows().first(where: {
            $0.windowID == id && $0.owningApplication?.processID == process && $0.owningApplication?.bundleIdentifier == app
        }) else { throw YondaError.Failed(message: String(localized: "That window is no longer available.")) }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let options = SCStreamConfiguration()
        options.width = Int(window.frame.width * CGFloat(filter.pointPixelScale))
        options.height = Int(window.frame.height * CGFloat(filter.pointPixelScale))
        options.showsCursor = false
        options.ignoreShadowsSingleWindow = true
        options.includeChildWindows = false
        return try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: options)
    }
}
