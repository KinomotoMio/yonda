import SwiftUI
import YondaCore

/// The Mac this one is connected to, in the menu bar item's menu: what is running there is a
/// click away, also with no window open.
public struct ConnectionMenu: View {
    private let session: Session
    @Environment(\.openURL) private var openURL

    public init(session: Session) {
        self.session = session
    }

    public var body: some View {
        if session.servers.outage.isMissed {
            Text(verbatim: session.unreachedNote?.words ?? session.unreachedWords)
            disconnect
        } else {
            connection
        }
    }

    private var disconnect: some View { Button("Disconnect from \(session.hostLabel)") { session.disconnect() } }

    @ViewBuilder private var connection: some View {
        switch session.phase {
        // A moment without a network shows nothing.
        case .connecting where session.isKnown: running
        case .idle:
            EmptyView()
        case .connecting:
            Text(verbatim: session.unreachedNote?.words ?? session.connectingWords)
            Button("Stop Connecting") { session.disconnect() }
        case .connected:
            running
        }
    }

    @ViewBuilder private var running: some View {
        Section("Running on \(session.hostLabel)") {
            let running = (session.servers.running ?? []).filter { $0.address != nil }
            ForEach(running.prefix(12), id: \.port) { server in
                Button("\(server.project ?? server.process)  \(String(server.portHere))") {
                    if let address = server.address { openURL(address) }
                }
            }
            if running.isEmpty { Text("Nothing") }
        }
        disconnect
    }
}
