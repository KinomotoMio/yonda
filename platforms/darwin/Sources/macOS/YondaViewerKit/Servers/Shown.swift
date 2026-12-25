import AppKit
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

/// A window of the viewer.
enum ViewerPlace: Hashable {
    case main
    case page(PageKey)
    case window(WindowPlace)
}

/// A window of the viewer that is there for one window of the other Mac. By a number of its own:
/// a display has another there after the other Mac has started again.
struct WindowPlace: Hashable, Codable {
    var host: String
    var number: Int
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
    /// The pages that have a window of their own, or are about to.
    private(set) var apart: Set<PageKey> = []
    /// The windows that are open, the one used last at the end.
    private var windows: [ViewerPlace] = []
    /// How often the way home was asked for, as far as the main window has followed.
    @ObservationIgnored var homeVisits = 0
    @ObservationIgnored let session: Session
    /// What was last served at each place.
    private var last: [PageKey: DevServer] = [:]
    /// What served each page last, for the name of one that has a window and is gone.
    private var known: [PageKey: DevServer] = [:]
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
        for managing in [session.managing, here.managing] {
            managing.inUse = { [weak self] in MainActor.assumeIsolated { self?.inUse ?? .main } }
        }
        session.managing.before = { [weak self] in MainActor.assumeIsolated { self?.before } }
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

    // MARK: Windows of their own

    /// A page can be in one place only. The main window lets go of it first, and then it is put
    /// into the window that is opened for it.
    func turnOut(_ key: PageKey) {
        apart.insert(key)
        if key == front { leave() }
    }

    /// A click opens a page in place. With Command it gets a window of its own, as in a browser,
    /// and where it has one already that comes forward.
    func opensApart(_ key: PageKey, with modifiers: NSEvent.ModifierFlags) -> Bool {
        apart.contains(key) || modifiers.contains(.command)
    }

    enum Movable: Equatable {
        case page(PageKey)
        case window(WindowInfo)
    }

    /// What the person has before them in the main window and could have in one of its own.
    var movable: Movable? {
        guard inUse == .main else { return nil }
        if let front { return server(of: front).map { !managing(front).isStopping($0) } ?? false ? .page(front) : nil }
        guard !session.first.isLost, let window = session.first.openWindowInfo, session.managing.act(on: window) == nil else { return nil }
        return .window(window)
    }

    /// Its window was closed. The page is kept, as after leaving it.
    func closed(_ key: PageKey) {
        guard apart.contains(key) else { return }
        keep(key)
        pages.page(of: key).isSilent = true
        apart.remove(key)
        tidy()
    }

    /// The main window was closed. What is in it is there again when it is opened.
    func mainClosed() {
        guard let front else { return }
        let page = pages.page(of: front)
        page.stopRecording()
        page.isSilent = true
    }

    /// The window the person is in, or was in last. What Yonda has to say or to ask is there,
    /// and not in every one.
    var inUse: ViewerPlace { windows.last ?? .main }

    func use(_ window: ViewerPlace) {
        guard windows.last != window else { return }
        windows.removeAll { $0 == window }
        windows.append(window)
        session.used(window)
    }

    /// What a window of the viewer shows of the other Mac, or is there to show.
    func remote(in window: ViewerPlace) -> RemoteWindow? {
        switch window {
        case .main: session.first
        case .page: nil
        case .window(let place): session.other(at: place)
        }
    }

    /// The window of the other Mac that the person has before them.
    private var before: UInt32? { inUse == .main && front != nil ? nil : remote(in: inUse)?.selection }

    func gone(_ window: ViewerPlace) {
        windows.removeAll { $0 == window }
        for managing in [session.managing, here.managing] { managing.gone(window) }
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

    /// What is served in the place of a page that is not there any more.
    func successor(of key: PageKey) -> DevServer? {
        let running = key.host == nil ? here.running : key.host == there ? session.servers.running : nil
        return running?.first { $0.port == key.port && PageKey($0, on: key.host) != key }
    }

    /// What served it last, for its name.
    func lastServer(of key: PageKey) -> DevServer? { known[key] }

    /// Hears what runs on a Mac now, or nil while that is not known.
    private func serving(_ running: [DevServer]?, on host: String?) {
        guard let running else { return }
        let now = Set(running.map { PageKey($0, on: host) })
        for server in running {
            let key = PageKey(server, on: host)
            if last[key.place] != server { last[key.place] = server }
            if known[key] != server { known[key] = server }
        }
        // What is back at the port the main window shows may have a window already.
        if let front, apart.contains(front) { leave() }
        let gone = (listed[host] ?? []).subtracting(now)
        listed[host] = now
        if !gone.isEmpty { stills.drop(where: gone.contains) }
        // Also without that: one that has gone before may have been in the main window until now.
        tidy()
    }

    /// Lets go of the pages that are served no more, but for those that are looked at.
    private func tidy() {
        let front = front
        func isOver(_ key: PageKey) -> Bool { key != front && !apart.contains(key) && listed[key.host].map { !$0.contains(key) } ?? false }
        pages.drop(where: isOver)
        for key in known.keys where isOver(key) { known[key] = nil }
    }

    /// The person has turned to this Mac, or to none. What was seen of another is over.
    private func turned(to host: String) {
        there = host
        func isLeft(_ key: PageKey) -> Bool { key.host != nil && key.host != host }
        // Their windows close by that.
        apart = apart.filter { !isLeft($0) }
        pages.drop(where: isLeft)
        stills.drop(where: isLeft)
        last = last.filter { !isLeft($0.key) }
        known = known.filter { !isLeft($0.key) }
        listed = listed.filter { $0.key == nil || $0.key == host }
    }
}
