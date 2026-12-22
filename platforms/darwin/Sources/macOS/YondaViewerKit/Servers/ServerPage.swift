import SwiftUI
import YondaCore

/// The page of one of the host's dev servers, in the place a window of the host would have.
struct ServerPage: View {
    let port: UInt16
    /// Nil once nothing is served there any more.
    let server: DevServer?
    let hostLabel: String
    let page: LivePage

    var body: some View {
        PageArea(page: page, absence: absence)
            .task(id: server?.address) {
                guard let address = server?.address else { return page.left() }
                page.show(address)
                while !Task.isCancelled {
                    try? await Task.sleep(for: .seconds(1))
                    await page.measure()
                }
            }
    }

    private var absence: PageArea.Absence? {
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

    func page(at port: UInt16) -> LivePage {
        if let page = pages[port] { return page }
        let page = LivePage()
        pages[port] = page
        return page
    }

    func forget() { pages = [:] }
}
