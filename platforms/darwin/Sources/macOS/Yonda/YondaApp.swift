import AppKit
import SwiftUI
import YondaHostKit
import YondaHostUI
import YondaSupport
import YondaViewerKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let session = Session()
    let sharing = HostService()

    func applicationDidFinishLaunching(_ notification: Notification) {
        sharing.restore()
        if let host = Arguments().value("--host") { session.connect(to: host) }
    }

    /// While this Mac is shared the app has work to do without a window, and stays in the
    /// menu bar. Otherwise closing the window is quitting.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !sharing.isSharing
    }

    func applicationWillTerminate(_ notification: Notification) {
        session.disconnect()
        sharing.stop()
    }
}

struct YondaApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    private let windowID = "main"

    var body: some Scene {
        ViewerWindow(id: windowID, session: delegate.session) {
            SharingFooter(sharing: delegate.sharing)
        }

        Settings {
            TabView {
                Tab("Viewing", systemImage: "play.display") {
                    ViewingSettings()
                }
                Tab("Sharing", systemImage: "rectangle.on.rectangle") {
                    SharingSettings(sharing: delegate.sharing)
                }
            }
        }

        MenuBarExtra("Yonda", systemImage: "rectangle.on.rectangle", isInserted: menuBarItemShown) {
            SharingMenu(sharing: delegate.sharing, windowID: windowID) {
                NSApp.terminate(nil)
            }
        }
    }

    /// The menu bar item is there exactly while this Mac is shared.
    private var menuBarItemShown: Binding<Bool> {
        Binding(get: { delegate.sharing.isSharing }, set: { _ in })
    }
}
