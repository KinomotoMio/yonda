import AppKit
import SwiftUI
import YondaCore
import YondaHostKit
import YondaHostUI
import YondaSupport
import YondaViewerKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let session: Session
    let shown: Shown
    let sharing = HostService()
    let calls = Calls()
    let settings = SettingsPlace()
    private var condition: Condition?

    override init() {
        session = Session()
        shown = Shown(session: session)
        super.init()
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        // Windows that are to be seen beside each other, and that take the shape of what is in them.
        NSWindow.allowsAutomaticWindowTabbing = false
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        sharing.restore()
        calls.localWindows = { name in
            do {
                return try await LocalWindow.matching(name).map { window in
                    WindowSource(id: window.id, title: window.title) { try await window.capture() }
                }
            } catch {
                guard !ScreenWindowProvider.canSeeTheScreen else { throw error }
                throw YondaError.Failed(message: String(localized: "Allow Yonda to record the screen in Privacy & Security to share a window picture."))
            }
        }
        calls.follow(session)
        calls.start()
        condition = Condition(sharing: sharing, calls: calls, report: .opened(directory: nil))
        condition?.start()
        if let host = Arguments().value("--host") { session.connect(to: host) } else { session.restore() }
    }

    /// Without a window the app stays in the menu bar: an agent may call at any time.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationWillTerminate(_ notification: Notification) {
        condition?.withdraw()
        session.disconnect(andWait: true)
        sharing.stop()
    }
}

struct YondaApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    private let windowID = "main"
    /// Started by an agent's call rather than by the person, who gets a notification and not
    /// a window they did not ask for.
    private let isCalled = Arguments().has("--called")

    /// The settings are opened by whoever calls this, which only a view can do.
    private func turnToSharing() { delegate.settings.part = .sharing }

    var body: some Scene {
        ViewerWindow(id: windowID, session: delegate.session, shown: delegate.shown, calls: delegate.calls) {
            SharingButton(sharing: delegate.sharing, turnToSharing: turnToSharing)
        }
        .defaultLaunchBehavior(isCalled ? .suppressed : .automatic)

        PageWindow(shown: delegate.shown, main: windowID)

        RemoteWindows(shown: delegate.shown, main: windowID, calls: delegate.calls)

        CallWindow(calls: delegate.calls)

        Settings {
            SettingsTabs(place: delegate.settings, calls: delegate.calls, sharing: delegate.sharing)
        }

        MenuBarExtra {
            CallMenu(calls: delegate.calls)
            Divider()
            ConnectionMenu(session: delegate.session)
            Divider()
            SharingMenu(sharing: delegate.sharing, windowID: windowID, turnToSharing: turnToSharing) {
                NSApp.terminate(nil)
            }
        } label: {
            CallMenuLabel(calls: delegate.calls, windowID: windowID)
        }
    }
}
