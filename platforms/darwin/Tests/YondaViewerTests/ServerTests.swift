import Foundation
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Stands in for ssh: keeps the observer, so a test can say what the host says.
private final class TestMirrors: Sendable {
    final class Mirror: ServerMirrorProtocol, @unchecked Sendable {
        let stopped = Mutex(false)
        let answers = Mutex<[(number: UInt32, answer: Answer, picture: Data?)]>([])
        func answer(number: UInt32, answer: Answer, picture: Data?) { answers.withLock { $0.append((number, answer, picture)) } }
        func putOff(number: UInt32, seconds: UInt64?) {}
        func stop() { stopped.withLock { $0 = true } }
    }
    let made = Mutex<[(observer: any ServerObserver, mirror: Mirror)]>([])

    func servers() -> HostServers {
        HostServers { _, _, _, observer in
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
    let limit = ContinuousClock.now.advanced(by: .seconds(5))
    while !done() {
        if ContinuousClock.now >= limit { throw YondaError.Failed(message: "it never happened") }
        try await Task.sleep(for: .milliseconds(5))
    }
}

@MainActor
@Suite struct ServerTests {
    private let shop = DevServer(project: "shop · new-sidebar", process: "node", port: 5173, localPort: 15173)

    @Test func aHostThatIsNotSharingStillShowsWhatIsRunning() async throws {
        let mirrors = TestMirrors()
        let session = Session(arguments: Arguments(["--host", "1"]), servers: mirrors.servers(), clipboard: SharedClipboard())
        let windows = try #require(session.beginConnection())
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
        #expect(session.notice == nil)
        #expect(shop.address?.absoluteString == "http://localhost:15173")
        session.disconnect()
        #expect(session.phase == .idle)
        #expect(session.servers.running == nil)
    }

    @Test func aLostConnectionIsMadeAgainWithoutTheOldList() async throws {
        let mirrors = TestMirrors()
        let servers = mirrors.servers()
        servers.connect(host: "1", sshArgs: [], remoteYonda: nil)
        let (observer, _) = try await mirrors.latest(1)
        observer.connected(hostname: nil)
        observer.serving(servers: [shop])
        observer.interrupted()
        try await until { servers.state == .connecting }
        #expect(servers.running == nil)
        observer.connected(hostname: nil)
        observer.serving(servers: [])
        try await until { servers.running == [] }
        #expect(servers.state == .connected)
        observer.ended(problem: "gone")
        try await until { servers.state == .failed("gone") }
        #expect(servers.running == nil)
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
        #expect(await calls.standing(of: asked) == .same)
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

    @Test func aPageIsShownInThePlaceOfAWindowUntilTheConnectionEnds() {
        let session = Session(arguments: Arguments(["--host", "studio"]), servers: TestMirrors().servers(),
            clipboard: SharedClipboard(pasteboard: .withUniqueName()))
        session.show(server: 5173)
        #expect(session.shownServer == 5173)
        #expect(session.openWindow == nil)
        session.disconnect(andWait: true)
        #expect(session.shownServer == nil)
    }

    @Test func aWorktreeIsNamedByItsProjectAndItsBranch() {
        func server(_ project: String?) -> DevServer { DevServer(project: project, process: "node", port: 1, localPort: 1) }
        #expect(server("shop · agent/new-sidebar").name == "shop")
        #expect(server("shop · agent/new-sidebar").branch == "agent/new-sidebar")
        #expect(server("shop").branch == nil)
        #expect(server(nil).name == "node")
    }
}
