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
            switch session.servers.state {
            case .failed(let problem): Text("What is running cannot be listed: \(problem)")
            case .connected where session.servers.running?.isEmpty == true:
                Text("A page an agent serves on \(session.hostLabel) appears here.")
            case .connected where session.servers.running != nil: EmptyView()
            default: Text("Looking…")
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
        if let problem = session.windowsProblem {
            HStack(spacing: 12) {
                Text(problem).foregroundStyle(.secondary).textSelection(.enabled)
                Button("Try Again", action: session.retryWindows).buttonStyle(.glass)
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
                        let isApart = session.apart(window.id) != nil
                        let entries = WindowEntries(
                            window: window, managing: session.managing, open: { session.open(window.id) }, openApart: isApart ? nil : { turnOut(window) })
                        Tile(
                            title: window.title, detail: window.kind == .window ? window.app : nil,
                            underWay: session.managing.act(on: window)?.words, hasMore: entries.entries.count > 1, isApart: isApart,
                            action: {
                                if NSApp.currentEvent?.modifierFlags.contains(.command) == true { turnOut(window) } else { session.open(window.id) }
                            }
                        ) {
                            WindowIcon(window: window)
                        } entries: {
                            entries
                        }
                    }
                }
            }
        }
    }
}

private struct WindowIcon: View {
    let window: WindowInfo

    var body: some View {
        if window.kind == .window, let picture = Applications.icon(of: Applications.installed(window.app)) {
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
                if !isConnecting, let problem = session.problem {
                    Text(problem)
                        .font(.callout)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 18)
                        .padding(.vertical, 11)
                        .glassEffect(.regular, in: .rect(cornerRadius: 22))
                        .glassEffectID("problem", in: glass)
                }
                HStack(spacing: 10) {
                    if isConnecting { connecting } else if isWriting { writing } else { resting }
                }
            }
        }
        .frame(maxWidth: 560)
        .padding(20)
        .animation(.smooth(duration: 0.35), value: isWriting)
        .animation(.smooth(duration: 0.35), value: session.phase)
        .animation(.smooth(duration: 0.35), value: session.problem)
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
        HStack(spacing: 10) {
            ProgressView().controlSize(.small)
            Text("Connecting to \(session.hostLabel)…").lineLimit(1)
        }
        .font(.title3)
        .padding(.horizontal, 18)
        .frame(height: Self.height)
        .glassEffect(.regular, in: .capsule)
        .glassEffectID("line", in: glass)
        round("Cancel", "xmark", id: "close") { session.disconnect() }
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
