import SwiftUI
import YondaCore

/// The viewer's window: all that is running, and in its place the page or window the person
/// chose from it.
///
/// What is looked at fills the window, and what is done with it floats over that as glass, in
/// the toolbar and at the bottom. See `Look` for what is not the system's.
public struct ViewerView<Accessory: View>: View {
    @Bindable private var session: Session
    private let calls: Calls?
    private let accessory: Accessory
    @AppStorage("showTextBar") private var showTextBar = false
    @AppStorage("showStreamStats") private var showStats = false
    @State private var pages = ServerPages()
    @State private var pagesHere = ServerPages()
    @State private var here: ServersHere
    @State private var stills = Stills()
    /// The page of this Mac's own that is shown.
    @State private var shownHere: UInt16?

    /// `accessory` sits in the toolbar while nothing is shown.
    public init(session: Session, calls: Calls? = nil, @ViewBuilder accessory: () -> Accessory) {
        self.init(session: session, calls: calls, here: ServersHere(), accessory: accessory)
    }

    init(session: Session, calls: Calls?, here: ServersHere, shownHere: UInt16? = nil, @ViewBuilder accessory: () -> Accessory) {
        self.session = session
        self.calls = calls
        self.accessory = accessory()
        _here = State(initialValue: here)
        _shownHere = State(initialValue: shownHere)
    }

    public var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .navigationTitle(title)
            .navigationSubtitle(subtitle)
            .toolbar(removing: .title)
            .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
            .toolbar { toolbar }
            .preferredColorScheme(shownPage?.isDarkAbove.map { $0 ? .dark : .light })
            .overlay(alignment: .top) {
                if session.phase == .connected, let problem = session.notice {
                    ProblemBanner(text: problem, dismiss: session.dismissProblem)
                        .padding(.top, 12)
                        .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
            .animation(.snappy, value: session.problem)
            .animation(.smooth(duration: 0.25), value: isHome)
            .task(id: session.phase) {
                // Windows come and go on the host; keep the list current while connected.
                while session.phase == .connected, !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(5))
                    session.refresh()
                }
            }
            // The connection stays: an agent there may call at any time.
            .onDisappear(perform: session.closeWindow)
    }

    @ViewBuilder private var content: some View {
        if let port = shownHere {
            ServerPage(
                port: port, server: here.running?.first { $0.port == port }, hostLabel: String(localized: "this Mac"),
                page: pagesHere.page(at: port))
                .id("here \(port)")
                .task {
                    while !Task.isCancelled {
                        await here.look()
                        try? await Task.sleep(for: .seconds(2))
                    }
                }
        } else if let port = session.shownServer {
            ServerPage(port: port, server: shownServer, hostLabel: session.hostLabel, page: pages.page(at: port))
                .id(port)
        } else if session.openWindow != nil || session.opening != nil {
            Picture(session: session, showTextBar: showTextBar)
        } else {
            Home(session: session, calls: calls, here: here, stills: stills) { shownHere = $0 }
                .transition(.opacity)
        }
    }

    private var isHome: Bool {
        shownHere == nil && session.shownServer == nil && session.openWindow == nil && session.opening == nil
    }

    private var shownPage: LivePage? {
        shownHere.map(pagesHere.page) ?? session.shownServer.map(pages.page)
    }

    /// Back to all that is running, where the page is seen as it was left.
    private func leave() {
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
        return session.openWindowInfo?.title ?? "Yonda"
    }

    private var subtitle: String {
        if let shownHere { return "localhost:\(shownHere)" }
        return switch session.phase {
        case .idle, .connecting: ""
        case .connected where session.shownServer != nil:
            String(localized: "\("localhost:\(shownServer?.localPort ?? session.shownServer ?? 0)") on \(session.hostLabel)")
        case .connected: session.openWindowInfo.map { "\($0.app) on \(session.hostLabel)" } ?? session.hostLabel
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
        .hidden(isHome)

        ToolbarSpacer(.fixed, placement: .navigation)

        ToolbarItem(placement: .navigation) { WindowTitle(title: title, subtitle: subtitle) }
            .hidden(isHome)

        ToolbarSpacer(.flexible)

        // Without the toolbar's own glass: the toolbar gives an item its final size at once,
        // so glass that is to grow smoothly has to be the readout's own.
        ToolbarItem {
            StreamReadout(stats: session.stats, size: session.pictureSize, silent: session.silentSeconds, pinned: $showStats)
        }
        .sharedBackgroundVisibility(.hidden)
        .hidden(session.openWindow == nil)

        ToolbarItemGroup {
            if let page = shownPage { PageButtons(page: page, address: shownAddress) }
        }
        .hidden(shownPage == nil)

        ToolbarItemGroup {
            if session.openWindow != nil {
                PictureMenu()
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
        .hidden(session.phase != .connected || shownHere != nil)
    }
}

extension ViewerView where Accessory == EmptyView {
    public init(session: Session) {
        self.init(session: session) { EmptyView() }
    }
}

/// A window of the host's, or the wait for it.
private struct Picture: View {
    let session: Session
    let showTextBar: Bool
    @State private var area = CGSize.zero

    var body: some View {
        Group {
            if session.openWindow != nil, let size = session.pictureSize {
                RemoteWindow(session: session, size: size, showTextBar: showTextBar)
            } else {
                ProgressView("Opening…")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { area = $0 }
        // The room the picture has is this area, less what `RemoteWindow` puts around it.
        .onChange(of: RemoteWindow.pictureArea(in: area, textBar: showTextBar), initial: true) { _, area in
            session.pictureArea(is: area)
        }
    }
}

/// The host's window, drawn as a window, with the text bar under it.
private struct RemoteWindow: View {
    @Bindable var session: Session
    let size: CGSize
    let showTextBar: Bool

    private static let margin = CGSize(width: 20, height: 16)
    private static let textBarHeight: CGFloat = 54

    /// How much of a detail area of `size` is left for the picture.
    static func pictureArea(in size: CGSize, textBar: Bool) -> CGSize {
        CGSize(width: size.width - margin.width * 2, height: size.height - margin.height * 2 - (textBar ? textBarHeight : 0))
    }

    var body: some View {
        VideoArea(view: session.video)
            .aspectRatio(size, contentMode: .fit)
            .background {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(.black)
                    .shadow(color: .black.opacity(0.28), radius: 20, y: 8)
            }
            .padding(.horizontal, Self.margin.width)
            .padding(.vertical, Self.margin.height)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if showTextBar {
                    TextBar(session: session)
                        .padding(.bottom, Self.textBarHeight - 40)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(.snappy, value: showTextBar)
    }
}

/// Text typed here is written on this Mac and sent whole: for a longer message on a slow
/// connection. Typing straight into the picture composes here too, a word at a time.
private struct TextBar: View {
    @Bindable var session: Session

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "keyboard")
                .foregroundStyle(.secondary)
            TextField("Text", text: $session.typed, prompt: Text("Write here, then send it all at once"))
                .textFieldStyle(.plain)
                .labelsHidden()
                .onSubmit(session.sendTyped)
            Button("Send", systemImage: "arrow.up.circle.fill", action: session.sendTyped)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .font(.title2)
                .foregroundStyle(session.typed.isEmpty ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.tint))
                .disabled(session.typed.isEmpty)
                .help("Send this text to the window")
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: 40)
        .frame(maxWidth: 520)
        .glassEffect(.regular, in: .capsule)
        .padding(.horizontal, 20)
    }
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

private struct VideoArea: NSViewRepresentable {
    let view: VideoView

    func makeNSView(context: Context) -> VideoView { view }
    func updateNSView(_ nsView: VideoView, context: Context) {}
}
