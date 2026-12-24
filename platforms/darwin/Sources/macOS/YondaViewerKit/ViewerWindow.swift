import SwiftUI

/// Both macOS viewers use one window and command set. The enclosing app
/// owns the session and what is shown, and can add a control to the toolbar.
package struct ViewerWindow<Accessory: View>: Scene {
    private let id: String
    private let session: Session
    private let shown: Shown
    private let calls: Calls?
    private let accessory: Accessory

    /// `calls` come first in the window of an app that is told of them.
    package init(id: String, session: Session, shown: Shown, calls: Calls? = nil, @ViewBuilder accessory: () -> Accessory = { EmptyView() }) {
        self.id = id
        self.session = session
        self.shown = shown
        self.calls = calls
        self.accessory = accessory()
    }

    package var body: some Scene {
        Window("Yonda", id: id) {
            ViewerView(session: session, calls: calls, shown: shown) { accessory }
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
