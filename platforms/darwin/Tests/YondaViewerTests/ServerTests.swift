import Foundation
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Stands in for ssh: keeps the observer, so a test can say what the host says.
final class TestMirrors: Sendable {
    final class Mirror: ServerMirrorProtocol, @unchecked Sendable {
        let stopped = Mutex(false)
        let answers = Mutex<[(number: UInt32, answer: Answer, picture: Data?)]>([])
        let pictures = Mutex<[UInt32: Data]>([:])
        func reportActivity(activity: ViewerActivity) {}
        func picture(number: UInt32) throws -> Data {
            guard let png = pictures.withLock({ $0[number] }) else { throw CocoaError(.fileNoSuchFile) }
            return png
        }

        func answer(number: UInt32, answer: Answer, picture: Data?) { answers.withLock { $0.append((number, answer, picture)) } }
        func putOff(number: UInt32, seconds: UInt64?) throws { throw YondaError.Failed(message: "unknown command") }
        func stopServer(port: UInt16, pid: Int32, started: UInt64, forced: Bool) throws -> Stopped { throw YondaError.Failed(message: "unknown command") }
        func stop() { stopped.withLock { $0 = true } }
    }
    let made = Mutex<[(observer: any ServerObserver, mirror: Mirror)]>([])

    /// Whether each was said to have been reached before.
    let known = Mutex<[Bool]>([])

    func servers() -> HostServers {
        HostServers { _, _, _, isKnown, observer in
            self.known.withLock { $0.append(isKnown) }
            let mirror = Mirror()
            self.made.withLock { $0.append((observer, mirror)) }
            return mirror
        }
    }

    @MainActor func latest(_ count: Int) async throws -> (observer: any ServerObserver, mirror: Mirror) {
        try await until { self.made.withLock { $0.count } >= count }
        return made.withLock { $0[count - 1] }
    }
}

@MainActor
private func until(_ done: () -> Bool) async throws {
    let limit = ContinuousClock.now.advanced(by: .seconds(20))
    while !done() {
        if ContinuousClock.now >= limit { throw YondaError.Failed(message: "it never happened") }
        try await Task.sleep(for: .milliseconds(5))
    }
}

@MainActor
@Suite struct ServerTests {
    private let shop = DevServer(project: "shop · new-sidebar", process: "node", port: 5173, localPort: 15173, pid: 7)

    @Test func aHostThatIsNotSharingStillShowsWhatIsRunning() async throws {
        let mirrors = TestMirrors()
        let session = Session(arguments: Arguments(["--host", "1"]), servers: mirrors.servers(), clipboard: SharedClipboard(), player: TestPlayer())
        let windows = try #require(session.first.beginConnection())
        session.servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        #expect(session.phase == .connecting)

        windows.events.resume()
        windows.disconnected(failure: ConnectionFailure(kind: .refused, message: "studio is not sharing its windows"))
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] && session.windowsProblem != nil }

        #expect(session.phase == .connected)
        #expect(session.hostLabel == "studio")
        #expect(session.windowsProblem == "studio is not sharing its windows")
        #expect(session.first.notice == nil)
        #expect(shop.address?.absoluteString == "http://localhost:15173")
        session.disconnect()
        #expect(session.phase == .idle)
        #expect(session.servers.running == nil)
    }

    @Test func aPortIsSaidAsTheOneThatWorksHere() {
        #expect(shop.portHere == 15173 && shop.ports == "15173 → 5173")
        #expect(shop.portNote(on: "studio") == "localhost:15173\nPort 5173 on studio")
        let same = DevServer(project: "shop", process: "node", port: 5173, localPort: 5173, pid: 7)
        #expect(same.portHere == 5173 && same.ports == "5173" && same.portNote(on: "studio") == nil)
        // There is no way to it, so there is no other number.
        let none = DevServer(project: "shop", process: "node", port: 5173, localPort: nil, pid: 7)
        #expect(none.ports == "5173" && none.portNote(on: "studio") == nil)
    }

    @Test func whatWasRunningStandsUntilTheHostSaysOtherwise() async throws {
        let mirrors = TestMirrors()
        let servers = mirrors.servers()
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        observer.connected(hostname: nil)
        observer.serving(servers: [shop])
        observer.interrupted()
        try await until { servers.outage.isOn }
        #expect(servers.running == [shop] && servers.state == .connecting)
        // It answers before it has looked what is running.
        observer.connected(hostname: nil)
        try await until { servers.state == .connected }
        #expect(servers.running == [shop] && servers.outage.isOn)
        observer.serving(servers: [])
        try await until { servers.running == [] }
        #expect(!servers.outage.isOn)
        observer.interrupted()
        observer.ended(problem: ServerFailure(trouble: .other, said: "gone"))
        try await until { servers.state == .failed(ServerFailure(trouble: .other, said: "gone")) }
        #expect(servers.running == nil && !servers.outage.isOn)
    }

    @Test func aHostThatDoesNotAnswerIsStillBeingConnectedTo() async throws {
        let mirrors = TestMirrors(), servers = mirrors.servers()
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil, isKnown: true)
        let (observer, mirror) = try await mirrors.latest(1)
        #expect(mirrors.known.withLock { $0 } == [true])
        let asleep = ServerFailure(trouble: .unreachable, said: "Operation timed out")
        observer.unreached(problem: asleep)
        try await until { servers.unreached == asleep }
        #expect(servers.state == .connecting && !servers.outage.isOn, "there is nothing to stand meanwhile")
        observer.connected(hostname: "studio")
        try await until { servers.state == .connected }
        #expect(servers.unreached == nil)
        servers.disconnect()
        try await until { mirror.stopped.withLock { $0 } }

        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let again = try await mirrors.latest(2).observer
        #expect(mirrors.known.withLock { $0 } == [true, false])
        again.unreached(problem: asleep)
        try await until { servers.unreached != nil }
        servers.disconnect()
        #expect(servers.unreached == nil && servers.state == .off)
    }

    @Test func aBlinkOfTheNetworkIsNotSpokenOf() async throws {
        let mirrors = TestMirrors(), servers = mirrors.servers(), outage = servers.outage
        #expect(outage.patience == 1.5)
        outage.patience = 1
        var misses = 0
        outage.missed = { misses += 1 }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        observer.connected(hostname: nil)
        try await until { servers.state == .connected }
        observer.interrupted()
        try await until { servers.state == .connecting }
        #expect(!outage.isOn, "nothing was known yet that could stand")
        observer.connected(hostname: nil)
        observer.serving(servers: [shop])
        observer.interrupted()
        try await until { outage.isOn }
        observer.connected(hostname: nil)
        observer.serving(servers: [shop])
        try await until { !outage.isOn }
        observer.interrupted()
        try await until { outage.isOn }
        // The time of the one before is not counted.
        try await Task.sleep(for: .milliseconds(500))
        let since = outage.since
        observer.connected(hostname: nil)
        observer.interrupted()
        try await until { outage.isMissed }
        #expect(misses == 1 && outage.since == since, "one that goes on began when it began")
        servers.disconnect(andWait: true)
        #expect(!outage.isMissed && servers.running == nil)
    }

    @Test func callsKeepTheirPlaceWhileTheirMacIsOutOfReach() async throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let (mirrors, calls) = (TestMirrors(), Calls(desk: CallDesk.open(directory: directory.path)))
        let servers = mirrors.servers()
        servers.waitsForCalls = 0.2
        calls.follow(servers) { "studio" }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        func call(_ number: UInt32, _ page: Page?) -> Call {
            Call(number: number, at: UInt64(number), question: "?", wants: .answer, page: page, project: "shop", servedFrom: nil, caller: nil)
        }
        let page = Page(port: 5173, connectHost: "::1", path: "/")
        let all = [
            HostCall(call: call(1, page), state: .waiting, standing: .same, localPort: 15173),
            HostCall(call: call(2, Page(port: 5174, connectHost: "::1", path: "/")), state: .waiting, standing: .gone, localPort: nil),
            HostCall(call: call(3, nil), state: .waiting, standing: .same, localPort: nil),
        ]
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        observer.calling(calls: all)
        try await until { calls.waiting.count == 3 }
        #expect(calls.waiting.map(\.isOutOfReach) == [false, false, false])
        observer.interrupted()
        try await until { calls.waiting.allSatisfy(\.isOutOfReach) }
        #expect(calls.waiting.count == 3 && calls.waiting[0].address == nil)
        #expect(await calls.standings(of: calls.waiting[0]) == [.same], "nobody has said that it stopped")
        #expect(await calls.standings(of: calls.waiting[1]) == [.gone])
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        observer.calling(calls: all)
        try await until { !calls.waiting.contains(where: \.isOutOfReach) }
        #expect(calls.waiting[0].address != nil)
        // A host that has none any more does not say so.
        observer.interrupted()
        observer.connected(hostname: "studio")
        observer.serving(servers: [shop])
        try await until { calls.waiting.isEmpty }
        servers.disconnect(andWait: true)
    }

    @Test func aMirrorGivenUpOnIsStoppedAndNoLongerHeard() async throws {
        let mirrors = TestMirrors()
        let servers = mirrors.servers()
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        servers.connect(host: "2", sshArgs: [], remoteYonda: nil)
        let old = try await mirrors.latest(1)
        let new = try await mirrors.latest(2)
        old.observer.connected(hostname: "1")
        new.observer.connected(hostname: "2")
        try await until { servers.hostname == "2" && old.mirror.stopped.withLock { $0 } }
        #expect(!new.mirror.stopped.withLock { $0 })
        servers.disconnect(andWait: true)
        #expect(new.mirror.stopped.withLock { $0 })
        #expect(servers.state == .off)
    }

    @Test func aCallOnTheOtherMacIsAnsweredThere() async throws {
        @MainActor final class Notices: CallNotices {
            var announced: [Asked] = []
            var takenBack: [String] = []
            func announce(_ asked: Asked) { announced.append(asked) }
            func takeBack(_ calls: [Asked.ID]) { takenBack += calls }
        }
        let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let (mirrors, notices) = (TestMirrors(), Notices())
        let (servers, calls) = (mirrors.servers(), Calls(desk: CallDesk.open(directory: directory.path), notices: notices))
        calls.follow(servers) { "studio" }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, mirror) = try await mirrors.latest(1)
        observer.connected(hostname: "studio")

        let call = Call(
            number: 1, at: 5, question: "Quick enough?", wants: .answer, page: Page(port: 5173, connectHost: "::1", path: "/a"), project: "shop", servedFrom: nil, caller: nil)
        func said(_ state: CallState) -> [HostCall] { [HostCall(call: call, state: state, standing: .same, localPort: 15173)] }
        observer.calling(calls: said(.waiting))
        try await until { notices.announced.count == 1 }
        let asked = try #require(calls.current(at: CallPlace(host: "studio", port: 5173)))
        #expect(asked.address?.absoluteString == "http://localhost:15173/a")
        #expect(await calls.standings(of: asked) == [.same])
        #expect(calls.current(at: CallPlace(port: 5173)) == nil, "a page here with the same port is another one")
        // Looking at the calls on this Mac leaves those of the other alone.
        await calls.look()
        #expect(calls.waiting.count == 1 && notices.takenBack.isEmpty)

        let answer = Answer(at: 6, verdict: .good, words: nil, seen: nil, pointed: nil, picture: nil)
        try await calls.answer(asked, with: answer, picture: Data([1]))
        #expect(mirror.answers.withLock { $0.first?.number == 1 && $0.first?.answer == answer && $0.first?.picture == Data([1]) })

        // Out of reach for a while, it still waits, and is not announced again.
        observer.interrupted()
        try await until { calls.waiting.first?.address == nil }
        await #expect(throws: YondaError.self) { try await calls.answer(asked, with: answer, picture: nil) }
        observer.connected(hostname: "studio")
        observer.calling(calls: said(.answered))
        try await until { notices.takenBack == ["studio/1"] }
        #expect(notices.announced.count == 1)
        servers.disconnect(andWait: true)
        #expect(calls.all.isEmpty)
    }

    @Test func aCallWithoutAPageComesFromTheOtherMacAndCanBePutOffThoughItIsTooOldToKnow() async throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let mirrors = TestMirrors()
        var now = Date()
        let (servers, calls) = (mirrors.servers(), Calls(desk: CallDesk.open(directory: directory.path), now: { now }))
        calls.follow(servers) { "studio" }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, mirror) = try await mirrors.latest(1)
        observer.connected(hostname: "studio")
        let call = Call(number: 7, at: 5, question: "Which name?", wants: .answer, page: nil, project: "shop", servedFrom: nil, caller: nil)
        observer.calling(calls: [HostCall(call: call, state: .waiting, standing: .same, localPort: nil)])
        try await until { calls.waiting.first?.place == CallPlace(host: "studio", number: 7) }
        try await calls.putOff(#require(calls.waiting.first), for: 60)
        #expect(calls.waiting.isEmpty && calls.later.count == 1)
        now += 61
        await calls.look()
        await calls.hand(.said("Tide"), to: "studio/7", at: CallPlace(host: "studio", number: 7))
        #expect(mirror.answers.withLock { $0.first?.answer.words == "Tide" })
        servers.disconnect(andWait: true)
    }

    @Test func whatAgentsOnTheOtherMacDoStandsWhileTheNetworkIsAwayAndEndsWithTheConnection() async throws {
        let mirrors = TestMirrors()
        let defaults = try #require(UserDefaults(suiteName: "yonda-news-there"))
        defer { defaults.removePersistentDomain(forName: "yonda-news-there") }
        let (servers, news) = (mirrors.servers(), AgentNews(desk: nil, defaults: defaults, isAtTheScreen: { true }))
        news.follow(servers) { "studio" }
        news.inFront = { host in host == "studio" ? "editor" : "terminal" }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        observer.connected(hostname: "studio")
        func notice(_ session: String, _ bundle: String) -> Notice {
            Notice(id: session, session: session, at: 5, about: .stopped, words: "Done.", options: [], project: "shop", agent: nil,
                app: AgentApp(name: bundle, bundle: bundle, pid: nil))
        }
        // The one runs in the window of that Mac the person works in, the other in an
        // application that is in front only here.
        observer.noticing(notices: [notice("a", "editor"), notice("b", "terminal")])
        try await until { news.all.map(\.id) == ["studio/b"] }
        observer.interrupted()
        try await until { servers.state == .connecting }
        #expect(news.all.count == 1)
        observer.connected(hostname: "studio")
        observer.noticing(notices: [])
        try await until { news.all.isEmpty }
        observer.noticing(notices: [notice("c", "terminal")])
        try await until { news.all.map(\.id) == ["studio/c"] }
        observer.ended(problem: nil)
        try await until { news.all.isEmpty }
    }

    @Test func aWindowIsFoundByItsApplicationAndThenByTheProjectInItsTitle() {
        func window(_ id: UInt32, _ title: String, _ app: String, _ bundle: String?, _ kind: WindowKind = .window) -> WindowInfo {
            WindowInfo(id: id, title: title, app: app, bundle: bundle, width: 1, height: 1, kind: kind)
        }
        let windows = [
            window(1, "Terminal", "", nil, .display), window(2, "blog — claude", "终端", "com.apple.Terminal"),
            window(3, "shop — codex", "终端", "com.apple.Terminal"), window(4, "Demo", "Xcode", nil),
        ]
        func found(_ name: String, _ bundle: String? = nil, _ project: String? = nil) -> UInt32? {
            SoughtWindow(name: name, bundle: bundle, project: project).among(windows)?.id
        }
        #expect(found("Terminal", "com.apple.Terminal", "Shop") == 3)
        #expect(found("Terminal", "com.apple.Terminal", "notes") == 2)
        #expect(found("xcode", "com.apple.dt.Xcode") == 4, "an older host does not say its identifier")
        #expect(found("Terminal") == nil)
    }

    @Test func aPageIsShownInThePlaceOfAWindowUntilTheConnectionEnds() {
        let session = Session(arguments: Arguments(["--host", "studio"]), servers: TestMirrors().servers(),
            clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        session.show(server: 5173)
        #expect(session.shownServer == 5173)
        #expect(session.first.openWindow == nil)
        session.disconnect(andWait: true)
        #expect(session.shownServer == nil)
    }

    @Test func aWorktreeIsNamedByItsProjectAndItsBranch() {
        func server(_ project: String?) -> DevServer { DevServer(project: project, process: "node", port: 1, localPort: 1, pid: 1) }
        #expect(server("shop · agent/new-sidebar").name == "shop")
        #expect(server("shop · agent/new-sidebar").branch == "agent/new-sidebar")
        #expect(server("shop").branch == nil)
        #expect(server(nil).name == "node")
    }
}

/// The window of a call whose Mac goes out of reach.
@MainActor
@Suite struct CallOutOfReachTests {
    @Test func thePageAndTheWordsStayAndTheAnswerSaysWhyItWasNotSent() async throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let (mirrors, pages) = (TestMirrors(), try await FileServer())
        let (servers, calls) = (mirrors.servers(), Calls(desk: CallDesk.open(directory: directory.path)))
        servers.outage.patience = 0.1
        calls.follow(servers) { "studio" }
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let observer = try await mirrors.latest(1).observer, port = try #require(pages.address.port.map(UInt16.init))
        let call = Call(
            number: 1, at: 5, question: "Quick enough?", wants: .answer, page: Page(port: 5173, connectHost: "::1", path: "/"), project: "shop",
            servedFrom: nil, caller: nil)
        func tell(_ standing: Standing = .same) {
            observer.connected(hostname: "studio")
            observer.serving(servers: [])
            observer.calling(calls: [HostCall(call: call, state: .waiting, standing: standing, localPort: standing == .same ? port : nil)])
        }
        tell()
        try await until { calls.waiting.first?.address != nil }

        var made: [LivePage] = []
        let shown = CallPages {
            made.append(LivePage())
            return made[made.count - 1]
        }
        func look() async throws {
            let asked = try #require(calls.waiting.first)
            shown.show(asked, standings: await calls.standings(of: asked))
        }
        try await look()
        let page = shown.page
        try await until { page.arrivals == 1 }
        observer.interrupted()
        try await until { calls.isMissed }
        try await look()
        #expect(shown.standing == .same && page.hasPage)
        // It was tried again meanwhile.
        page.view.web.load(URLRequest(url: Nowhere.address))
        try await until { page.problem != nil }

        let asked = try #require(calls.waiting.first)
        calls.begun[asked.id] = .init(asked: asked, words: "a little slow", walk: Walk(call))
        await #expect(throws: YondaError.self) { try await calls.answer(asked, with: Saying.said("a little slow").answer, picture: nil) }
        #expect(calls.begun(for: asked)?.words == "a little slow" && calls.waiting.count == 1)

        tell()
        try await until { calls.waiting.first?.isOutOfReach == false }
        try await look()
        #expect(page.problem == nil && page.arrivals == 1 && !calls.isMissed)
        #expect(calls.begun(for: asked)?.words == "a little slow")
        // That its server is gone is still said, once that is known.
        tell(.gone)
        try await until { calls.waiting.first?.there?.standing == .gone }
        try await look()
        #expect(shown.standing == .gone)
        servers.disconnect(andWait: true)
    }
}
