import AppKit
import Network
import Synchronization
import SwiftUI
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Its page keeps a connection open for as long as it is there, as that of a dev server does.
private final class HoldingServer: Sendable {
    private let listener: NWListener
    private let held = Mutex<(opened: Int, closed: Int)>((0, 0))
    var opened: Int { held.withLock { $0.opened } }
    var closed: Int { held.withLock { $0.closed } }
    var address: URL { URL(string: "http://127.0.0.1:\(listener.port!.rawValue)/")! }

    init() async throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in
            connection.start(queue: .global())
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
                let isEvents = data.map { String(decoding: $0, as: UTF8.self).hasPrefix("GET /events") } ?? false
                guard isEvents else {
                    let page = "<body>page<script>new EventSource('/events')</script>"
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: \(page.utf8.count)\r\nConnection: close\r\n\r\n"
                    return connection.send(content: Data((head + page).utf8), completion: .contentProcessed { _ in connection.cancel() })
                }
                self?.held.withLock { $0.opened += 1 }
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 1\n\n"
                connection.send(content: Data(head.utf8), completion: .idempotent)
                // Nothing more comes, so this returns once the other side has closed it.
                connection.receive(minimumIncompleteLength: 1, maximumLength: 1) { _, _, _, _ in
                    self?.held.withLock { $0.closed += 1 }
                    connection.cancel()
                }
            }
        }
        let ready = Mutex(false)
        listener.stateUpdateHandler = { state in if state == .ready { ready.withLock { $0 = true } } }
        listener.start(queue: .global())
        for _ in 0..<200 where !ready.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(10)) }
        try #require(ready.withLock { $0 })
    }

    deinit { listener.cancel() }
}

@MainActor
@Suite struct DeedsTests {
    private static func server(_ port: UInt16, pid: Int32, started: UInt64? = 1, along: [UInt16] = [], agent: String? = nil) -> DevServer {
        DevServer(project: "shop", process: "node", port: port, localPort: port, pid: pid, started: started, agent: agent, along: along)
    }
    private static func window(_ id: UInt32, _ app: String = "Editor", kind: WindowKind = .window, deeds: [String] = ["close", "quit"]) -> WindowInfo {
        WindowInfo(id: id, title: "a", app: app, bundle: "test.\(app)", width: 64, height: 48, kind: kind, deeds: deeds)
    }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(done(), sourceLocation: place)
    }

    /// Stands in for the Mac that stops servers, and answers when it is told to.
    @MainActor private final class Host {
        var asked: [(port: UInt16, pid: Int32, forced: Bool)] = []
        var letGo: [[UInt16]] = []
        private var answers: [UInt16: CheckedContinuation<Stopped, Error>] = [:]

        func managed(_ running: [DevServer]) -> Deeds {
            let deeds = Deeds()
            deeds.name = { "studio" }
            deeds.letGo = { [weak self] ports in self?.goes(ports) }
            deeds.stop = { [weak self] server, forced in try await self!.stop(server, forced) }
            deeds.serving(running)
            return deeds
        }
        private func goes(_ ports: [UInt16]) {
            #expect(asked.count == letGo.count, "a page is let go of before its server is told to stop")
            letGo.append(ports)
        }
        private func stop(_ server: DevServer, _ forced: Bool) async throws -> Stopped {
            asked.append((server.port, server.pid, forced))
            return try await withCheckedThrowingContinuation { answers[server.port] = $0 }
        }
        func say(_ came: Came, _ port: UInt16, also: [UInt16] = []) {
            answers.removeValue(forKey: port)?.resume(returning: Stopped(port: port, came: came, also: also))
        }
        func breakOff(_ port: UInt16) { answers.removeValue(forKey: port)?.resume(throwing: YondaError.Failed(message: "gone")) }
    }

    // MARK: What is offered

    @Test func onlyWhatCanBeDoneIsOffered() {
        let deeds = Deeds()
        func page(_ server: DevServer) -> [PageEntries.Entry] { PageEntries(server: server, managing: deeds) {}.entries }
        #expect(page(Self.server(1, pid: 1)) == [.open, .browser, .copy, .stop])
        // Of 0.2.0, and of a server that is not one to stop.
        #expect(page(Self.server(1, pid: 1, started: nil)) == [.open, .browser, .copy])
        var unreached = Self.server(1, pid: 1)
        unreached.localPort = nil
        #expect(page(unreached) == [.open, .stop])
        #expect(PageEntries(server: Self.server(1, pid: 1), managing: deeds, open: nil).entries == [.copy, .stop])
        #expect(PageEntries(server: Self.server(1, pid: 1), managing: deeds, open: {}, openApart: {}).entries == [.open, .apart, .browser, .copy, .stop])
        #expect(PageEntries(server: Self.server(1, pid: 1), managing: deeds, open: nil, openApart: {}).entries == [.apart, .copy, .stop])

        func window(_ window: WindowInfo) -> [WindowEntries.Entry] { WindowEntries(window: window, managing: deeds, open: {}).entries }
        #expect(window(Self.window(1)) == [.open, .close, .quit])
        #expect(window(Self.window(1, deeds: ["close", "fold"])) == [.open, .close])
        #expect(window(Self.window(1, deeds: [])) == [.open])
        #expect(window(Self.window(1, kind: .display)) == [.open])
        #expect(WindowEntries(window: Self.window(1), managing: deeds).entries == [.close, .quit])
    }

    // MARK: Stopping

    @Test func stoppingAsksFirstAndShowsThatItGoesOnUntilTheListIsNew() async throws {
        let (host, server) = (Host(), Self.server(5173, pid: 7, along: [5174]))
        let deeds = host.managed([server])
        deeds.askToStop(server)
        #expect(deeds.question == .stop(server, forced: false))
        deeds.answer()
        #expect(deeds.question == nil && host.asked.isEmpty && !deeds.isStopping(server))

        deeds.askToStop(server)
        deeds.confirm(try #require(deeds.question))
        #expect(deeds.isStopping(server) && deeds.isStopping(Self.server(5174, pid: 7)), "it is one process")
        #expect(PageEntries(server: server, managing: deeds, open: {}, openApart: {}).entries == [.copy])
        try await until { host.asked.count == 1 }
        #expect(host.letGo == [[5173, 5174]])
        deeds.askToStop(server)
        #expect(deeds.question == nil)

        host.say(.closed, 5173)
        try await Task.sleep(for: .milliseconds(100))
        #expect(deeds.isStopping(server), "the list is still the old one")
        #expect(deeds.said == nil)
        // It was started again, by the person or an agent.
        let next = Self.server(5173, pid: 9)
        deeds.serving([next])
        #expect(!deeds.isStopping(next) && !deeds.isStopping(server))
    }

    @Test func theProcessThatWasSeenIsStoppedAndNotTheOneInItsPlace() async throws {
        let (host, seen) = (Host(), Self.server(5173, pid: 7))
        let deeds = host.managed([seen])
        deeds.askToStop(seen)
        deeds.serving([Self.server(5173, pid: 8)])
        deeds.confirm(try #require(deeds.question))
        try await until { host.asked.count == 1 }
        #expect(host.asked[0].pid == 7)
        host.say(.other, 5173)
        try await until { deeds.said != nil }
        #expect(deeds.said?.words == "Something else is served on port 5173 now. Nothing was stopped.")
        #expect(!deeds.isStopping(seen))
    }

    @Test func aPageStaysWhereItsServerCannotBeToldToStop() async throws {
        let (host, server) = (Host(), Self.server(5173, pid: 7))
        let deeds = host.managed([server])
        deeds.isReached = { false }
        deeds.confirm(.stop(server, forced: false))
        #expect(deeds.said?.words == "The other Mac cannot be reached right now.")
        #expect(!deeds.isStopping(server) && host.letGo.isEmpty && host.asked.isEmpty)
    }

    @Test func twoThatAreStoppedAtOnceDoNotMix() async throws {
        let (host, one, two) = (Host(), Self.server(1, pid: 1), Self.server(2, pid: 2))
        let deeds = host.managed([one, two])
        deeds.confirm(.stop(one, forced: false))
        deeds.confirm(.stop(two, forced: false))
        try await until { host.asked.count == 2 }
        host.say(.agent, 2)
        try await until { !deeds.isStopping(two) }
        #expect(deeds.isStopping(one))
        #expect(deeds.said?.words == "An agent is at work inside “shop”. It was left running.")
        host.breakOff(1)
        try await until { !deeds.isStopping(one) }
        #expect(deeds.said?.words == "Whether “shop” stopped is not known yet. The list will show it.")
    }

    @Test func oneThatHasNotStoppedCanBeForcedAfterAnotherQuestion() async throws {
        let (host, server) = (Host(), Self.server(5173, pid: 7))
        let deeds = host.managed([server])
        deeds.confirm(.stop(server, forced: false))
        try await until { host.asked.count == 1 }
        host.say(.still, 5173)
        try await until { deeds.said != nil }
        #expect(deeds.said?.words == "“shop” has not stopped yet." && deeds.said?.offer == .force(server))
        deeds.take(.force(server))
        #expect(deeds.said == nil && deeds.question == .stop(server, forced: true))
        #expect(deeds.question?.words(on: "studio") == "What it has not saved is lost.")
        deeds.confirm(try #require(deeds.question))
        try await until { host.asked.count == 2 }
        #expect(host.asked[1].forced)
        // It ended by itself meanwhile, and force had nothing left to do.
        host.say(.gone, 5173)
        try await until { deeds.said != nil }
        #expect(deeds.said?.words == "Nothing is served on port 5173 any more.")
        #expect(deeds.said?.offer == nil)
    }

    @Test func whatCanBeDoneAboutOneIsNotLostToTheNewsOfAnother() async throws {
        let (host, shop, blog) = (Host(), Self.server(1, pid: 1), DevServer(project: "blog", process: "ruby", port: 2, localPort: 2, pid: 2, started: 1))
        let deeds = host.managed([shop, blog])
        deeds.confirm(.stop(shop, forced: false))
        deeds.confirm(.stop(blog, forced: false))
        try await until { host.asked.count == 2 }
        host.say(.still, 1)
        try await until { deeds.said != nil }
        host.say(.agent, 2)
        try await until { !deeds.isStopping(blog) }
        #expect(deeds.said?.words == "“shop” has not stopped yet." && deeds.said?.offer == .force(shop))
        deeds.dismiss()
        #expect(deeds.said?.words == "An agent is at work inside “blog”. It was left running.")
        deeds.dismiss()
        #expect(deeds.said == nil)
    }

    @Test func aReasonThatIsNotKnownHereIsLeftOut() async throws {
        #expect(Deeds.reason("The host is locked.") == "That Mac is locked.")
        let window = Self.window(4)
        let (session, _, listener) = try await connected([window])
        session.managing.close(window)
        listener.acted(window: 4, what: "close", came: .stays, message: "Something new.")
        await flush(listener)
        #expect(session.managing.said?.words == "“a” is still open.")
        session.disconnect()
    }

    @Test func aLongTitleIsShortenedInASentence() {
        let long = WindowInfo(id: 1, title: String(repeating: "a", count: 60) + "end", app: "Editor", width: 1, height: 1, kind: .window)
        #expect(Deeds.Question.close(long, agents: []).title(on: "").count < 70)
        #expect(Deeds.Question.close(long, agents: []).title(on: "").contains("end”"))
    }

    @Test func thereIsNoForcingOnceThePortIsClosed() async throws {
        let (host, server) = (Host(), Self.server(5173, pid: 7))
        let deeds = host.managed([server])
        deeds.confirm(.stop(server, forced: false))
        try await until { host.asked.count == 1 }
        deeds.serving([])
        host.say(.still, 5173)
        try await until { deeds.said != nil }
        #expect(deeds.said?.offer == nil)
        #expect(deeds.said?.words == "Port 5173 is closed. What started the server is still running and may start it again.")

        // Or it closes while the button is there.
        deeds.serving([server])
        deeds.confirm(.stop(server, forced: false))
        try await until { host.asked.count == 2 }
        host.say(.still, 5173)
        try await until { deeds.said?.offer != nil }
        deeds.serving([])
        #expect(deeds.said == nil)
    }

    @Test func thePictureOfASecondCopyStaysWhenTheFirstIsQuit() async throws {
        let (one, two) = (Self.window(4), Self.window(5))
        let (session, connection, listener) = try await connected([one, two])
        listener.opened(window: 5, width: 64, height: 48, codec: "h264")
        await flush(listener)
        session.managing.confirm(.quit(one, agents: nil))
        listener.acted(window: 4, what: "quit", came: .done, message: nil)
        await flush(listener)
        #expect(session.first.openWindow == 5 && connection.recorded.closes == 0)
        // Or it was the same one, whose windows are all gone. The list may come first.
        listener.windows(windows: [])
        listener.closed(reason: "the window was closed")
        await flush(listener)
        #expect(session.first.openWindow == nil && session.problem == nil)
        session.disconnect()
    }

    @Test func eachOutcomeIsSaidPlainly() {
        let server = Self.server(5173, pid: 7)
        func said(_ came: Came, also: [UInt16] = [], forced: Bool = false) -> String? {
            Deeds.said(of: Stopped(port: 5173, came: came, also: also), server, forced: forced, isListed: true, on: "studio")?.words
        }
        #expect(said(.closed) == nil && said(.gone) == nil, "the card leaves")
        #expect(said(.closed, also: [5174]) == "“shop” stopped. What was started with it ended too: 5174.")
        #expect(said(.again) == "“shop” was started again. Something on studio keeps it running.")
        #expect(said(.again, also: [5174]) == "“shop” was started again. Something on studio keeps it running. What was started with it ended too: 5174.")
        #expect(said(.refused) == "Yonda does not stop “shop”.")
        #expect(said(.unknown) == "Whether “shop” stopped is not known yet. The list will show it.")
        #expect(Deeds.said(of: Stopped(port: 5173, came: .still, also: []), server, forced: true, isListed: true, on: "")?.offer == nil)
    }

    @Test func theQuestionSaysWhatElseGoesWithIt() {
        let question = Deeds.Question.stop(Self.server(5173, pid: 7, along: [5174], agent: "Codex"), forced: false)
        #expect(question.title(on: "studio") == "Stop “shop” on studio?")
        #expect(question.words(on: "studio") == """
            Port 5173 closes. To have it back, start it on studio or ask your agent.
            It also serves 5174.
            Codex started it and may start it again.
            """)
    }

    @Test func whatIsAnsweredAfterThePersonHasLeftIsNotSaid() async throws {
        let (host, server) = (Host(), Self.server(5173, pid: 7))
        let deeds = host.managed([server])
        deeds.confirm(.stop(server, forced: false))
        try await until { host.asked.count == 1 }
        deeds.forget()
        #expect(!deeds.isStopping(server))
        host.say(.still, 5173)
        try await Task.sleep(for: .milliseconds(100))
        #expect(deeds.said == nil)
    }

    @Test func aPageThatIsLetGoOfHoldsNoConnectionAndCanBeOpenedAgain() async throws {
        let server = try await HoldingServer()
        let page = LivePage()
        let pages = ServerPages { page }
        _ = pages.page(of: PageKey(host: nil, port: 5173))
        page.show(server.address)
        try await until { server.opened == 1 && page.arrivals == 1 }
        #expect(server.closed == 0)
        await pages.letGo([5173, 5174], on: nil)
        try await until { server.closed == 1 }
        #expect(await page.still() == nil, "an empty page is not how it looked")
        page.show(server.address)
        try await until { server.opened == 2 }
        await page.letGo()
    }

    // MARK: Closing and quitting

    private func connected(_ windows: [WindowInfo]) async throws -> (Session, TestConnection, Listener) {
        let session = Session(
            arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        let listener = try #require(session.first.beginConnection())
        let connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
        listener.connected(hostname: "studio")
        listener.windows(windows: windows)
        await flush(listener)
        return (session, connection, listener)
    }

    @Test func closingAsksOnlyWhereAnAgentIsAtWork() async throws {
        let window = Self.window(4)
        let (session, connection, listener) = try await connected([window])
        let deeds = session.managing
        deeds.close(window)
        #expect(connection.recorded.acts == [.init(window: 4, app: "test.Editor", what: "close", sure: false)])
        #expect(deeds.act(on: window) == .close && deeds.acts(on: window).isEmpty)
        deeds.close(window)
        #expect(connection.recorded.acts.count == 1, "one at a time")
        listener.acted(window: 4, what: "close", came: .agent, message: "Claude Code, Codex")
        await flush(listener)
        #expect(deeds.act(on: window) == nil && deeds.said == nil)
        let question = try #require(deeds.question)
        #expect(question == .close(window, agents: ["Claude Code", "Codex"]))
        #expect(question.title(on: "studio") == "Close “a” of Editor?")
        #expect(question.words(on: "studio") == "Claude Code and Codex are at work in Editor and may be in this window.")
        deeds.confirm(question)
        #expect(connection.recorded.acts.last == .init(window: 4, app: "test.Editor", what: "close", sure: true))
        listener.acted(window: 4, what: "close", came: .done, message: nil)
        await flush(listener)
        #expect(deeds.act(on: window) == .close, "the list is still the old one")
        listener.windows(windows: [])
        await flush(listener)
        #expect(deeds.act(on: window) == nil && deeds.said == nil)
        session.disconnect()
    }

    @Test func quittingAlwaysAsksAndGoesForAllWindowsOfTheApplication() async throws {
        let (one, two, other) = (Self.window(4), Self.window(5), Self.window(6, "Notes"))
        let (session, connection, listener) = try await connected([one, two, other])
        let deeds = session.managing
        deeds.askToQuit(one)
        #expect(connection.recorded.acts.isEmpty)
        deeds.confirm(try #require(deeds.question))
        #expect(connection.recorded.acts == [.init(window: 4, app: "test.Editor", what: "quit", sure: false)])
        #expect(deeds.act(on: two) == .quit && deeds.act(on: other) == nil)
        listener.acted(window: 4, what: "quit", came: .stays, message: "The application has no Quit in its menu.")
        await flush(listener)
        #expect(deeds.said?.words == "Editor is still running. It has no Quit in its menu.")
        #expect(deeds.act(on: two) == nil)
        session.disconnect()
        #expect(deeds.said == nil || deeds.said?.offer == nil)
    }

    @Test func whatAnApplicationAsksBeforeItQuitsIsShownOnTheDisplay() async throws {
        let (window, display) = (Self.window(4), Self.window(9, "Desktop", kind: .display))
        let (session, connection, listener) = try await connected([display, window])
        let deeds = session.managing
        // The picture of the window that was pointed at need not have the question.
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(listener)
        deeds.confirm(.quit(window, agents: nil))
        listener.acted(window: 4, what: "quit", came: .asks, message: nil)
        await flush(listener)
        #expect(deeds.said?.offer == .show(display))
        deeds.take(.show(display))
        #expect(connection.recorded.opened == [9])
        session.disconnect()
    }

    @Test func quittingWhereAnAgentIsAtWorkAsksOnceMoreAndNamesIt() async throws {
        let window = Self.window(4, "Terminal")
        let (session, connection, listener) = try await connected([window])
        let deeds = session.managing
        deeds.askToQuit(window)
        #expect(deeds.question?.words(on: "studio") == "Its windows close, and what runs in them ends.")
        deeds.confirm(try #require(deeds.question))
        listener.acted(window: 4, what: "quit", came: .agent, message: "Claude Code, Codex")
        await flush(listener)
        let question = try #require(deeds.question)
        #expect(question.title(on: "studio") == "Quit Terminal on studio?" && question.yes == "Quit")
        #expect(question.words(on: "studio") == "Claude Code and Codex are at work in Terminal and end with it.")
        #expect(deeds.said == nil && connection.recorded.acts.count == 1)
        deeds.confirm(question)
        #expect(connection.recorded.acts.last?.sure == true)
        // One that does not say which.
        #expect(Deeds.Question.quit(window, agents: []).words(on: "studio") == "An agent is at work in Terminal and ends with it.")
        session.disconnect()
    }

    @Test func whatIsAskedThereIsShownOrIsInViewAlready() async throws {
        let (one, two) = (Self.window(4), Self.window(5, "Notes"))
        let (session, connection, listener) = try await connected([one, two, Self.window(9, "Desktop", kind: .display)])
        let deeds = session.managing
        var turns = 0
        session.turnsThere = { turns += 1 }
        deeds.close(one)
        listener.acted(window: 4, what: "close", came: .asks, message: nil)
        await flush(listener)
        #expect(deeds.said?.words == "Editor asks something first." && deeds.said?.offer == .show(one))
        deeds.take(.show(one))
        #expect(connection.recorded.opened == [4] && turns == 1 && deeds.said == nil)
        for shown in [UInt32(4), 9] {
            listener.opened(window: shown, width: 64, height: 48, codec: "h264")
            await flush(listener)
            deeds.close(one)
            listener.acted(window: 4, what: "close", came: .asks, message: nil)
            await flush(listener)
            #expect(deeds.said != nil && deeds.said?.offer == nil)
        }
        deeds.close(two)
        listener.acted(window: 5, what: "close", came: .elsewhere, message: nil)
        await flush(listener)
        #expect(deeds.said?.offer == .open(two))
        listener.windows(windows: [one])
        await flush(listener)
        #expect(deeds.said == nil, "it is gone")
        session.disconnect()
    }

    /// The picture may end before or after the other Mac says that the window is closed.
    @Test(arguments: [true, false]) func closingTheWindowThatIsShownLeadsHomeWithoutAProblem(endsFirst: Bool) async throws {
        let window = Self.window(4)
        let (session, _, listener) = try await connected([window])
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(listener)
        session.managing.close(window)
        if endsFirst { listener.closed(reason: "the window was closed") }
        listener.acted(window: 4, what: "close", came: .done, message: nil)
        listener.windows(windows: [])
        if !endsFirst { listener.closed(reason: "the window was closed") }
        await flush(listener)
        #expect(session.first.openWindow == nil && session.problem == nil && session.managing.said == nil)
        // One that ends by itself is still told of.
        listener.windows(windows: [window])
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        listener.closed(reason: "the window was closed")
        await flush(listener)
        #expect(session.problem != nil)
        session.disconnect()
    }

    @Test func anotherWindowStaysInViewWhenOneIsClosed() async throws {
        let (one, two) = (Self.window(4), Self.window(5))
        let (session, connection, listener) = try await connected([one, two])
        listener.opened(window: 5, width: 64, height: 48, codec: "h264")
        await flush(listener)
        session.managing.close(one)
        listener.acted(window: 4, what: "close", came: .done, message: nil)
        await flush(listener)
        #expect(session.first.openWindow == 5 && connection.recorded.closes == 0)
        session.disconnect()
    }

    @Test func aLateAnswerIsNotKnownYetAndStillCounts() async throws {
        let (one, two) = (Self.window(4), Self.window(5, "Notes"))
        let (session, connection, listener) = try await connected([one, two])
        let deeds = session.managing
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(listener)
        deeds.patience = 0.2
        deeds.close(one)
        deeds.close(two)
        try await until { deeds.said != nil }
        #expect(deeds.said?.words == "Whether “a” closed is not known yet. The list will show it.")
        // It is under way, so it is not asked for again.
        #expect(deeds.act(on: one) == .close && deeds.act(on: two) == .close)
        deeds.close(one)
        #expect(connection.recorded.acts.count == 2)
        // The picture ends with the window, which is no news.
        listener.closed(reason: "the window was closed")
        listener.acted(window: 4, what: "close", came: .done, message: nil)
        await flush(listener)
        #expect(deeds.said == nil && session.problem == nil)
        // The other has its own time from here on, and its question is still put.
        try await until { deeds.said != nil }
        listener.acted(window: 5, what: "close", came: .agent, message: "Codex")
        await flush(listener)
        #expect(deeds.said == nil && deeds.question == .close(two, agents: ["Codex"]))
        session.disconnect()
    }

    @Test func whatIsLostWithTheConnectionIsSaid() async throws {
        let window = Self.window(4)
        let (session, _, listener) = try await connected([window])
        let deeds = session.managing
        deeds.confirm(.quit(window, agents: nil))
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(deeds.said?.words == "Whether Editor quit is not known yet. The list will show it.")
        #expect(deeds.act(on: window) == nil)
        // The person leaves, and it is of no concern any more.
        session.disconnect()
        #expect(deeds.said == nil)
    }

    @Test func oneThatTakesLongerThanTheOtherMacWaitsIsLookedForAgain() async throws {
        let window = Self.window(4)
        let (session, connection, listener) = try await connected([window])
        let deeds = session.managing
        deeds.lag = 0.1
        deeds.close(window)
        let lists = connection.recorded.lists
        listener.acted(window: 4, what: "close", came: .stays, message: nil)
        await flush(listener)
        #expect(deeds.said?.words == "“a” is still open.")
        try await until { connection.recorded.lists > lists }
        listener.windows(windows: [])
        await flush(listener)
        #expect(deeds.said == nil)
        session.disconnect()
    }

    @Test func nothingIsSentIntoAConnectionThatDoesNotCarry() async throws {
        let window = Self.window(4)
        let (session, connection, listener) = try await connected([window])
        let deeds = session.managing
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(listener)
        deeds.askToQuit(window)
        session.first.updateSilence(steady: true, elapsed: 30)
        #expect(session.first.silentSeconds != nil && deeds.acts(on: window).isEmpty)
        #expect(WindowEntries(window: window, managing: deeds, open: {}).entries == [.open])
        // The question was there before.
        deeds.confirm(try #require(deeds.question))
        #expect(connection.recorded.acts.isEmpty && deeds.said?.words == "The other Mac cannot be reached right now.")
        session.first.updateSilence(steady: true, elapsed: 0)
        #expect(deeds.acts(on: window) == [.close, .quit])
        session.disconnect()
    }

    @Test func aQuestionDoesNotTakeThePlaceOfAnother() async throws {
        let (one, two) = (Self.window(4), Self.window(5, "Notes"))
        let (session, _, listener) = try await connected([one, two])
        let deeds = session.managing
        deeds.close(one)
        deeds.askToQuit(two)
        listener.acted(window: 4, what: "close", came: .agent, message: "Codex")
        await flush(listener)
        #expect(deeds.question == .quit(two, agents: nil))
        deeds.answer()
        try await until { deeds.question == .close(one, agents: ["Codex"]) }
        // With the connection the window is out of reach.
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(deeds.question == nil)
        session.disconnect()
    }

    // MARK: How it is asked

    @Test func returnDoesNotStopAnything() async throws {
        let (session, _, _) = try await connected([])
        let here = ServersHere(list: { [] }, stop: { _, _ in throw YondaError.Failed(message: "nothing is stopped in this test") })
        let window = PageDownloadTests.Window(
            // Beyond every screen: the question comes with a window of its own.
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: ViewerView(session: session, shown: Shown(session: session, here: here)) { EmptyView() })
        window.contentView?.layoutSubtreeIfNeeded()
        for deeds in [session.managing, here.managing] {
            deeds.askToStop(Self.server(5173, pid: 7))
            try await until { window.attachedSheet?.defaultButtonCell != nil }
            #expect(window.attachedSheet?.defaultButtonCell?.title == "Cancel")
            window.attachedSheet?.defaultButtonCell?.performClick(nil)
            try await until { window.attachedSheet == nil }
            #expect(deeds.question == nil && deeds.said == nil)
        }
        window.close()
        session.disconnect()
    }
}
