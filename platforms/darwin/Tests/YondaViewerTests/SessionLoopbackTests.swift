import AppKit
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// `make check-all` supplies a throwaway SSH server and a generated test
/// picture. A normal Swift test run never tries to reach a user's machine.
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["YONDA_TEST_SSH_CONFIG"] != nil))
struct SessionLoopbackTests {
    private func awaitEvent(_ event: String, _ session: Session, until done: () -> Bool) async throws {
        let limit = ContinuousClock.now.advanced(by: .seconds(12))
        while !done() {
            if ContinuousClock.now >= limit {
                throw YondaError.Failed(message: "Waiting for \(event), phase \(session.phase), problem \(session.problem ?? "none")")
            }
            try await Task.sleep(for: .milliseconds(40))
        }
    }

    /// The host here is this same machine, so the port wanted is always in use, and `yonda up`
    /// holds the next one.
    @Test func openAPageServedOnTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let port = try #require(env["YONDA_TEST_SERVER_PORT"].flatMap(UInt16.init))
        let session = Session(arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]))
        defer { session.disconnect(andWait: true) }
        func served() -> DevServer? { session.servers.running?.first { $0.port == port } }

        // The second time straight after the first: ssh has let go of the host by then.
        for _ in 1...2 {
            session.connect()
            try await awaitEvent("the server", session) { served() != nil }
            let server = try #require(served())
            #expect(server.localPort == port + 20_000)
            let page = try #require(server.address).appending(path: "marker.txt")
            let (text, _) = try await URLSession.shared.data(from: page)
            #expect(String(decoding: text, as: UTF8.self).hasPrefix("yonda-ok"))

            session.disconnect(andWait: true)
            #expect(session.phase == .idle)
            await #expect(throws: URLError.self) { try await URLSession(configuration: .ephemeral).data(from: page) }
        }
    }

    @Test func useTheNativeSessionOverSsh() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        func client(_ path: String) -> Session {
            Session(arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", path]))
        }
        let session = client(helper)
        defer { session.disconnect() }
        session.connect()
        session.connect()
        try await awaitEvent("the test window", session) { session.windows.contains { $0.id == 1 && $0.title == "Test pattern" } }
        #expect(session.phase == .connected)
        #expect(session.recentHosts.isEmpty)
        session.open(1)
        #expect(session.opening == 1)
        try await awaitEvent("a decoded picture and statistics", session) {
            session.video.layer?.contents != nil && session.stats != nil
        }
        #expect(session.openWindow == 1)
        #expect(session.opening == nil)
        #expect(session.pictureSize == CGSize(width: 1280, height: 960))
        #expect(session.silentSeconds == nil)
        session.closeWindow()
        try await awaitEvent("a closed stream", session) { session.selection == nil }
        #expect(session.phase == .connected)
        #expect(session.problem == nil)
        #expect(session.video.layer?.contents == nil)
        session.open(9)
        try await awaitEvent("a rejected window", session) { session.problem != nil && session.opening == nil }
        #expect(session.phase == .connected)
        session.open(1)
        try await awaitEvent("a second picture", session) { session.video.layer?.contents != nil }
        #expect(session.problem == nil)
        session.disconnect()
        #expect(session.phase == .idle)
        #expect(session.windows.isEmpty)
        #expect(session.video.layer?.contents == nil)

        let missing = client(ssh + ".absent")
        defer { missing.disconnect() }
        missing.connect()
        try await awaitEvent("a missing SSH helper", missing) { missing.phase == .idle }
        #expect(missing.connectionFailure?.kind == .helperUnavailable)
    }
}
