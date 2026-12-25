import SwiftUI
import YondaCore

/// The page of a dev server, in the place a window of the host would have or in a window of
/// its own.
struct ServerPage: View {
    let key: PageKey
    let shown: Shown
    let notes: SessionNotes
    /// The way back, and into a window of its own, from the main window.
    var leave: (() -> Void)?
    var turnOut: (() -> Void)?

    private var page: LivePage { shown.pages.page(of: key) }
    /// Nil once nothing is served there any more.
    private var server: DevServer? { shown.server(of: key) }
    private var managing: Deeds { shown.managing(key) }

    var body: some View {
        PageArea(page: page, title: shown.title(of: key), subtitle: shown.subtitle(of: key), address: server?.address, absence: absence, away: away, notes: notes) {
            if let leave {
                Button("All That Is Running", systemImage: "chevron.backward", action: leave)
                    .labelStyle(.iconOnly)
                    .buttonStyle(BarButton())
                    .keyboardShortcut("[")
                    .help("Back to all that is running")
            }
        } actions: {
            if let server {
                let entries = PageEntries(server: server, managing: managing, open: nil, openApart: turnOut)
                if !entries.entries.isEmpty { BarGroup { MoreMenu { entries } } }
            }
        }
            .onAppear { page.isSilent = false }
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
            .onChange(of: away == nil) { _, isBack in
                if isBack, !isStopping, let address = server?.address { page.reached(address) }
            }
            .task {
                // The other Mac tells of its own.
                if key.host == nil { await shown.here.watch(every: .seconds(2)) }
            }
    }

    private struct Opened: Equatable {
        let address: URL?
        let isStopping: Bool
    }

    private var isStopping: Bool { server.map(managing.isStopping) ?? false }

    private var away: Away? {
        guard key.host != nil, key.host == shown.there else { return nil }
        let outage = shown.session.servers.outage
        guard outage.isOn else { return nil }
        return Away(words: outage.isMissed ? "Not connected to \(shown.hostLabel(of: key)). The page is as you left it." : nil)
    }

    private var absence: PageAbsence? {
        if isStopping {
            return .init(title: "Stopping…", symbol: nil, reason: "This can take a few seconds.")
        }
        if server == nil, let other = shown.successor(of: key) {
            return .init(
                title: "Another Project Is Here Now", symbol: "arrow.triangle.swap",
                reason: "Port \(String(key.port)) of \(shown.hostLabel(of: key)) now serves \(other.project ?? other.process). This page appears here as soon as it is back.")
        }
        if server == nil {
            return .init(
                title: "This Page Has Stopped", symbol: "moon.zzz",
                reason: "Nothing is served on port \(String(key.port)) of \(shown.hostLabel(of: key)) any more. It appears here as soon as it is back.")
        }
        if let away, away.words != nil || page.problem != nil, !page.hasPage, !page.isFile {
            return .unreached(shown.hostLabel(of: key))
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
        let address = "localhost:\(lastServer(of: key)?.portHere ?? key.port)"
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

    /// Whether it is here and can be looked at without asking for it.
    func has(_ key: PageKey) -> Bool { pages[key]?.hasPage ?? false }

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
