import SwiftUI
import YondaCore

/// The page of a dev server, in the place a window of the host would have.
struct ServerPage: View {
    let port: UInt16
    /// Nil once nothing is served there any more.
    let server: DevServer?
    let hostLabel: String
    let page: LivePage
    let title: String
    let subtitle: String
    let notes: SessionNotes
    let managing: Deeds
    let leave: () -> Void

    var body: some View {
        PageArea(page: page, title: title, subtitle: subtitle, address: server?.address, absence: absence, notes: notes) {
            Button("All That Is Running", systemImage: "chevron.backward", action: leave)
                .labelStyle(.iconOnly)
                .buttonStyle(BarButton())
                .keyboardShortcut("[")
                .help("Back to all that is running")
        } actions: {
            if let server {
                let entries = PageEntries(server: server, managing: managing, open: nil)
                if !entries.entries.isEmpty { BarGroup { MoreMenu { entries } } }
            }
        }
            .onDisappear(perform: page.stopRecording)
            .task(id: Shown(address: server?.address, isStopping: isStopping)) {
                // It was let go of, and is not to come back before it is known what came of it.
                guard !isStopping else { return }
                guard let address = server?.address else { return page.left() }
                page.show(address)
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(1))
                    await page.measure()
                }
            }
    }

    private struct Shown: Equatable {
        let address: URL?
        let isStopping: Bool
    }

    private var isStopping: Bool { server.map(managing.isStopping) ?? false }

    private var absence: PageAbsence? {
        if isStopping {
            return .init(title: "Stopping…", symbol: nil, reason: "This can take a few seconds.")
        }
        if server == nil {
            return .init(
                title: "This Page Has Stopped", symbol: "moon.zzz",
                reason: "Nothing is served on port \(String(port)) of \(hostLabel) any more. It appears here as soon as it is back.")
        }
        if server?.address == nil {
            return .init(
                title: "No Way to This Page", symbol: "network.slash",
                reason: "This Mac has no free port for it. Quit what uses port \(String(port)) here.")
        }
        return nil
    }
}

/// The pages the person has looked at, kept as they left them.
@MainActor
@Observable
final class ServerPages {
    @ObservationIgnored private var pages: [UInt16: LivePage] = [:]
    @ObservationIgnored private let make: @MainActor () -> LivePage

    init(make: @escaping @MainActor () -> LivePage = { LivePage() }) { self.make = make }

    func page(at port: UInt16) -> LivePage {
        if let page = pages[port] { return page }
        let page = make()
        pages[port] = page
        return page
    }

    /// Closes those of these ports, which are kept also while they are not shown.
    func letGo(_ ports: [UInt16]) async {
        for port in ports { await pages[port]?.letGo() }
    }

    func forget() { pages = [:] }
}
