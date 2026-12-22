import SwiftUI
import YondaCore

/// The viewer's window: the host's windows in the sidebar, the chosen one beside it.
///
/// The sidebar and toolbar are the system's own, so they take the system's material. The only
/// glass drawn here is on what floats over the content: the text bar and the problem banner.
/// See `Look` for what is not the system's.
public struct ViewerView<Footer: View>: View {
    @Bindable private var session: Session
    private let calls: Calls?
    private let footer: Footer
    @AppStorage("showTextBar") private var showTextBar = false
    @AppStorage("showStreamStats") private var showStats = false
    @State private var pages = ServerPages()

    /// `sidebarFooter` sits at the bottom of the sidebar, under the list.
    public init(session: Session, calls: Calls? = nil, @ViewBuilder sidebarFooter: () -> Footer) {
        self.session = session
        self.calls = calls
        self.footer = sidebarFooter()
    }

    public var body: some View {
        NavigationSplitView {
            VStack(spacing: 0) {
                Sidebar(session: session, calls: calls)
                footer
            }
            .navigationSplitViewColumnWidth(min: 200, ideal: 240, max: 360)
        } detail: {
            Detail(session: session, calls: calls, pages: pages, showTextBar: showTextBar)
                .navigationTitle(title)
                .navigationSubtitle(subtitle)
                .toolbar { toolbar }
        }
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

    private var shownServer: DevServer? {
        session.servers.running?.first { $0.port == session.shownServer }
    }

    private var title: String {
        if session.shownServer != nil { return shownServer?.project ?? shownServer?.process ?? "Yonda" }
        return session.openWindowInfo?.title ?? "Yonda"
    }

    private var subtitle: String {
        switch session.phase {
        case .idle, .connecting: ""
        case .connected where session.shownServer != nil:
            String(localized: "\("localhost:\(shownServer?.localPort ?? session.shownServer ?? 0)") on \(session.hostLabel)")
        case .connected: session.openWindowInfo.map { "\($0.app) on \(session.hostLabel)" } ?? session.hostLabel
        }
    }

    /// How the stream is doing, then two groups, each with its own glass: what concerns the
    /// window, and the connection.
    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        // Without the toolbar's own glass: the toolbar gives an item its final size at once,
        // so glass that is to grow smoothly has to be the readout's own.
        ToolbarItem {
            StreamReadout(stats: session.stats, size: session.pictureSize, silent: session.silentSeconds, pinned: $showStats)
        }
        .sharedBackgroundVisibility(.hidden)
        .hidden(session.openWindow == nil)

        ToolbarItemGroup {
            if let port = session.shownServer { PageButtons(page: pages.page(at: port), address: shownServer?.address) }
        }
        .hidden(session.shownServer == nil)

        ToolbarSpacer(.fixed)

        ToolbarItemGroup {
            Toggle("Text Bar", systemImage: "keyboard", isOn: $showTextBar)
                .help("Show the bar for sending text typed on this Mac")
            Button("Stop Viewing", systemImage: "xmark", action: session.closeWindow)
                .help("Stop viewing this window. It stays open on \(session.hostLabel).")
        }
        .hidden(session.openWindow == nil)

        ToolbarSpacer(.fixed)

        ToolbarItem {
            Button("Disconnect", systemImage: "eject", action: { session.disconnect() })
                .help("Disconnect from \(session.hostLabel)")
        }
        .hidden(session.phase != .connected)
    }
}

extension ViewerView where Footer == EmptyView {
    public init(session: Session) {
        self.init(session: session) { EmptyView() }
    }
}

/// What the person can choose to look at.
enum SidebarItem: Hashable {
    case server(UInt16)
    case window(UInt32)
}

private struct Sidebar: View {
    let session: Session
    let calls: Calls?

    private struct AppWindows: Identifiable {
        let app: String
        var windows: [WindowInfo]
        var id: String { app }
    }

    /// The host's windows under the app each belongs to, in the order the host lists them.
    private var groups: [AppWindows] {
        var groups: [AppWindows] = []
        for window in session.windows where window.kind == .window {
            if let index = groups.firstIndex(where: { $0.app == window.app }) {
                groups[index].windows.append(window)
            } else {
                groups.append(AppWindows(app: window.app, windows: [window]))
            }
        }
        return groups
    }

    private var selection: Binding<SidebarItem?> {
        Binding(
            get: { session.shownServer.map(SidebarItem.server) ?? session.selection.map(SidebarItem.window) },
            set: { item in
                switch item {
                case .server(let port): session.show(server: port)
                case .window(let window): session.open(window)
                case nil: break
                }
            })
    }

    var body: some View {
        List(selection: selection) {
            if let calls { WaitingCalls(calls: calls) }
            if session.phase == .connected {
                RunningServers(servers: session.servers, hostLabel: session.hostLabel)
                if let problem = session.windowsProblem {
                    Section("Windows") {
                        Text(problem)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .wrapsInSidebar()
                            .selectionDisabled()
                        Button("Try Again", action: session.retryWindows)
                            .controlSize(.small)
                    }
                }
                let displays = session.windows.filter { $0.kind == .display }
                if !displays.isEmpty {
                    // A whole display: whichever desktop it is showing, and all that is on it.
                    Section(displays.count == 1 ? "Desktop" : "Displays") {
                        ForEach(displays, id: \.id) { display in
                            Text(display.title)
                                .lineLimit(1)
                                .help("Everything on \(display.title)")
                                .tag(SidebarItem.window(display.id))
                        }
                    }
                }
                ForEach(groups) { group in
                    Section(group.app) {
                        ForEach(group.windows, id: \.id) { window in
                            Text(window.title)
                                .lineLimit(1)
                                .help(window.title)
                                .tag(SidebarItem.window(window.id))
                        }
                    }
                }
            } else {
                Section("Recent") {
                    if session.recentHosts.isEmpty {
                        Text("Macs you connect to are kept here.")
                            .font(.callout)
                            .foregroundStyle(.tertiary)
                            .selectionDisabled()
                    }
                    ForEach(session.recentHosts, id: \.self) { host in
                        Button {
                            session.connect(to: host)
                        } label: {
                            Text(host)
                                .lineLimit(1)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .contextMenu {
                            Button("Remove from Recents") { session.forget(host) }
                        }
                    }
                }
                .disabled(session.phase == .connecting)
            }
        }
    }
}

private struct Detail: View {
    @Bindable var session: Session
    let calls: Calls?
    let pages: ServerPages
    let showTextBar: Bool
    @State private var detailSize = CGSize.zero

    var body: some View {
        Group {
            switch session.phase {
            case .idle, .connecting:
                ConnectForm(session: session, calls: calls)
            case .connected:
                if let port = session.shownServer {
                    ServerPage(
                        port: port, server: session.servers.running?.first { $0.port == port }, hostLabel: session.hostLabel,
                        page: pages.page(at: port))
                        .id(port)
                } else if session.openWindow != nil, let size = session.pictureSize {
                    RemoteWindow(session: session, size: size, showTextBar: showTextBar)
                } else if session.opening != nil {
                    ProgressView("Opening…")
                } else {
                    Arrived(session: session, isCalling: calls?.waiting.isEmpty == false)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { detailSize = $0 }
        // The room the picture has is this area, less what `RemoteWindow` puts around it.
        .onChange(of: RemoteWindow.pictureArea(in: detailSize, textBar: showTextBar), initial: true) { _, area in
            session.pictureArea(is: area)
        }
        .overlay(alignment: .top) {
            if session.phase == .connected, let problem = session.notice {
                ProblemBanner(text: problem, dismiss: session.dismissProblem)
                    .padding(.top, 12)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.snappy, value: session.problem)
    }
}

/// Shown on connecting, before anything is chosen.
private struct Arrived: View {
    let session: Session
    let isCalling: Bool

    var body: some View {
        VStack(spacing: 20) {
            MarkView(isCalling: isCalling).frame(height: 52)
            VStack(spacing: 6) {
                Text(session.hostLabel)
                    .font(.title.weight(.semibold))
                Text(session.windows.isEmpty
                    ? "Choose a page that is running there, in the sidebar."
                    : "Choose a page that is running there, or one of its windows, in the sidebar.")
                    .foregroundStyle(.secondary)
            }
        }
        .multilineTextAlignment(.center)
        .padding(32)
    }
}

/// Shown while there is no connection: where to connect to, and what went wrong last time.
private struct ConnectForm: View {
    @Bindable var session: Session
    /// Nil where this app takes no calls from agents on this Mac.
    let calls: Calls?
    @FocusState private var writing: Bool

    private var isConnecting: Bool { session.phase == .connecting }
    private var isReady: Bool { !session.host.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        VStack(spacing: 0) {
            MarkView(isCalling: calls?.waiting.isEmpty == false).frame(height: 60)
                .padding(.bottom, 24)
            Text("Where is the work running?")
                .font(.title.weight(.semibold))
                .padding(.bottom, 6)
            Text("Go to that Mac by the name you use with ssh.")
                .foregroundStyle(.secondary)
                .padding(.bottom, 24)
            WritingLine(isFocused: writing) {
                TextField("Mac", text: $session.host, prompt: Text("name or user@address"))
                    .textFieldStyle(.plain)
                    .labelsHidden()
                    .font(.title3)
                    .focused($writing)
                    .onSubmit(session.connect)
                    .disabled(isConnecting)
                    .padding(.leading, 12)
                if isConnecting {
                    ProgressView().controlSize(.small)
                    Button("Cancel") { session.disconnect() }
                        .buttonStyle(.borderless)
                        .padding(.trailing, 10)
                } else {
                    SendButton(title: "Connect", symbol: "arrow.right", isAnswer: false, isReady: isReady, action: session.connect)
                }
            }
            // A stack, not a group: it keeps its place when empty, so the form does not jump.
            VStack {
                if !isConnecting, let problem = session.problem {
                    Text(problem)
                        .textSelection(.enabled)
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .frame(minHeight: 44, alignment: .top)
            .padding(.top, 12)
            if calls != nil { AgentLine() }
        }
        // A fixed width, so the text wraps the same however small the window is asked to be.
        // (Text told to take all the height it needs makes the whole window taller than the
        // screen when it is measured at no width.)
        .frame(width: 400)
        .padding(32)
    }
}

/// What makes an agent call: a line to give it. Works on this Mac with nothing to connect to.
private struct AgentLine: View {
    @State private var copied = false

    static let line = String(localized: "When something is ready for me to try, run `yonda call --help`, then call me and wait.")

    var body: some View {
        VStack(spacing: 10) {
            Text("Agents on this Mac can call you as you are. Tell yours how:")
                .foregroundStyle(.secondary)
            Button {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(Self.line, forType: .string)
                copied = true
                Task {
                    try? await Task.sleep(for: .seconds(2))
                    copied = false
                }
            } label: {
                Label(copied ? "Copied" : "Copy the Line for Your Agent", systemImage: copied ? "checkmark" : "doc.on.doc")
                    .contentTransition(.symbolEffect(.replace))
            }
            .buttonStyle(.glass)
            .help(Self.line)
        }
        .font(.callout)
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
