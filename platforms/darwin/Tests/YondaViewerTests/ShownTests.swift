import AppKit
import SwiftUI
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Which page is shown where, and what becomes of it.
@MainActor
@Suite final class ShownTests {
    private let session = Session(
        arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
    private lazy var shown = Shown(session: session, here: ServersHere { [] })

    isolated deinit { session.disconnect() }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        #expect(done(), sourceLocation: place)
    }

    /// Never ordered in: nothing of it is seen.
    private func window(_ view: some View) -> NSWindow {
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AnyView(view))
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    private func close(_ window: NSWindow) {
        (window.contentView as? NSHostingView<AnyView>)?.rootView = AnyView(EmptyView())
        window.close()
    }

    private var main: some View { ViewerView(session: session, shown: shown) { EmptyView() } }

    /// Connected to `host`, which says what is running there through what this returns.
    private func connect(_ session: Session, _ mirrors: TestMirrors, to host: String, _ count: Int) async throws -> any ServerObserver {
        session.host = host
        session.turnsTo(host)
        session.servers.connect(host: host, sshArgs: [], remoteYonda: nil)
        let observer = try await mirrors.latest(count).observer
        observer.connected(hostname: host)
        try await until { session.servers.state == .connected }
        return observer
    }

    private static func server(_ folder: String?, port: UInt16 = 5173, project: String = "shop", localPort: UInt16 = 15173) -> DevServer {
        DevServer(project: project, process: "node", port: port, localPort: localPort, pid: 7, started: 1, folder: folder)
    }

    private struct There {
        let (mirrors, session): (TestMirrors, Session)
        let shown: Shown
    }

    private func there() -> There {
        let mirrors = TestMirrors()
        let session = Session(
            arguments: Arguments(["--host", "studio"]), servers: mirrors.servers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        return There(mirrors: mirrors, session: session, shown: Shown(session: session, here: ServersHere { [] }, stills: Stills { _ in .notAPage }))
    }

    @Test func theSamePortIsAnotherPageForAnotherProjectAndOnAnotherMac() async throws {
        let one = there(), (session, shown) = (one.session, one.shown)
        let shop = Self.server("/a/shop")
        var observer = try await connect(session, one.mirrors, to: "studio", 1)
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] }
        session.show(server: 5173)
        let key = try #require(shown.front)
        #expect(key == PageKey(host: "studio", port: 5173, folder: "/a/shop"))
        let page = shown.pages.page(of: key), picture = NSImage(size: NSSize(width: 4, height: 4))
        let place = try #require(shown.place(of: shop, on: "studio"))
        await shown.stills.keep(place) { picture }
        #expect(shown.stills.stills[place] == .picture(picture))

        // An agent turns to another branch, which is in the name of the project.
        let branch = Self.server("/a/shop", project: "shop · new-sidebar")
        observer.serving(servers: [branch])
        try await until { shown.title(of: key) == "shop · new-sidebar" }
        #expect(shown.front == key && shown.pages.page(of: key) === page && shown.stills.stills[place] != nil)

        let blog = Self.server("/a/blog", project: "blog")
        observer.serving(servers: [blog])
        try await until { shown.front != key }
        #expect(shown.pages.page(of: try #require(shown.front)) !== page)
        #expect(shown.stills.stills.isEmpty)
        #expect(shown.server(of: key) == nil && shown.title(of: key) == "Yonda")
        #expect(shown.pages.page(of: key) !== page, "it is not kept for a server that has gone")

        // The other Mac has a project of the same name and in the same folder.
        let old = shown.pages.page(of: PageKey(blog, on: "studio"))
        session.leave()
        observer = try await connect(session, one.mirrors, to: "mini", 2)
        observer.serving(servers: [blog])
        try await until { session.servers.running == [blog] }
        session.show(server: 5173)
        #expect(shown.front == PageKey(blog, on: "mini"))
        #expect(shown.pages.page(of: try #require(shown.front)) !== old)
        #expect(shown.server(of: PageKey(blog, on: "studio")) == nil)
        session.disconnect()
    }

    @Test func anInterruptionDropsNothingAndTheEndOfTheConnectionDropsAll() async throws {
        let one = there(), (session, shown) = (one.session, one.shown)
        let shop = Self.server("/a/shop"), key = PageKey(shop, on: "studio")
        let observer = try await connect(session, one.mirrors, to: "studio", 1)
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] }
        let page = shown.pages.page(of: key), place = try #require(shown.place(of: shop, on: "studio"))
        await shown.stills.keep(place) { NSImage(size: NSSize(width: 4, height: 4)) }
        session.show(server: 5173)
        observer.interrupted()
        try await until { session.servers.outage.isOn }
        #expect(session.servers.running == [shop] && shown.server(of: key) == shop, "nobody has said that it stopped")
        #expect(PageEntries(server: shop, managing: session.managing) {}.entries == [.open, .copy])
        #expect(shown.title(of: key) == "shop")
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        try await until { !session.servers.outage.isOn }
        #expect(shown.pages.page(of: key) === page && shown.stills.stills[place] != nil)

        // It is looked at, and comes back.
        observer.serving(servers: [])
        try await until { shown.server(of: key) == nil }
        #expect(shown.title(of: key) == "shop")
        #expect(shown.front == key && shown.pages.page(of: key) === page)
        #expect(shown.stills.stills[place] == nil)
        session.disconnect()
        #expect(shown.pages.page(of: key) !== page && shown.front == nil && shown.server(of: key) == nil)
    }

    /// Its scripts would go on asking the same address, which is another project's now.
    @Test func theFormerProjectsPageGoesOnceAnotherIsInItsPlace() async throws {
        let one = there(), (session, shown) = (one.session, one.shown)
        let shop = Self.server("/a/shop"), blog = Self.server("/a/blog", project: "blog")
        let observer = try await connect(session, one.mirrors, to: "studio", 1)
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] }
        session.show(server: 5173)
        weak let page = shown.pages.page(of: PageKey(shop, on: "studio"))
        observer.serving(servers: [])
        try await until { session.servers.running == [] }
        #expect(page != nil, "it is looked at, and may come back")
        observer.serving(servers: [blog])
        try await until { shown.front == PageKey(blog, on: "studio") }
        try await until { page == nil }
        session.disconnect()
    }

    @Test func aPhotographThatComesTooLateIsNotKept() async throws {
        let key = PageKey(host: nil, port: 1), place = Stills.Place(page: key, address: URL(string: "http://localhost:1")!)
        var taking: CheckedContinuation<Void, Never>?
        let stills = Stills { _ in
            await withCheckedContinuation { taking = $0 }
            return .notAPage
        }
        stills.want([place])
        try await until { taking != nil }
        stills.drop { $0 == key }
        taking?.resume()
        try await Task.sleep(for: .milliseconds(100))
        #expect(stills.stills.isEmpty)
    }

    @Test func aPageOfThisMacIsStillThereWhenTheWindowIsOpenedAgain() async throws {
        shown.show(here: 5173)
        let page = shown.pages.page(of: PageKey(host: nil, port: 5173))
        let first = window(main)
        try await until { page.view.window === first }
        close(first)
        try await until { page.view.window == nil }
        #expect(shown.pageHere == 5173)
        let second = window(main)
        try await until { page.view.window === second }
        close(second)
    }

    /// With the window closed nothing sees that, and it would open with what was left in it.
    @Test func whatWasFollowedWhileTheWindowWasClosedComesFirst() async throws {
        let listener = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(TestConnection()), for: listener)
        listener.connected(hostname: "studio")
        await flush(listener)
        shown.show(here: 5173)
        session.seek(.init(name: "Editor"))
        #expect(shown.pageHere == nil)

        shown.show(here: 5173)
        let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let calls = Calls(desk: CallDesk.open(directory: folder.path))
        calls.showHome()
        let window = window(ViewerView(session: session, calls: calls, shown: shown) { EmptyView() })
        try await until { shown.pageHere == nil }
        close(window)
    }

    // MARK: Windows of their own

    /// Outside of an app the system's way to close a window ends the test instead.
    private func apart(_ key: PageKey, _ shown: Shown, close: @escaping () -> Void = {}) -> some View {
        PageInWindow(key: key, shown: shown, main: "main", close: close)
    }

    /// Two servers of the other Mac, whose pages answer.
    private func twoServers() async throws -> (There, any ServerObserver, [DevServer], FileServer) {
        let (one, pages) = (there(), try await FileServer())
        let port = try #require(pages.address.port.map(UInt16.init))
        let servers = [Self.server("/a/shop", localPort: port), Self.server("/a/blog", port: 4000, project: "blog", localPort: port)]
        let observer = try await connect(one.session, one.mirrors, to: "studio", 1)
        observer.serving(servers: servers)
        try await until { one.session.servers.running == servers }
        return (one, observer, servers, pages)
    }

    @Test func aPageMovesIntoItsWindowAsItIsAndIsInOnePlaceOnly() async throws {
        let (one, observer, servers, pages) = try await twoServers()
        let (session, shown, key) = (one.session, one.shown, PageKey(servers[0], on: "studio"))
        defer { withExtendedLifetime(pages) { session.disconnect() } }
        session.show(server: 5173)
        let page = shown.pages.page(of: key)
        let first = window(ViewerView(session: session, shown: shown) { EmptyView() })
        try await until { page.view.window === first && page.arrivals == 1 }
        _ = try await page.view.web.evaluateJavaScript("window.words = 'half a form'; 0")

        #expect(!shown.opensApart(key, with: []) && shown.opensApart(key, with: .command) && shown.movable == .page(key))
        shown.turnOut(key)
        #expect(shown.front == nil, "the main window goes home first")
        #expect(shown.opensApart(key, with: []), "a click brings its window forward")
        let second = window(apart(key, shown))
        try await until { page.view.window === second }
        // What it left fades, and does not take it back meanwhile.
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(25))
            #expect(page.view.window === second)
        }
        #expect(shown.pages.page(of: key) === page && page.arrivals == 1)
        #expect(try await page.view.web.evaluateJavaScript("window.words") as? String == "half a form")

        // Something else is served there, and then the page again.
        observer.serving(servers: [Self.server("/a/other", project: "other"), servers[1]])
        try await until { !page.view.isInFront }
        #expect(shown.successor(of: key)?.project == "other" && shown.server(of: key) == nil)
        #expect(shown.pages.page(of: key) === page && shown.title(of: key) == "shop")
        observer.serving(servers: servers)
        try await until { page.view.isInFront && page.arrivals == 2 }
        #expect(shown.title(of: key) == "shop")

        close(second)
        try await until { page.view.window == nil }
        #expect(shown.apart.isEmpty && shown.pages.page(of: key) === page)
        close(first)
    }

    /// With a real page in a real window: what was written in it, how far it was scrolled, and that
    /// it was loaded once.
    @Test func aPageGoesOnThroughAnInterruption() async throws {
        let (one, observer, servers, pages) = try await twoServers()
        let (session, shown, key) = (one.session, one.shown, PageKey(servers[0], on: "studio"))
        defer { withExtendedLifetime(pages) { session.disconnect() } }
        let (outage, page) = (session.servers.outage, shown.pages.page(of: key))
        outage.patience = 0.2
        #expect(!shown.pages.has(key))
        session.show(server: 5173)
        let window = window(ViewerView(session: session, shown: shown) { EmptyView() })
        try await until { page.view.window === window && page.arrivals == 1 }
        #expect(shown.pages.has(key) && !shown.pages.has(PageKey(servers[1], on: "studio")))
        func ask(_ script: String) async throws -> String? { try await page.view.web.evaluateJavaScript(script) as? String }
        _ = try await ask("document.body.style.height = '5000px'; scrollTo(0, 700); window.words = 'half a form'; ''")

        observer.interrupted()
        try await until { outage.isMissed }
        #expect(shown.front == key && page.view.isInFront)
        // The person follows a link of the page, which leads nowhere now.
        page.view.web.load(URLRequest(url: URL(string: "http://127.0.0.1:1/")!))
        try await until { page.problem != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(page.view.isInFront, "the page is there all the same")

        observer.connected(hostname: "studio")
        observer.serving(servers: servers)
        try await until { !outage.isOn && page.problem == nil }
        try await Task.sleep(for: .milliseconds(300))
        #expect(shown.pages.page(of: key) === page && page.arrivals == 1 && page.view.isInFront)
        #expect(try await ask("words + ' ' + scrollY") == "half a form 700")

        // It is found at another port here now.
        let other = try await FileServer()
        var moved = servers
        moved[0].localPort = try #require(other.address.port.map(UInt16.init))
        observer.interrupted()
        try await until { outage.isOn }
        observer.connected(hostname: "studio")
        observer.serving(servers: moved)
        try await until { page.arrivals == 2 }
        #expect(page.view.web.url?.port == other.address.port)

        // And its server is gone when the Mac is back.
        observer.interrupted()
        try await until { outage.isOn }
        #expect(page.view.isInFront)
        observer.connected(hostname: "studio")
        observer.serving(servers: [servers[1]])
        try await until { !page.view.isInFront }
        #expect(shown.server(of: key) == nil && shown.front == key)
        close(window)
        withExtendedLifetime(other) {}
    }

    /// What was in a window that is closed is not gone yet, and hears that the page is wanted.
    @Test func aWindowThatWasClosedDoesNotTakeThePageFromTheNext() async throws {
        let (one, _, servers, pages) = try await twoServers()
        let (shown, key) = (one.shown, PageKey(servers[0], on: "studio"))
        defer { withExtendedLifetime(pages) { one.session.disconnect() } }
        let page = shown.pages.page(of: key)
        for _ in 0..<3 {
            shown.turnOut(key)
            let window = window(apart(key, shown))
            try await until { page.view.window === window }
            close(window)
            try await until { page.view.window == nil && shown.apart.isEmpty }
        }
    }

    /// What it plays holds only zeros, so there is nothing to hear.
    @Test func aPageIsNotHeardOnceItsWindowIsClosed() async throws {
        let (one, _, servers, pages) = try await twoServers()
        let (session, shown, key) = (one.session, one.shown, PageKey(servers[0], on: "studio"))
        defer { withExtendedLifetime(pages) { session.disconnect() } }
        let page = shown.pages.page(of: key)
        func ask(_ script: String) async throws -> Bool? { try await page.view.web.evaluateJavaScript(script) as? Bool }
        func isPlaying(_ expected: Bool, at place: SourceLocation = #_sourceLocation) async throws {
            for _ in 0..<200 where try await ask("!sound.paused") != expected { try await Task.sleep(for: .milliseconds(20)) }
            #expect(try await ask("!sound.paused") == expected, sourceLocation: place)
        }
        let begin = "sound.play().catch(() => {}); true"

        session.show(server: 5173)
        let first = window(ViewerView(session: session, shown: shown) { EmptyView() })
        try await until { page.view.window === first && page.arrivals == 1 }
        _ = try await ask("""
            const file = new DataView(new ArrayBuffer(44 + 480000)), text = (at, words) => [...words].forEach((one, i) => file.setUint8(at + i, one.charCodeAt()))
            text(0, 'RIFF'); file.setUint32(4, 36 + 480000, true); text(8, 'WAVEfmt '); file.setUint32(16, 16, true); file.setUint16(20, 1, true)
            file.setUint16(22, 1, true); file.setUint32(24, 8000, true); file.setUint32(28, 16000, true); file.setUint16(32, 2, true)
            file.setUint16(34, 16, true); text(36, 'data'); file.setUint32(40, 480000, true)
            window.sound = new Audio(URL.createObjectURL(new Blob([file], { type: 'audio/wav' }))); \(begin)
            """)
        try await isPlaying(true)
        // It goes on in a window of its own.
        shown.turnOut(key)
        let second = window(apart(key, shown))
        try await until { page.view.window === second }
        try await Task.sleep(for: .milliseconds(300))
        try await isPlaying(true)

        close(second)
        try await until { shown.apart.isEmpty }
        try await isPlaying(false)
        // A page may have a clock of its own that begins the next piece.
        _ = try await ask(begin)
        try await Task.sleep(for: .milliseconds(300))
        try await isPlaying(false)

        // It is there again as it was left, and plays when it is asked to.
        session.show(server: 5173)
        try await until { page.view.window === first }
        #expect(!page.isSilent && page.arrivals == 1)
        _ = try await ask("sound.pause(); \(begin)")
        try await isPlaying(true)
        close(first)
        try await until { page.isSilent }
        try await isPlaying(false)
    }

    @Test func leavingAMacClosesTheWindowsOfItsPagesOnly() async throws {
        let (one, _, servers, pages) = try await twoServers()
        let shown = one.shown, own = PageKey(host: nil, port: 3000, folder: "/a/own"), theirs = PageKey(servers[0], on: "studio")
        shown.turnOut(own)
        shown.turnOut(theirs)
        let (kept, left) = (shown.pages.page(of: own), shown.pages.page(of: theirs))
        var closes = 0
        let window = window(apart(theirs, shown) { closes += 1 })
        try await until { left.view.window === window }
        #expect(closes == 0)
        one.session.disconnect()
        #expect(shown.apart == [own])
        try await until { left.view.window == nil && closes == 1 }
        #expect(shown.pages.page(of: own) === kept)
        close(window)
        #expect(shown.apart == [own], "nothing is kept of what was left")
        withExtendedLifetime(pages) {}
    }

    @Test func onlyThePageInTheWindowThatIsUsedAsksAndClosingEndsWhatItRecords() async throws {
        final class Told: LivePage {
            var stops = 0
            override func stopRecording() {
                stops += 1
                super.stopRecording()
            }
            convenience init() { self.init(downloads: nil) }
        }
        let shown = Shown(session: session, here: ServersHere { [] }, pages: ServerPages { Told() })
        let keys = [PageKey(host: nil, port: 1), PageKey(host: nil, port: 2)]
        keys.forEach(shown.turnOut)
        let windows = keys.map { window(apart($0, shown)) as? PageDownloadTests.Window }
        let pages = keys.compactMap { shown.pages.page(of: $0) as? Told }
        try await until { pages.allSatisfy { $0.view.window != nil } }
        // Both are served, as far as this goes.
        for page in pages { page.view.isReplaced = false }
        windows[0]?.isInUse = false
        windows[1]?.isInUse = true
        func mayAsk(_ page: LivePage) -> Bool { page.view.isInFront && page.view.window?.isKeyWindow == true }
        #expect(pages.map(mayAsk) == [false, true])
        let stops = pages[0].stops
        pages[0].records(true)
        #expect(pages[0].stops == stops, "it goes on beside another window")
        close(try #require(windows[0]))
        try await until { pages[0].stops > stops }
        close(try #require(windows[1]))
    }

    @Test func whatIsAskedAndSaidIsInTheWindowThePersonIsIn() async throws {
        let (deeds, server) = (session.managing, Self.server("/a/shop"))
        let key = PageKey(host: nil, port: 1)
        shown.turnOut(key)
        let (first, second) = (window(main), window(apart(key, shown)))
        try await until { shown.inUse == .page(key) }
        deeds.askToStop(server)
        try await until { second.attachedSheet != nil }
        #expect(first.attachedSheet == nil)
        // It stays where it was asked.
        shown.use(.main)
        try await Task.sleep(for: .milliseconds(200))
        #expect(first.attachedSheet == nil && deeds.askedIn == .page(key))
        // With its window goes the question, and the answer is no.
        shown.gone(.page(key))
        #expect(deeds.question == nil && !deeds.isStopping(server) && shown.inUse == .main)

        deeds.confirm(.stop(server, forced: false))
        #expect(deeds.said != nil)
        #expect(SessionNotes(shown: shown).said.count == 1)
        #expect(SessionNotes(shown: shown, place: .page(key)).said.isEmpty)
        try await until { second.attachedSheet == nil }
        close(second)
        close(first)
    }

    @Test func severalWindowsShareOneLookAtThisMac() async throws {
        let looks = Mutex(0)
        let here = ServersHere {
            looks.withLock { $0 += 1 }
            return []
        }
        let begun = ContinuousClock.now
        let watching = (0..<3).map { _ in Task { await here.watch(every: .milliseconds(400)) } }
        try await until { looks.withLock { $0 } >= 3 }
        watching.forEach { $0.cancel() }
        // No more often than one that watches alone, however long this took.
        let most = Int(begun.duration(to: .now) / .milliseconds(360)) + 1
        let count = looks.withLock { $0 }
        #expect(count <= most, "\(count) looks, at most \(most)")
    }
}
