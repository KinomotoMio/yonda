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
        .commands { ViewerCommands(session: session, shown: shown) }
    }
}

/// A window for each page that the person wants beside something else. The page itself moves into
/// it, with what was written in it and how far it was scrolled.
package struct PageWindow: Scene {
    static let id = "page"
    private let shown: Shown
    private let main: String

    /// `main` is the id of the viewer's window.
    package init(shown: Shown, main: String) {
        self.shown = shown
        self.main = main
    }

    package var body: some Scene {
        WindowGroup(id: Self.id, for: PageKey.self) { $page in
            if let page { PageInWindow(key: page, shown: shown, main: main) }
        }
        // The page has the top too, with its own bar on it.
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1100, height: 780)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }
}

struct PageInWindow: View {
    let key: PageKey
    let shown: Shown
    let main: String
    /// Closes the window, where it is not one of the app's.
    var close: (() -> Void)?
    /// What was in a window goes on hearing of changes after it was closed, and would take the
    /// page away from the next window that is opened for it.
    @State private var isOpen = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow

    private var isApart: Bool { shown.apart.contains(key) }

    var body: some View {
        ZStack {
            if isOpen, isApart {
                ServerPage(key: key, shown: shown, notes: SessionNotes(shown: shown, place: .page(key)) { openWindow(id: main) })
            }
        }
        .frame(minWidth: 560, maxWidth: .infinity, minHeight: 420, maxHeight: .infinity)
        .navigationTitle(shown.title(of: key))
        .navigationSubtitle(shown.subtitle(of: key))
        .isWindow(.page(key), of: shown)
        // The Mac it is of was left.
        .onChange(of: isOpen && !isApart) { if isOpen, !isApart { if let close { close() } else { dismiss() } } }
        .onAppear { isOpen = true }
        .onDisappear {
            isOpen = false
            shown.closed(key)
        }
    }
}

/// Menu commands for the viewer. While the host's window has the keyboard, shortcuts go to
/// the host instead, so these are reached from the menu bar then.
struct ViewerCommands: Commands {
    let session: Session
    let shown: Shown
    @AppStorage("showStreamStats") private var showStats = false
    @Environment(\.openWindow) private var openWindow

    /// What the window that is used shows of the other Mac.
    private var window: RemoteWindow? { shown.remote(in: shown.inUse) }

    var body: some Commands {
        CommandMenu("Connection") {
            Button("Open in New Window", action: turnOut).disabled(shown.movable == nil)
            Button("Stop Viewing Window") { if let window { session.stopViewing(window) } }
                .disabled(window.map { $0.subject == nil && $0.openWindow == nil && !$0.isLost } ?? true)
            Toggle("Keep Stream Statistics in the Toolbar", isOn: $showStats)
            Divider()
            Button("Disconnect", action: { session.disconnect() })
                .disabled(session.phase == .idle)
        }
    }

    private func turnOut() {
        switch shown.movable {
        case .page(let page):
            shown.turnOut(page)
            openWindow(id: PageWindow.id, value: page)
        case .window(let window): if let place = session.turnOut(window) { openWindow(id: RemoteWindows.id, value: place) }
        case nil: break
        }
    }
}
