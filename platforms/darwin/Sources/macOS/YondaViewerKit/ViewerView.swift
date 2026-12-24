import SwiftUI
import YondaCore

/// The viewer's window: all that is running, and in its place the page or window the person
/// chose from it.
///
/// What is looked at fills the window, and what is done with it is glass over that: in the
/// toolbar, or for a page on a bar that withdraws (`PageBar`). See `Look` for what is not the
/// system's.
struct ViewerView<Accessory: View>: View {
    @Bindable private var session: Session
    private let calls: Calls?
    private let shown: Shown
    private let accessory: Accessory
    @AppStorage("showTextBar") private var showTextBar = false
    @AppStorage("showStreamStats") private var showStats = false
    @State private var width: CGFloat = 1180
    @Environment(\.openWindow) private var openWindow

    /// `accessory` sits in the toolbar while nothing is shown.
    init(session: Session, calls: Calls? = nil, shown: Shown, @ViewBuilder accessory: () -> Accessory) {
        self.session = session
        self.calls = calls
        self.shown = shown
        self.accessory = accessory()
    }

    private var window: RemoteWindow { session.first }

    /// Puts a page into a window of its own, or brings that forward if it has one.
    private func open(apart page: PageKey) {
        shown.turnOut(page)
        openWindow(id: PageWindow.id, value: page)
    }

    var body: some View {
        content
            .frame(minWidth: isPicture ? 460 : 640, maxWidth: .infinity, minHeight: isPicture ? 260 : 440, maxHeight: .infinity)
            .onGeometryChange(for: CGSize.self) { $0.size } action: {
                width = $0.width
                // About the room a window opened next will have.
                if !isPicture { window.pictureArea(is: $0) }
            }
            .navigationTitle(title)
            .navigationSubtitle(subtitle)
            .toolbar(removing: .title)
            .nothingBehindToolbar()
            .toolbar { toolbar }
            // A page has the top of the window to itself, with its own bar on it.
            .background { WindowAppearance(isDark: isPicture ? window.pictureEdge?.isDark : nil) }
            .overlay(alignment: .top) {
                // A page has them above what it says itself.
                if !isPage { SessionNotes(shown: shown, isOverPicture: isPicture).padding(.top, 12) }
            }
            .isWindow(.main, of: shown)
            .animation(.smooth(duration: 0.25), value: isHome)
            .task(id: session.phase) {
                // Windows come and go on the host; keep the list current while connected.
                while session.phase == .connected, !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(5))
                    session.refresh()
                }
            }
            // It may have been asked for while there was no window.
            .onChange(of: calls?.homeVisits ?? 0, initial: true) { _, visits in
                guard visits != shown.homeVisits else { return }
                shown.homeVisits = visits
                if !isHome { shown.leave() }
            }
            // The connection stays: an agent there may call at any time.
            .onDisappear {
                if let page = shown.front { shown.pages.page(of: page).stopRecording() }
                window.closeWindow()
            }
    }

    @ViewBuilder private var content: some View {
        if let page = shown.front {
            ServerPage(key: page, shown: shown, notes: SessionNotes(shown: shown), leave: shown.leave, turnOut: { open(apart: page) })
                .id(page)
        } else if isPicture {
            RemotePicture(window: window, showTextBar: showTextBar)
        } else {
            Home(session: session, calls: calls, shown: shown, openApart: open(apart:))
                .transition(.opacity)
        }
    }

    private var isPage: Bool { shown.front != nil }
    private var isPicture: Bool { !isPage && (window.openWindow != nil || window.opening != nil) }
    private var isHome: Bool { !isPage && !isPicture }

    private var title: String {
        if let page = shown.front { return shown.title(of: page) }
        guard let window = window.shownWindowInfo else { return "Yonda" }
        // The whole screen is that Mac; which of its displays it is comes second.
        return window.kind == .display ? session.hostLabel : window.title
    }

    private var subtitle: String {
        if let page = shown.front { return shown.subtitle(of: page) }
        return switch session.phase {
        case .idle, .connecting: ""
        case .connected:
            switch window.shownWindowInfo {
            case let display? where display.kind == .display: display.title
            case let window?: String(localized: "\(window.app) on \(session.hostLabel)")
            case nil: session.hostLabel
            }
        }
    }

    /// The way back, then in groups, each with its own glass: how the stream is doing, what
    /// concerns what is shown, and the connection.
    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            Button("All That Is Running", systemImage: "chevron.backward", action: shown.leave)
                .keyboardShortcut("[")
                .help("Back to all that is running")
        }
        .hidden(!isPicture)

        ToolbarSpacer(.fixed, placement: .navigation)

        ToolbarItem(placement: .navigation) { WindowTitle(title: title, subtitle: width < 700 ? "" : subtitle, most: width < 700 ? 150 : 420) }
            .hidden(!isPicture)

        ToolbarSpacer(.flexible)

        // Without the toolbar's own glass: the toolbar gives an item its final size at once,
        // so glass that is to grow smoothly has to be the readout's own.
        ToolbarItem {
            StreamReadout(stats: window.stats, size: window.pictureSize, silent: window.silentSeconds, pinned: $showStats)
        }
        .sharedBackgroundVisibility(.hidden)
        .hidden(window.openWindow == nil)

        ToolbarItemGroup {
            if window.openWindow != nil {
                PictureMenu(session: session, window: window)
                if window.sound != .unknown { SoundButton(session: session, window: window) }
                Toggle("Text Bar", systemImage: "keyboard", isOn: $showTextBar)
                    .help("Show the bar for sending text typed on this Mac")
            }
        }
        .hidden(window.openWindow == nil)

        ToolbarSpacer(.fixed)

        ToolbarItem { accessory }
            .hidden(!isHome)

        ToolbarItem {
            Button("Disconnect", systemImage: "eject", action: { session.disconnect() })
                .help("Disconnect from \(session.hostLabel)")
        }
        .hidden(session.phase != .connected || isPage)
    }
}

/// What there is to say of the connection, one line under the other. What came of something
/// the person did is said in the window they are in, and the rest in the main one.
struct SessionNotes: View {
    let shown: Shown
    var place = ViewerPlace.main
    var isOverPicture = false
    var showMain: () -> Void = {}

    var session: Session { shown.session }
    private var here: Deeds { shown.here.managing }
    private var isInUse: Bool { shown.inUse == place }

    var body: some View {
        VStack(spacing: 8) {
            if isInUse {
                note(of: session.managing)
                note(of: here)
            }
            if place == .main { ofTheConnection }
        }
        .animation(.snappy, value: session.first.bringing)
        .animation(.snappy, value: session.problem)
        .animation(.snappy, value: said)
        .animation(.snappy, value: actInView)
    }

    @ViewBuilder private var ofTheConnection: some View {
        if let act = actInView {
            ActNote(act: act)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
        if session.phase == .connected, let problem = session.first.notice {
            ProblemBanner(text: problem, dismiss: session.dismissProblem)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
        // What is there can be pasted only into a window.
        if let bringing = session.first.bringing, !bringing.isThere || isOverPicture {
            BringingNote(bringing: bringing, host: session.hostLabel)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }

    @ViewBuilder private func note(of managing: Deeds) -> some View {
        if let said = managing.said {
            DeedNote(managing: managing, said: said, showMain: showMain)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }

    /// What came of something, on the other Mac and on this one.
    var said: [Deeds.Said] { isInUse ? [session.managing, here].compactMap(\.said) : [] }

    /// Of the window whose picture this is over.
    private var actInView: Deeds.Act? { isOverPicture ? session.first.shownWindowInfo.flatMap(session.managing.act(on:)) : nil }
}

private struct ProblemBanner: View {
    let text: String
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(.yellow)
            Text(text)
                .lineLimit(3)
                .textSelection(.enabled)
            Button("Dismiss", systemImage: "xmark", action: dismiss)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .glassEffect(.regular, in: .capsule)
        .frame(maxWidth: 560)
    }
}
