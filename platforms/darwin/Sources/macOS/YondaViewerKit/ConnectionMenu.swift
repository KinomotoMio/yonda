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
        switch session.phase {
        case .idle:
            EmptyView()
        case .connecting:
            Text("Connecting to \(session.hostLabel)…")
            Button("Stop Connecting") { session.disconnect() }
        case .connected:
            Section("Running on \(session.hostLabel)") {
                let running = (session.servers.running ?? []).filter { $0.address != nil }
                ForEach(running.prefix(12), id: \.port) { server in
                    Button("\(server.project ?? server.process)  \(String(server.localPort ?? server.port))") {
                        if let address = server.address { openURL(address) }
                    }
                }
                if running.isEmpty { Text("Nothing") }
            }
            Button("Disconnect from \(session.hostLabel)") { session.disconnect() }
        }
    }
}
