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
}
