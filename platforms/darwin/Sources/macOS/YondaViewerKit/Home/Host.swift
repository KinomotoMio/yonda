import AppKit
import SwiftUI
import YondaCore

/// The other Mac's pages, beside this one's.
struct HostPages: View {
    let session: Session
    let shown: Shown
    let openApart: (PageKey) -> Void
    let except: Set<UInt16>

    private var pages: [DevServer] { (session.servers.running ?? []).filter { !except.contains($0.port) } }

    var body: some View {
        Running(title: Text(verbatim: session.hostLabel), host: shown.there, servers: pages, shown: shown, open: session.show(server:), openApart: openApart) {
            EmptyView()
        } note: {
            if case .failed(let failure) = session.servers.state {
                Text("What is running cannot be listed: \(failure.said.isEmpty ? session.obstacle?.words ?? "" : failure.said)")
            } else if let running = session.servers.running {
                if running.isEmpty { Text("A page an agent serves on \(session.hostLabel) appears here.") }
            } else {
                Text("Looking…")
            }
        }
    }
}

/// The other Mac's displays and windows. They have no picture until they are opened: the
/// other Mac films only what somebody looks at.
struct HostWindows: View {
    let session: Session
    /// Opens one in a window of its own.
    let turnOut: (WindowInfo) -> Void

    private var windows: [WindowInfo] {
        session.windows.filter { $0.kind == .display } + session.windows.filter { $0.kind == .window }
    }

    var body: some View {
        if let obstacle = session.windowsObstacle, obstacle.cause != .other, session.windowsProblem != nil {
            ObstacleRow(obstacle: obstacle, tryAgain: session.retryWindows, isOnGlass: false)
                .disabled(session.servers.outage.isOn)
                .frame(maxWidth: 560, alignment: .leading)
        } else if let problem = session.windowsProblem {
            HStack(spacing: 12) {
                Text(problem).foregroundStyle(.secondary).textSelection(.enabled)
                Button("Try Again", action: session.retryWindows).buttonStyle(.glass).disabled(session.servers.outage.isOn)
            }
            .font(.callout)
        } else if !windows.isEmpty || session.isLocked {
            VStack(alignment: .leading, spacing: 16) {
                Text("Windows on \(session.hostLabel)").font(.title2.weight(.semibold))
                if session.isLocked {
                    Label(session.lockedNote, systemImage: "lock").font(.callout).foregroundStyle(.secondary)
                }
                Tiles {
                    ForEach(windows, id: \.id) { window in
                        let isApart = session.apart(window.id) != nil, isStale = session.windowsOutage.isOn
                        let entries = WindowEntries(
                            window: window, managing: session.managing, open: isStale ? nil : { session.open(window.id) }, openApart: isApart || isStale ? nil : { turnOut(window) })
                        Tile(
                            title: window.title, detail: window.appBeside,
                            underWay: session.managing.act(on: window)?.words, hasMore: entries.entries.count > 1, isApart: isApart,
                            action: {
                                if NSApp.currentEvent?.modifierFlags.contains(.command) == true { turnOut(window) } else { session.open(window.id) }
                            }
                        ) {
                            WindowIcon(window: window)
                        } entries: {
                            entries
                        }
                        .allowsHitTesting(!isStale)
                        .outOfReach(session.windowsOutage.isMissed)
                    }
                }
            }
        }
    }
}

private struct WindowIcon: View {
    let window: WindowInfo

    var body: some View {
        if window.kind == .window, let picture = Applications.icon(for: window) {
            Image(nsImage: picture).resizable()
        } else {
            Image(systemName: window.kind == .display ? "display" : "macwindow")
                .font(.system(size: 20))
                .foregroundStyle(.secondary)
        }
    }
}

/// The way to another Mac: glass over what is on this one. It opens into the line to write
/// its name in, and closes into how the connection is coming along.
struct HostLine: View {
    @Bindable var session: Session
    @State private var isWriting = false
    @FocusState private var focused: Bool
    @Namespace private var glass

    private static let height: CGFloat = 44
    private var isConnecting: Bool { session.phase == .connecting }
    private var isReady: Bool { !session.host.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        GlassEffectContainer(spacing: 10) {
            VStack(spacing: 10) {
                inTheWay
                HStack(spacing: 10) {
                    if session.servers.outage.isMissed { unreached } else if isConnecting { connecting } else if isWriting { writing } else { resting }
                }
            }
        }
        .frame(maxWidth: 560)
        .padding(20)
        .animation(.smooth(duration: 0.35), value: isWriting)
        .animation(.smooth(duration: 0.35), value: session.phase)
        .animation(.smooth(duration: 0.35), value: session.problem)
        .animation(.smooth(duration: 0.35), value: session.unreached)
        .onChange(of: failed?.cause == .noSuchName, initial: true) { _, isUnknown in
            // The name is what is to be changed.
            if isUnknown { (isWriting, focused) = (true, true) }
        }
    }

    /// Why there is no connection, when none is being made.
    private var failed: Obstacle? { isConnecting ? nil : session.obstacle }

    @ViewBuilder private var inTheWay: some View {
        if session.servers.outage.isMissed {
            if let obstacle = session.unreachedNote { note { ObstacleRow(obstacle: obstacle) } }
        } else if let obstacle = failed {
            note { ObstacleRow(obstacle: obstacle, tryAgain: session.connect) }
        } else if let obstacle = session.unreachedNote {
            note { ObstacleRow(obstacle: obstacle) }
        } else if !isConnecting, let problem = session.problem {
            note { Text(problem).font(.callout).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
        }
    }

    private func note(@ViewBuilder _ content: () -> some View) -> some View {
        content()
            .padding(.horizontal, 18)
            .padding(.vertical, 11)
            .glassEffect(.regular, in: .rect(cornerRadius: 22))
            .glassEffectID("problem", in: glass)
    }

    @ViewBuilder private var resting: some View {
        piece("line", action: { isWriting = true; focused = true }) {
            Label("Connect to Another Mac", systemImage: "plus")
        }
        ForEach(session.recentHosts.prefix(3), id: \.self) { host in
            piece(host, action: { session.connect(to: host) }) {
                Label { Text(verbatim: host).lineLimit(1) } icon: { Image(systemName: "desktopcomputer") }
            }
            .contextMenu { Button("Remove from Recents") { session.forget(host) } }
        }
    }

    @ViewBuilder private var writing: some View {
        TextField("Mac", text: $session.host, prompt: Text("name or user@address, as for ssh").foregroundStyle(.primary.opacity(0.6)))
            .textFieldStyle(.plain)
            .labelsHidden()
            .font(.title3)
            .focused($focused)
            .onSubmit(session.connect)
            .onExitCommand { isWriting = false }
            .padding(.horizontal, 18)
            .frame(height: Self.height)
            .contentShape(.capsule)
            .onTapGesture { focused = true }
            .glassEffect(.regular, in: .capsule)
            .glassEffectID("line", in: glass)
        round("Connect", "arrow.right", id: "go", action: session.connect).disabled(!isReady)
        round("Cancel", "xmark", id: "close") { isWriting = false }
    }

    @ViewBuilder private var connecting: some View {
        underWay(Text(verbatim: session.connectingWords)).help(session.unreached?.said ?? "")
        round("Cancel", "xmark", id: "close") { session.disconnect() }
    }

    /// It was connected, and is to be again. The time in it goes on without anything else changing.
    @ViewBuilder private var unreached: some View {
        TimelineView(.everyMinute) { _ in underWay(Text(verbatim: session.unreachedWords)) }
        round("Disconnect", "xmark", id: "close") { session.disconnect() }
            .help("Disconnect from \(session.hostLabel)")
    }

    private func underWay(_ words: Text) -> some View {
        UnderWayLine(words: words, height: Self.height)
            .glassEffect(.regular, in: .rect(cornerRadius: Self.height / 2))
            .glassEffectID("line", in: glass)
    }

    private func piece(_ id: String, action: @escaping () -> Void, @ViewBuilder label: () -> some View) -> some View {
        Button(action: action) {
            label()
                .font(.title3)
                .padding(.horizontal, 18)
                .frame(height: Self.height)
                .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .capsule)
        .glassEffectID(id, in: glass)
    }

    private func round(_ title: LocalizedStringKey, _ symbol: String, id: String, action: @escaping () -> Void) -> some View {
        Button(title, systemImage: symbol, action: action)
            .labelStyle(.iconOnly)
            .font(.system(size: 17, weight: .medium))
            .frame(width: Self.height, height: Self.height)
            .contentShape(.circle)
            .buttonStyle(.plain)
            .glassEffect(.regular.interactive(), in: .circle)
            .glassEffectID(id, in: glass)
    }
}

/// How the connection is coming along. The address of a Mac may be long, and what matters is said
/// after it, so there is a second line for that.
struct UnderWayLine: View {
    let words: Text
    let height: CGFloat

    var body: some View {
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            words.lineLimit(2).fixedSize(horizontal: false, vertical: true)
        }
        .font(.title3)
        .padding(.horizontal, 18)
        .padding(.vertical, 9)
        .frame(minHeight: height)
    }
}
