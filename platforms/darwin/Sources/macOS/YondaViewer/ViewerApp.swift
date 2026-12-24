import AppKit
import SwiftUI
import YondaSupport
import YondaViewerKit

// Only the viewing half of Yonda: lists another Mac's windows, shows one, and sends back
// what you do to it.
//
//   YondaViewer [--host <host>] [--ssh-arg <arg>]... [--remote-yonda <path>]
//   YondaViewer --probe --host <host> ...   no window: check that a stream arrives and decodes

@main
enum Launcher {
    static func main() {
        let arguments = Arguments()
        if arguments.has("--probe") { ProbeCommand.run(arguments) }
        ViewerApp.main()
    }
}

@MainActor
final class ViewerDelegate: NSObject, NSApplicationDelegate {
    let session: Session
    let shown: Shown

    override init() {
        session = Session()
        shown = Shown(session: session)
        super.init()
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        NSWindow.allowsAutomaticWindowTabbing = false
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // Started as a bare program rather than from an app bundle, it still gets a window.
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
        if let host = Arguments().value("--host") { session.connect(to: host) }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationWillTerminate(_ notification: Notification) {
        session.disconnect(andWait: true)
    }
}

struct ViewerApp: App {
    @NSApplicationDelegateAdaptor(ViewerDelegate.self) private var delegate

    var body: some Scene {
        ViewerWindow(id: "main", session: delegate.session, shown: delegate.shown)

        PageWindow(shown: delegate.shown, main: "main")

        RemoteWindows(shown: delegate.shown, main: "main")

        Settings {
            ViewingSettings()
        }
    }
}
