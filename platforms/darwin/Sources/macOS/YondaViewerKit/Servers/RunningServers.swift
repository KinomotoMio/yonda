import AppKit
import SwiftUI
import YondaCore

/// What is running on the host, at the top of the sidebar: a click opens it in the browser.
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
                    ForEach(running, id: \.port) { ServerRow(server: $0, hostLabel: hostLabel) }
                    if running.isEmpty { note("A page an agent serves on \(hostLabel) appears here.") }
                } else {
                    note("Looking…")
                }
            }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.callout)
            .foregroundStyle(.tertiary)
            .selectionDisabled()
    }
}

private struct ServerRow: View {
    let server: DevServer
    let hostLabel: String
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button {
            if let address = server.address { openURL(address) }
        } label: {
            Label {
                VStack(alignment: .leading, spacing: 1) {
                    Text(server.project ?? server.process)
                        .lineLimit(1)
                    Text(place)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            } icon: {
                Image(systemName: "globe")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(server.address == nil)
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
        .accessibilityHint(server.address == nil ? "" : "Opens in the browser")
    }

    private var place: String {
        switch server.localPort {
        case server.port: "localhost:\(server.port)"
        case let port?: "localhost:\(port), \(server.port) there"
        case nil: "\(server.port) there, no free port here"
        }
    }

    private var help: String {
        switch server.localPort {
        case nil: "Quit what uses port \(server.port) on this Mac to open it here."
        case server.port: "Open \(server.process) on \(hostLabel) in the browser"
        case _: "Port \(server.port) is in use on this Mac, so \(hostLabel)’s is at another one here."
        }
    }
}
