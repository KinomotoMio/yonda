import SwiftUI
import YondaCore

/// The page of a dev server, in the place a window of the host would have.
struct ServerPage: View {
    let key: PageKey
    let shown: Shown
    let notes: SessionNotes
    let leave: () -> Void

    private var page: LivePage { shown.pages.page(of: key) }
    /// Nil once nothing is served there any more.
    private var server: DevServer? { shown.server(of: key) }
    private var managing: Deeds { shown.managing(key) }

    var body: some View {
        PageArea(page: page, title: shown.title(of: key), subtitle: shown.subtitle(of: key), address: server?.address, absence: absence, notes: notes) {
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
            .task(id: Opened(address: server?.address, isStopping: isStopping)) {
                // It was let go of, and is not to come back before it is known what came of it.
                guard !isStopping else { return }
                guard let address = server?.address else { return page.left() }
                page.show(address)
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(1))
                    await page.measure()
                }
            }
            .task {
                // The other Mac tells of its own.
                while key.host == nil, !Task.isCancelled {
                    await shown.here.look()
                    try? await Task.sleep(for: .seconds(2))
                }
            }
    }

    private struct Opened: Equatable {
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
                reason: "Nothing is served on port \(String(key.port)) of \(shown.hostLabel(of: key)) any more. It appears here as soon as it is back.")
        }
        if server?.address == nil {
            return .init(
                title: "No Way to This Page", symbol: "network.slash",
                reason: "This Mac has no free port for it. Quit what uses port \(String(key.port)) here.")
        }
        return nil
    }
}

extension Shown {
    func managing(_ key: PageKey) -> Deeds { key.host == nil ? here.managing : session.managing }

    /// How the Mac it runs on is called.
    func hostLabel(of key: PageKey) -> String { key.host == nil ? String(localized: "this Mac") : session.hostLabel }

    func title(of key: PageKey) -> String {
        let server = lastServer(of: key)
        return server?.project ?? server?.process ?? "Yonda"
    }

    func subtitle(of key: PageKey) -> String {
        let address = "localhost:\(lastServer(of: key)?.localPort ?? key.port)"
        return key.host == nil ? address : String(localized: "\(address) on \(session.hostLabel)")
    }
}

/// The pages the person has looked at, kept as they left them.
@MainActor
final class ServerPages {
    private var pages: [PageKey: LivePage] = [:]
    private let make: @MainActor () -> LivePage

    init(make: @escaping @MainActor () -> LivePage = { LivePage() }) { self.make = make }

    func page(of key: PageKey) -> LivePage {
        if let page = pages[key] { return page }
        let page = make()
        pages[key] = page
        return page
    }

    /// Closes those of these ports, which are kept also while they are not shown.
    func letGo(_ ports: [UInt16], on host: String?) async {
        for (key, page) in pages where key.host == host && ports.contains(key.port) { await page.letGo() }
    }

    func drop(where isGone: (PageKey) -> Bool) {
        for (key, page) in pages where isGone(key) {
            page.stopRecording()
            pages[key] = nil
        }
    }
}
