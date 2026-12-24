import AppKit
import YondaCore

/// The applications on this Mac: finding the one an agent runs in or names, and going there.
@MainActor
enum Applications {
    /// What the system knows the one in front by.
    static var inFront: String? { NSWorkspace.shared.frontmostApplication?.bundleIdentifier }

    static func find(bundle: String?, pid: UInt32? = nil) -> URL? {
        guard let bundle else { return nil }
        // There may be two copies of it, and one of them has the window.
        let running = pid.flatMap { NSRunningApplication(processIdentifier: pid_t(bitPattern: $0)) }
        if let running, running.bundleIdentifier == bundle, let place = running.bundleURL { return place }
        return NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first?.bundleURL
            ?? NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundle)
    }

    /// By the name people know it by, or by its identifier.
    static func find(named name: String) -> URL? {
        func isIt(_ other: String?) -> Bool { other?.caseInsensitiveCompare(name) == .orderedSame }
        let running = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular }
        if let found = running.first(where: { isIt($0.localizedName) || isIt($0.bundleURL?.deletingPathExtension().lastPathComponent) }) {
            return found.bundleURL
        }
        return installed(name) ?? find(bundle: name)
    }

    /// One in the usual places. The name comes from elsewhere, and is not to lead out of them.
    static func installed(_ name: String) -> URL? {
        guard !name.contains("/"), !name.hasPrefix(".") else { return nil }
        let places = [
            "/Applications", NSHomeDirectory() + "/Applications", "/System/Applications", "/System/Applications/Utilities",
            "/System/Library/CoreServices", "/Applications/Xcode.app/Contents/Developer/Applications",
        ]
        return places.map { URL(filePath: "\($0)/\(name).app") }.first { FileManager.default.fileExists(atPath: $0.path) }
    }

    /// Brings it to the front with its windows, and starts it if it does not run.
    static func open(_ place: URL) async throws {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.activates = true
        _ = try await NSWorkspace.shared.openApplication(at: place, configuration: configuration)
    }

    /// A link gets the icon of what it leads to, without the arrow: Safari is one in the
    /// Applications folder.
    static func icon(of place: URL?) -> NSImage? {
        place.map { NSWorkspace.shared.icon(forFile: $0.resolvingSymlinksInPath().path) }
    }

    /// Of the one a window of another Mac belongs to, if this Mac has the same. Its identifier
    /// is the same in every language, and its name need not be that of its file.
    static func icon(for window: WindowInfo, find: @MainActor (String?) -> URL? = { find(bundle: $0) }) -> NSImage? {
        icon(of: find(window.bundle) ?? installed(window.app))
    }

    /// Of the one an agent names. For one on another Mac, this Mac may have the same.
    static func icon(of name: String, for asked: Asked) -> NSImage? {
        icon(of: asked.host == nil ? find(named: name) : installed(name))
    }
}
