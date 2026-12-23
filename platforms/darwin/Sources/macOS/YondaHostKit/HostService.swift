import AppKit
import ApplicationServices
import Observation
import YondaCore
import YondaSupport

/// Sharing this Mac's windows, as something an app can switch on and off and show the state
/// of. While it is on, other machines that can `ssh` here can list, see and control windows.
@MainActor @Observable
public final class HostService {
    public enum Source: Sendable {
        /// This Mac's real windows.
        case screen
        /// One made-up window, for trying things out. Needs no permissions.
        case testPattern
    }

    public private(set) var isSharing = false
    /// Where clients are joined to this service while it is on.
    public private(set) var socketPath: String?
    /// Why sharing could not be switched on, if it could not.
    public private(set) var problem: String?
    /// Whether macOS lets this app see windows (Screen Recording) and act on them (Accessibility).
    public private(set) var canSeeScreen = ScreenWindowProvider.canSeeTheScreen
    public private(set) var canControl = InputInjector.isAllowed

    /// Whether this Mac stays awake for as long as it is shared. Asleep it cannot be reached.
    public var keepsAwake = UserDefaults.standard.object(forKey: "keepAwakeWhileSharing") as? Bool ?? true {
        didSet {
            UserDefaults.standard.set(keepsAwake, forKey: "keepAwakeWhileSharing")
            stayAwake()
        }
    }
    private var awake: Awake?

    public let source: Source
    private let requestedSocket: String?
    private var server: HostServer?
    private static let wantedKey = "shareThisMac"

    public init(source: Source = .screen, socketPath: String? = nil) {
        self.source = source
        self.requestedSocket = socketPath
    }

    /// Switches sharing back on if it was on when the app last ran.
    public func restore() {
        if UserDefaults.standard.bool(forKey: Self.wantedKey) { start() }
    }

    /// Switches sharing on or off, and remembers the choice for the next launch.
    public func setSharing(_ wanted: Bool) {
        UserDefaults.standard.set(wanted, forKey: Self.wantedKey)
        if wanted { start() } else { stop() }
    }

    public func start() {
        guard server == nil else { return }
        let provider: WindowProvider = source == .testPattern ? TestPatternProvider() : ScreenWindowProvider()
        do {
            let server = try HostServer.start(socketPath: requestedSocket, provider: provider)
            self.server = server
            socketPath = server.socketPath()
            isSharing = true
            problem = nil
            stayAwake()
        } catch {
            problem = message(of: error)
        }
        refreshPermissions()
    }

    /// Disconnects whoever is watching and stops accepting anyone new.
    public func stop() {
        server?.stop()
        server = nil
        socketPath = nil
        isSharing = false
        // Not wanted any more, so that it once failed is no news either.
        problem = nil
        stayAwake()
    }

    private func stayAwake() {
        guard isSharing, keepsAwake, source == .screen else { return awake = nil }
        awake = awake ?? Awake(.system, because: "Yonda is sharing this Mac")
    }

    public func refreshPermissions() {
        canSeeScreen = ScreenWindowProvider.canSeeTheScreen
        canControl = InputInjector.isAllowed
    }

    /// Asks macOS for Screen Recording. It asks only once; after that the person has to switch
    /// it on in System Settings, so that is opened too.
    public func requestScreenRecording() {
        CGRequestScreenCaptureAccess()
        openPrivacySettings("Privacy_ScreenCapture")
        refreshPermissions()
    }

    public func requestAccessibility() {
        let prompt = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
        if !AXIsProcessTrustedWithOptions(prompt) { openPrivacySettings("Privacy_Accessibility") }
        refreshPermissions()
    }

    private func openPrivacySettings(_ pane: String) {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)") {
            NSWorkspace.shared.open(url)
        }
    }
}
