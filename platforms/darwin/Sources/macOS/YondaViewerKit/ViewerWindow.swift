import SwiftUI

/// Both macOS viewers use one window and command set. The enclosing app
/// owns the session and can add controls below the list of windows.
package struct ViewerWindow<Footer: View>: Scene {
    private let id: String
    private let session: Session
    private let calls: Calls?
    private let footer: Footer

    /// `calls` are listed above the windows, by an app that is told of them.
    package init(id: String, session: Session, calls: Calls? = nil, @ViewBuilder sidebarFooter: () -> Footer = { EmptyView() }) {
        self.id = id
        self.session = session
        self.calls = calls
        self.footer = sidebarFooter()
    }

    package var body: some Scene {
        Window("Yonda", id: id) {
            ViewerView(session: session, calls: calls) { footer }
                .frame(minWidth: 760, minHeight: 480)
        }
        .defaultSize(width: 1180, height: 760)
        .commands { ViewerCommands(session: session) }
    }
}

/// Menu commands for the viewer. While the host's window has the keyboard, shortcuts go to
/// the host instead, so these are reached from the menu bar then.
public struct ViewerCommands: Commands {
    private let session: Session
    @AppStorage("showStreamStats") private var showStats = false

    public init(session: Session) {
        self.session = session
    }

    public var body: some Commands {
        CommandMenu("Connection") {
            Button("Refresh Windows", action: session.refresh)
                .keyboardShortcut("r")
                .disabled(session.phase != .connected)
            Button("Stop Viewing Window", action: session.closeWindow)
                .disabled(session.openWindow == nil)
            Toggle("Keep Stream Statistics in the Toolbar", isOn: $showStats)
            Divider()
            Button("Disconnect", action: { session.disconnect() })
                .disabled(session.phase == .idle)
        }
    }
}
