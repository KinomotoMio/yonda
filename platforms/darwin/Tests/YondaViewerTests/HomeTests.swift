import AppKit
import Foundation
import Network
import SwiftUI
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Answers every request by its path, on a port of its own.
private final class SmallServer: Sendable {
    private let listener: NWListener

    init() async throws {
        let listener = try NWListener(using: .tcp, on: .any)
        self.listener = listener
        listener.newConnectionHandler = { connection in
            connection.start(queue: .global())
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
                let path = data.flatMap { String(data: $0, encoding: .utf8) }?.split(separator: " ").dropFirst().first ?? ""
                let (status, type, body) =
                    switch path {
                    case "/": ("200 OK", "text/html", "<body style='margin:0;background:#0a0'>")
                    case "/api": ("200 OK", "application/json", "{}")
                    default: ("404 Not Found", "text/html", "<h1>nothing</h1>")
                    }
                let answer = "HTTP/1.1 \(status)\r\nContent-Type: \(type)\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
                connection.send(content: Data(answer.utf8), completion: .contentProcessed { _ in connection.cancel() })
            }
        }
        await withCheckedContinuation { (ready: CheckedContinuation<Void, Never>) in
            listener.stateUpdateHandler = { if case .ready = $0 { ready.resume() } }
            listener.start(queue: .global())
        }
        listener.stateUpdateHandler = nil
    }

    deinit { listener.cancel() }

    func address(_ path: String) throws -> URL {
        let port = try #require(listener.port).rawValue
        return try #require(URL(string: "http://localhost:\(port)\(path)"))
    }
}

@MainActor
@Suite struct HomeTests {
    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<800 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        Issue.record("waited twenty seconds")
    }

    @Test func aPageIsToldFromWhatHasNone() async throws {
        let server = try await SmallServer()
        func place(_ path: String) throws -> Stills.Place { .init(page: PageKey(host: nil, port: 1), address: try server.address(path)) }
        let (page, api, gone) = (try place("/"), try place("/api"), try place("/gone"))
        let stills = Stills()
        stills.want([page, api, gone])
        try await until { stills.stills.count == 3 }
        #expect(stills.stills[api] == .notAPage)
        #expect(stills.stills[gone] == .notAPage)
        guard case .picture(let picture) = stills.stills[page] else { Issue.record("no picture of the page"); return }
        let pixels = try #require(picture.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:)))
        let colour = try #require(pixels.colorAt(x: pixels.pixelsWide / 2, y: pixels.pixelsHigh / 2)?.usingColorSpace(.sRGB))
        #expect(colour.greenComponent > 0.5 && colour.redComponent < 0.3)
    }

    @Test func aPageIsLoadedOnceAndNeverAfterThePersonHasBeenThere() async throws {
        func place(_ port: UInt16) -> Stills.Place { .init(page: PageKey(host: nil, port: port), address: URL(string: "http://localhost:\(port)")!) }
        let (one, two) = (place(1), place(2))
        var loaded: [URL] = []
        let stills = Stills { page in
            loaded.append(page)
            return .notAPage
        }
        stills.want([one, two])
        try await until { loaded.count == 2 }
        // The window looks again whenever anything changes. That alone loads nothing.
        stills.want([one, two])
        try await Task.sleep(for: .milliseconds(50))
        #expect(loaded == [one, two].map(\.address))
        stills.want([one, two], age: 0)
        try await until { loaded.count == 4 }

        let left = NSImage(size: NSSize(width: 4, height: 4))
        await stills.keep(one) { left }
        stills.want([one, two], age: 0)
        try await until { loaded.count == 5 }
        #expect(loaded.last == two.address)
        #expect(stills.stills[one] == .picture(left))
    }

    /// That nothing runs is said of what was looked at only, and not while a Mac is out of reach.
    @Test func nothingIsRunningOnlyWhereThatIsKnown() {
        func said(_ phase: ConnectionPhase, takesCalls: Bool = true, here: Int? = 0, waits: Bool = false) -> Home.Emptiness? {
            Home.emptiness(phase: phase, takesCalls: takesCalls, here: here, waits: waits)
        }
        #expect(said(.idle) == .nothingRuns)
        #expect(said(.idle, here: nil) == nil && said(.idle, here: 2) == nil && said(.idle, waits: true) == nil)
        // The first connection is being made, or one that was lost is made again.
        #expect(said(.connecting) == nil)
        #expect(said(.connected) == nil, "the other Mac says so on its own shelf")
        #expect(said(.idle, takesCalls: false, here: nil) == .noMac)
        #expect(said(.connecting, takesCalls: false, here: nil) == nil)
    }

    @Test func aLongOutageSaysSinceWhen() {
        let since = Date(timeIntervalSince1970: 1_800_000_000)
        func words(_ minutes: Double) -> String { Session.unreachedWords("studio", since: since, now: since + minutes * 60) }
        #expect(words(0) == "studio cannot be reached. Trying again…" && words(29.9) == words(0))
        #expect(words(30) == "studio has been out of reach since \(CallMenu.time(since)). Still trying…")
        #expect(Session.unreachedWords("studio", since: nil, now: since) == words(0))
    }

    /// Beside the button that ends it, in the narrowest window.
    @Test func whatIsSaidOfALongAddressIsNotCutOff() {
        func height(_ words: String) -> CGFloat {
            NSHostingController(rootView: UnderWayLine(words: Text(verbatim: words), height: 44)).sizeThatFits(in: CGSize(width: 506, height: 1000)).height
        }
        #expect(height("studio does not answer. Trying again…") == 44)
        #expect(height("anna@build-machine-berlin.example.com has been out of reach since 15:23. Still trying…") > 50)
    }

    @Test func aProjectIsNamedWithoutItsBranch() {
        let there = DevServer(project: "shop · agent/new-sidebar", process: "node", port: 5174, localPort: 5174, pid: 1)
        #expect(there.name == "shop" && there.branch == "agent/new-sidebar")
        let plain = DevServer(project: nil, process: "ruby", port: 4000, localPort: nil, pid: 1)
        #expect(plain.name == "ruby" && plain.branch == nil && plain.address == nil)
    }

    @Test func leavingAPageKeepsTheConnection() {
        let session = Session(arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(), player: TestPlayer())
        session.show(server: 5173)
        #expect(session.shownServer == 5173)
        session.leave()
        #expect(session.shownServer == nil)
    }
}

/// A page as it is found on a slow way there: it has loaded, and draws itself later.
@Suite struct StillTests {
    private func page(_ script: String, _ body: String = "") throws -> URL {
        let html = "<!doctype html><meta charset=utf-8><body style='margin:0;background:white'>\(body)<script>\(script)</script>"
        return try #require(URL(string: "data:text/html;base64," + Data(html.utf8).base64EncodedString()))
    }

    @MainActor @Test func aPageIsPhotographedOnceSomethingIsOnIt() async throws {
        let late = try page("setTimeout(() => document.body.innerHTML = '<h1>Sign in</h1>', 2000)")
        guard case .picture(let picture) = await Stills.photograph(late) else { return #expect(Bool(false), "no picture") }
        #expect(Stills.content(of: picture) == .something)
    }

    @MainActor @Test func aPageThatStaysEmptyHasNoPicture() async throws {
        #expect(await Stills.photograph(try page("")) == nil)
    }

    @MainActor @Test func oneSmallLineIsNotNothing() async throws {
        let line = try page("", "<p style='font: 12px sans-serif; color: #999; margin: 300px'>Loading failed</p>")
        #expect(await Stills.photograph(line) != nil)
    }
}
