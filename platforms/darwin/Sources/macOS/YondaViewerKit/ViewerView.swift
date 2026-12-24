import SwiftUI
import YondaCore

/// The viewer's window: all that is running, and in its place the page or window the person
/// chose from it.
///
/// What is looked at fills the window, and what is done with it is glass over that: in the
/// toolbar, or for a page on a bar that withdraws (`PageBar`). See `Look` for what is not the
/// system's.
public struct ViewerView<Accessory: View>: View {
    @Bindable private var session: Session
    private let calls: Calls?
    private let accessory: Accessory
    @AppStorage("showTextBar") private var showTextBar = false
    @AppStorage("showStreamStats") private var showStats = false
    @State private var pages: ServerPages
    @State private var pagesHere = ServerPages()
    @State private var here: ServersHere
    @State private var stills = Stills()
    @State private var width: CGFloat = 1180
    /// The page of this Mac's own that is shown.
    @State private var shownHere: UInt16?

    /// `accessory` sits in the toolbar while nothing is shown.
    public init(session: Session, calls: Calls? = nil, @ViewBuilder accessory: () -> Accessory) {
        self.init(session: session, calls: calls, here: ServersHere(), accessory: accessory)
    }

    init(session: Session, calls: Calls?, here: ServersHere, pages: ServerPages? = nil, shownHere: UInt16? = nil, @ViewBuilder accessory: () -> Accessory) {
        self.session = session
        self.calls = calls
        self.accessory = accessory()
        _here = State(initialValue: here)
        _pages = State(initialValue: pages ?? ServerPages())
        _shownHere = State(initialValue: shownHere)
    }

    public var body: some View {
        content
            .frame(minWidth: isPicture ? 460 : 640, maxWidth: .infinity, minHeight: isPicture ? 260 : 440, maxHeight: .infinity)
            .onGeometryChange(for: CGSize.self) { $0.size } action: {
                width = $0.width
                // About the room a window opened next will have.
                if !isPicture { session.pictureArea(is: $0) }
            }
            .navigationTitle(title)
            .navigationSubtitle(subtitle)
            .toolbar(removing: .title)
            .nothingBehindToolbar()
            .toolbar { toolbar }
            // A page has the top of the window to itself, with its own bar on it.
            .background { WindowAppearance(isDark: isPicture ? session.pictureEdge?.isDark : nil) }
            .overlay(alignment: .top) {
                // A page has them above what it says itself.
                if !isPage { SessionNotes(session: session, here: here.managing, isOverPicture: isPicture).padding(.top, 12) }
            }
            .asks(for: session.managing)
            .background { Color.clear.asks(for: here.managing) }
            .onAppear {
                Self.pages(pages, of: session.managing)
                Self.pages(pagesHere, of: here.managing)
            }
            .animation(.smooth(duration: 0.25), value: isHome)
            .task(id: session.phase) {
                // Windows come and go on the host; keep the list current while connected.
                while session.phase == .connected, !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(5))
                    session.refresh()
                }
            }
            .onChange(of: shownHere, initial: true) { if shownHere != nil { session.turnedToPageHere() } }
            // The person followed something here, in place of what they left open.
            .onChange(of: session.seeks) { shownHere = nil }
            .onChange(of: calls?.homeVisits) { if !isHome { leave() } }
            // The connection stays: an agent there may call at any time.
            .onDisappear {
                shownPage?.stopRecording()
                session.closeWindow()
            }
    }

    @ViewBuilder private var content: some View {
        if let port = shownHere {
            ServerPage(
                port: port, server: here.running?.first { $0.port == port }, hostLabel: String(localized: "this Mac"),
                page: pagesHere.page(at: port), title: title, subtitle: subtitle, notes: SessionNotes(session: session, here: here.managing),
                managing: here.managing, leave: leave)
                .id("here \(port)")
                .task {
                    while !Task.isCancelled {
                        await here.look()
                        try? await Task.sleep(for: .seconds(2))
                    }
                }
        } else if let port = session.shownServer {
            ServerPage(
                port: port, server: shownServer, hostLabel: session.hostLabel, page: pages.page(at: port), title: title,
                subtitle: subtitle, notes: SessionNotes(session: session, here: here.managing), managing: session.managing, leave: leave)
                .id(port)
        } else if isPicture {
            RemotePicture(session: session, showTextBar: showTextBar)
        } else {
            Home(session: session, calls: calls, here: here, stills: stills) { shownHere = $0 }
                .transition(.opacity)
        }
    }

    private var isPage: Bool { shownHere != nil || session.shownServer != nil }
    private var isPicture: Bool { !isPage && (session.openWindow != nil || session.opening != nil) }
    private var isHome: Bool { !isPage && !isPicture }

    private var shownPage: LivePage? {
        shownHere.map(pagesHere.page) ?? session.shownServer.map(pages.page)
    }

    /// The pages kept here are let go of with this window.
    private static func pages(_ pages: ServerPages, of managing: Deeds) {
        managing.letGo = { [weak pages] in await pages?.letGo($0) }
    }

    /// Back to all that is running, where the page is seen as it was left.
    private func leave() {
        shownPage?.stopRecording()
        if let page = shownPage, let address = shownAddress {
            Task { await stills.keep(address) { await page.still() } }
        }
        shownHere = nil
        session.leave()
    }

    private var shownAddress: URL? {
        if let shownHere { return here.running?.first { $0.port == shownHere }?.address }
        return shownServer?.address
    }

    private var shownServer: DevServer? {
        session.servers.running?.first { $0.port == session.shownServer }
    }

    private var title: String {
        if let shownHere {
            let server = here.running?.first { $0.port == shownHere }
            return server?.project ?? server?.process ?? "Yonda"
        }
        if session.shownServer != nil { return shownServer?.project ?? shownServer?.process ?? "Yonda" }
        guard let window = session.shownWindowInfo else { return "Yonda" }
        // The whole screen is that Mac; which of its displays it is comes second.
        return window.kind == .display ? session.hostLabel : window.title
    }

    private var subtitle: String {
        if let shownHere { return "localhost:\(shownHere)" }
        return switch session.phase {
        case .idle, .connecting: ""
        case .connected where session.shownServer != nil:
            String(localized: "\("localhost:\(shownServer?.localPort ?? session.shownServer ?? 0)") on \(session.hostLabel)")
        case .connected:
            switch session.shownWindowInfo {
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
            Button("All That Is Running", systemImage: "chevron.backward", action: leave)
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
            StreamReadout(stats: session.stats, size: session.pictureSize, silent: session.silentSeconds, pinned: $showStats)
        }
        .sharedBackgroundVisibility(.hidden)
        .hidden(session.openWindow == nil)

        ToolbarItemGroup {
            if session.openWindow != nil {
                PictureMenu(session: session)
                if session.sound != .unknown { SoundButton(session: session) }
                Toggle("Text Bar", systemImage: "keyboard", isOn: $showTextBar)
                    .help("Show the bar for sending text typed on this Mac")
            }
        }
        .hidden(session.openWindow == nil)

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

extension ViewerView where Accessory == EmptyView {
    public init(session: Session) {
        self.init(session: session) { EmptyView() }
    }
}

/// What there is to say of the connection, one line under the other.
struct SessionNotes: View {
    let session: Session
    /// What is done to the servers of this Mac.
    let here: Deeds
    var isOverPicture = false

    var body: some View {
        VStack(spacing: 8) {
            note(of: session.managing)
            note(of: here)
            if let act = actInView {
                ActNote(act: act)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
            if session.phase == .connected, let problem = session.notice {
                ProblemBanner(text: problem, dismiss: session.dismissProblem)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
            // What is there can be pasted only into a window.
            if let bringing = session.bringing, !bringing.isThere || isOverPicture {
                BringingNote(bringing: bringing, host: session.hostLabel)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.snappy, value: session.bringing)
        .animation(.snappy, value: session.problem)
        .animation(.snappy, value: said)
        .animation(.snappy, value: actInView)
    }

    @ViewBuilder private func note(of managing: Deeds) -> some View {
        if let said = managing.said {
            DeedNote(managing: managing, said: said)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }

    /// What came of something, on the other Mac and on this one.
    var said: [Deeds.Said] { [session.managing, here].compactMap(\.said) }

    /// Of the window whose picture this is over.
    private var actInView: Deeds.Act? { isOverPicture ? session.shownWindowInfo.flatMap(session.managing.act(on:)) : nil }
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
