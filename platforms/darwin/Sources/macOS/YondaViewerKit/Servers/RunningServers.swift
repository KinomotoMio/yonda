import AppKit
import SwiftUI
import YondaCore

/// What is running on the host, at the top of the sidebar.
struct RunningServers: View {
    let servers: HostServers
    let hostLabel: String

    var body: some View {
        Section("Running") {
            switch servers.state {
            case .failed(let problem):
                note("What is running cannot be listed: \(problem)")
            case .connecting, .off:
                note("Looking…")
            case .connected:
                if let running = servers.running {
                    ForEach(running, id: \.port) { server in
                        ServerRow(server: server).tag(SidebarItem.server(server.port))
                    }
                    if running.isEmpty { note("A page an agent serves on \(hostLabel) appears here.") }
                } else {
                    note("Looking…")
                }
            }
        }
    }

    private func note(_ text: LocalizedStringKey) -> some View {
        Text(text)
            .font(.callout)
            .foregroundStyle(.tertiary)
            .wrapsInSidebar()
            .selectionDisabled()
    }
}

private struct ServerRow: View {
    let server: DevServer
    @Environment(\.openURL) private var openURL

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name)
                    .lineLimit(1)
                if let branch = server.branch {
                    // In a line of text, so that it sits on the text's own baseline.
                    Text("\(Image(systemName: "arrow.triangle.branch")) \(branch)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            Spacer(minLength: 0)
            Text(verbatim: String(server.port))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.tertiary)
        }
        .padding(.vertical, 2)
        .help(help)
        .contextMenu {
            if let address = server.address {
                Button("Open in Browser") { openURL(address) }
                Button("Copy Address") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(address.absoluteString, forType: .string)
                }
            }
        }
    }

    private var help: Text {
        guard let address = server.address?.absoluteString else { return Text("This Mac has no free port for it") }
        return server.localPort == server.port ? Text(verbatim: address) : Text("\(address), because port \(String(server.port)) is in use on this Mac")
    }
}

extension DevServer {
    /// The project, without the branch that follows it in a worktree.
    var name: String { parts.first ?? process }
    var branch: String? { parts.count == 2 ? parts[1] : nil }

    private var parts: [String] { project?.split(separator: " · ", maxSplits: 1).map(String.init) ?? [] }
}
