import AppKit
import SwiftUI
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
        try await until { session.servers.running == nil }
        #expect(shown.server(of: key) == shop, "nobody has said that it stopped")
        #expect(PageEntries(server: shop, managing: session.managing) {}.entries == [.open, .browser, .copy])
        #expect(shown.title(of: key) == "shop")
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] }
        #expect(shown.pages.page(of: key) === page && shown.stills.stills[place] != nil)

        // It is looked at, and comes back.
        observer.serving(servers: [])
        try await until { shown.server(of: key) == nil }
        #expect(shown.front == key && shown.pages.page(of: key) === page)
        #expect(shown.stills.stills[place] == nil)
        session.disconnect()
        #expect(shown.pages.page(of: key) !== page && shown.front == nil && shown.server(of: key) == nil)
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
        let listener = try #require(session.beginConnection())
        session.finishConnection(.success(TestConnection()), for: listener)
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
}
