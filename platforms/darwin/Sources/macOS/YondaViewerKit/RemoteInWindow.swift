import SwiftUI
import YondaCore

/// A window for each window or display of the other Mac that the person wants beside something
/// else. It has a connection of its own, which ends when it is closed.
package struct RemoteWindows: Scene {
    static let id = "window"
    private let shown: Shown
    private let main: String
    private let calls: Calls?

    /// `main` is the id of the viewer's window.
    package init(shown: Shown, main: String, calls: Calls? = nil) {
        self.shown = shown
        self.main = main
        self.calls = calls
    }

    package var body: some Scene {
        WindowGroup(id: Self.id, for: WindowPlace.self) { $place in
            if let place { RemoteInWindow(place: place, shown: shown, main: main, calls: calls) }
        }
        .defaultWindowPlacement { _, context in
            let visible = context.defaultDisplay.visibleRect
            guard let window = shown.session.others.last?.subject else { return WindowPlacement(size: CGSize(width: 900, height: 600)) }
            let frame = RemoteInWindow.frame(for: window, in: visible, beside: RemoteInWindow.current)
            return WindowPlacement(frame.origin, size: frame.size)
        }
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }
}

struct RemoteInWindow: View {
    let place: WindowPlace
    let shown: Shown
    let main: String
    var calls: Calls?
    /// Closes the window, where it is not one of the app's.
    var close: (() -> Void)?
    /// What was in a window goes on hearing of changes after it was closed.
    @State private var isOpen = false
    @State private var frozen: FrozenWindow?
    @State private var width: CGFloat = 900
    @AppStorage("showTextBar") private var showTextBar = false
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openWindow) private var openWindow

    private var session: Session { shown.session }
    private var window: RemoteWindow? { session.other(at: place) }

    var body: some View {
        ZStack {
            if isOpen, let window { content(of: window) }
        }
        .frame(minWidth: 460, maxWidth: .infinity, minHeight: 260, maxHeight: .infinity)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .navigationTitle(title)
        .navigationSubtitle(subtitle)
        .toolbar(removing: .title)
        .nothingBehindToolbar()
        .toolbar { toolbar }
        .windowReply($frozen, calls: calls)
        .background { WindowAppearance(isDark: hasPicture ? window?.pictureEdge?.isDark : nil) }
        .noLineBelowToolbar(isNeeded: !hasPicture)
        .background { WindowFinder { window?.nsWindow = $0 } }
        .overlay(alignment: .top) {
            SessionNotes(shown: shown, place: .window(place), isOverPicture: window?.standing == .shown) { openWindow(id: main) }
                .padding(.top, 12)
        }
        .isWindow(.window(place), of: shown)
        .task(id: session.phase) { await session.keepListed() }
        // The other Mac was left, or the window was closed there from here.
        .onChange(of: isOpen && window == nil) { if isOpen, window == nil { if let close { close() } else { dismiss() } } }
        .onAppear { isOpen = true }
        .onDisappear {
            isOpen = false
            if let window { session.end(window) }
        }
    }

    @ViewBuilder private func content(of window: RemoteWindow) -> some View {
        switch window.standing {
        case .opening, .shown, .returning: RemotePicture(window: window, showTextBar: showTextBar)
        case .failed(let problem):
            NoPicture {
                Label("No Picture", systemImage: "exclamationmark.triangle")
            } description: {
                Text(verbatim: problem).textSelection(.enabled)
            } actions: {
                Button("Try Again") { session.tryAgain(window) }
            }
        case .gone:
            NoLongerOpen(host: session.hostLabel) { Button("Close") { session.end(window) } }
        }
    }

    private var hasPicture: Bool { window.map { [.shown, .returning].contains($0.standing) } ?? false }

    private var title: String { window?.subject.map { session.title(of: $0) } ?? "Yonda" }
    private var subtitle: String { window?.subject.map { session.subtitle(of: $0) } ?? "" }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            if width < 700 { WindowTitle(title: window?.subject.map(session.shortTitle(of:)) ?? title, most: 150) } else { WindowTitle(title: title, subtitle: subtitle) }
        }

        ToolbarSpacer(.flexible)

        ToolbarItem { Returning() }
            .sharedBackgroundVisibility(.hidden)
            .hidden(window?.standing != .returning)

        if let window { PictureTools(session: session, window: window, calls: calls, frozen: $frozen) }
    }

    /// The window that a new one is put beside, as the system counts from the top left.
    static var current: CGRect? {
        guard let window = NSApp.keyWindow ?? NSApp.mainWindow, let first = NSScreen.screens.first else { return nil }
        return CGRect(x: window.frame.minX, y: first.frame.maxY - window.frame.maxY, width: window.frame.width, height: window.frame.height)
    }

    private static let toolbarHeight: CGFloat = 52
    private static let step: CGFloat = 28

    /// Where a window for one of the other Mac's is opened: with the shape of its picture, a
    /// little off the window that was used, and all of it on the screen.
    static func frame(for window: WindowInfo, in visible: CGRect, beside other: CGRect?) -> CGRect {
        let picture = RemoteWindow.firstPicture(of: window, on: visible.size)
        let size = CGSize(width: picture.width, height: picture.height + toolbarHeight)
        let place = other.map { CGPoint(x: $0.minX + step, y: $0.minY + step) } ?? CGPoint(x: visible.midX - size.width / 2, y: visible.midY - size.height / 2)
        return CGRect(
            x: max(visible.minX, min(place.x, visible.maxX - size.width)), y: max(visible.minY, min(place.y, visible.maxY - size.height)),
            width: size.width, height: size.height)
    }
}

extension WindowInfo {
    /// The application, where its name is not in the place of the title already.
    var appBeside: String? { kind == .display || app == title.trimmingCharacters(in: .whitespaces) ? nil : app }
}

extension Session {
    /// The whole screen is that Mac; which of its displays it is comes second.
    func title(of window: WindowInfo) -> String { window.kind == .display ? hostLabel : window.title }
    /// Where there is no room for the subtitle. Two displays of one Mac would have the same name.
    func shortTitle(of window: WindowInfo) -> String { window.title }
    func subtitle(of window: WindowInfo) -> String {
        if window.kind == .display { return window.title }
        return window.appBeside.map { String(localized: "\($0) on \(hostLabel)") } ?? hostLabel
    }
}

/// How the stream is doing, and what concerns the picture, for either kind of window it is in.
struct PictureTools: ToolbarContent {
    let session: Session
    let window: RemoteWindow
    var calls: Calls?
    @Binding var frozen: FrozenWindow?
    /// Moves it into a window of its own. Nil where it is in one.
    var turnOut: ((WindowInfo) -> Void)?
    @AppStorage("showTextBar") private var showTextBar = false
    @AppStorage("showStreamStats") private var showStats = false

    var body: some ToolbarContent {
        // Without the toolbar's own glass: the toolbar gives an item its final size at once,
        // so glass that is to grow smoothly has to be the readout's own.
        ToolbarItem {
            StreamReadout(stats: window.stats, size: window.pictureSize, silent: window.silentSeconds, pinned: $showStats)
        }
        .sharedBackgroundVisibility(.hidden)
        .hidden(window.openWindow == nil)

        ToolbarItemGroup {
            if window.openWindow != nil {
                if let calls { WindowReplyButton(calls: calls, window: window, frame: $frozen) }
                PictureMenu(session: session, window: window, turnOut: turnOut)
                if window.sound != .unknown { SoundButton(session: session, window: window) }
                Toggle("Text Bar", systemImage: "keyboard", isOn: $showTextBar)
                    .help("Show the bar for sending text typed on this Mac")
            }
        }
        .hidden(window.openWindow == nil)
    }
}

extension View {
    /// Without something that scrolls the system draws a line below the toolbar.
    func noLineBelowToolbar(isNeeded: Bool) -> some View {
        background {
            if isNeeded { ScrollView { Color.clear.frame(height: 1) }.scrollEdgeEffectStyle(.soft, for: .all).scrollDisabled(true).accessibilityHidden(true) }
        }
    }
}

/// What is in the window of a picture that there is not.
private struct NoPicture<Name: View, Description: View, Actions: View>: View {
    @ViewBuilder let label: Name
    @ViewBuilder let description: Description
    @ViewBuilder let actions: Actions

    var body: some View {
        ContentUnavailableView { label } description: { description } actions: { actions.buttonStyle(.glass) }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .frostedWindow()
    }
}

/// The connection is back, and the window there is not.
struct NoLongerOpen<Actions: View>: View {
    let host: String
    @ViewBuilder let actions: Actions

    var body: some View {
        NoPicture {
            Label("This window is no longer open on \(host).", systemImage: "macwindow")
        } description: {
        } actions: {
            actions
        }
    }
}

/// In the place of how the stream is doing: the picture beside it is the last there was.
struct Returning: View {
    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Reconnecting…").font(.callout)
        }
        .padding(.horizontal, 14)
        .frame(height: 36)
        .glassEffect(.regular, in: .capsule)
    }
}

/// Finds the window of this Mac that it is in.
private struct WindowFinder: NSViewRepresentable {
    let found: @MainActor (NSWindow?) -> Void

    final class Finder: NSView {
        var found: @MainActor (NSWindow?) -> Void = { _ in }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window { found(window) }
        }
    }

    func makeNSView(context: Context) -> Finder {
        let finder = Finder()
        finder.found = found
        return finder
    }
    func updateNSView(_ nsView: Finder, context: Context) {}
}
