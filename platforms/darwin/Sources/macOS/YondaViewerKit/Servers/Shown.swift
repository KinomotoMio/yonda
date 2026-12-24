import Foundation
import Observation
import YondaCore

/// Which page it is. The same port may be another project's by now, and is another page on
/// another Mac.
struct PageKey: Hashable, Codable {
    /// The Mac it runs on as the person wrote it, or nil for this one.
    var host: String?
    var port: UInt16
    /// Where its server was started. Not the name of the project, which has the branch in it:
    /// an agent that turns to another branch has not made it another page. It is there to
    /// compare, and is neither shown nor written down.
    var folder: String?

    init(host: String?, port: UInt16, folder: String? = nil) { (self.host, self.port, self.folder) = (host, port, folder) }
    init(_ server: DevServer, on host: String?) { self.init(host: host, port: server.port, folder: server.folder) }

    /// The same port of the same Mac, whatever is served there.
    fileprivate var place: PageKey { PageKey(host: host, port: port) }
}

/// The pages of this Mac and the other as they were left, and which of them are before the
/// person. It belongs to the app and not to a window, so that closing the window and opening
/// it again loses none of it.
@MainActor
@Observable
package final class Shown {
    let here: ServersHere
    let pages: ServerPages
    let stills: Stills
    /// The other Mac, as it was written when the person turned to it. They may be writing the
    /// name of the next one by now. Empty while there is none.
    private(set) var there: String
    /// The page of this Mac's own that is in the main window.
    private(set) var pageHere: UInt16?
    /// How often the way home was asked for, as far as the main window has followed.
    @ObservationIgnored var homeVisits = 0
    @ObservationIgnored let session: Session
    /// What was last served at each place.
    private var last: [PageKey: DevServer] = [:]
    /// What was in the last list of each Mac. It stands while the connection is interrupted.
    @ObservationIgnored private var listed: [String?: Set<PageKey>] = [:]

    package convenience init(session: Session) { self.init(session: session, here: ServersHere()) }

    init(session: Session, here: ServersHere, pages: ServerPages? = nil, stills: Stills? = nil) {
        self.session = session
        there = session.host
        self.here = here
        self.pages = pages ?? ServerPages()
        self.stills = stills ?? Stills()
        // There may be no window to hear of these.
        session.turnsThere = { [weak self] in MainActor.assumeIsolated { self?.pageHere = nil } }
        session.turnsTo = { [weak self] host in MainActor.assumeIsolated { self?.turned(to: host ?? "") } }
        session.serving = { [weak self] running in MainActor.assumeIsolated { if let self { self.serving(running, on: self.there) } } }
        here.serving = { [weak self] in self?.serving($0, on: nil) }
        session.managing.letGo = { [weak self] in if let self { await self.pages.letGo($0, on: self.there) } }
        here.managing.letGo = { [weak pages = self.pages] in await pages?.letGo($0, on: nil) }
        serving(here.running, on: nil)
        serving(session.servers.running, on: there)
    }

    // MARK: What is in the main window

    /// Shows a page of this Mac's own in the main window.
    func show(here port: UInt16) {
        pageHere = port
        session.turnedToPageHere()
    }

    /// The page in the main window. It is whatever is served at that port.
    var front: PageKey? {
        pageHere.map { key(port: $0, on: nil) } ?? session.shownServer.map { key(port: $0, on: there) }
    }

    /// Shows neither a page nor a window there. The page is seen on the way out as it was left.
    func leave() {
        if let front { keep(front) }
        pageHere = nil
        session.leave()
        tidy()
    }

    private func keep(_ key: PageKey) {
        let page = pages.page(of: key)
        page.stopRecording()
        guard let address = server(of: key)?.address else { return }
        Task { await stills.keep(.init(page: key, address: address)) { await page.still() } }
    }

    // MARK: What is served

    /// The page at a port, or the one that was there last.
    func key(port: UInt16, on host: String?) -> PageKey {
        let place = PageKey(host: host, port: port)
        return last[place].map { PageKey($0, on: host) } ?? place
    }

    /// What serves a page. While the Mac cannot be asked it is taken to be there still.
    func server(of key: PageKey) -> DevServer? {
        let running = key.host == nil ? here.running : key.host == there ? session.servers.running : []
        let server = running.map { $0.first { $0.port == key.port } } ?? last[key.place]
        return server.flatMap { PageKey($0, on: key.host) == key ? $0 : nil }
    }

    /// What served it last, for its name.
    func lastServer(of key: PageKey) -> DevServer? {
        last[key.place].flatMap { PageKey($0, on: key.host) == key ? $0 : nil }
    }

    /// Hears what runs on a Mac now, or nil while that is not known.
    private func serving(_ running: [DevServer]?, on host: String?) {
        guard let running else { return }
        let now = Set(running.map { PageKey($0, on: host) })
        for server in running {
            let place = PageKey(host: host, port: server.port)
            if last[place] != server { last[place] = server }
        }
        let gone = (listed[host] ?? []).subtracting(now)
        listed[host] = now
        guard !gone.isEmpty else { return }
        stills.drop(where: gone.contains)
        tidy()
    }

    /// Lets go of the pages that are served no more, but for one that is looked at.
    private func tidy() {
        let front = front
        pages.drop { key in key != front && listed[key.host].map { !$0.contains(key) } ?? false }
    }

    /// The person has turned to this Mac, or to none. What was seen of another is over.
    private func turned(to host: String) {
        there = host
        func isLeft(_ key: PageKey) -> Bool { key.host != nil && key.host != host }
        pages.drop(where: isLeft)
        stills.drop(where: isLeft)
        last = last.filter { !isLeft($0.key) }
        listed = listed.filter { $0.key == nil || $0.key == host }
    }
}
