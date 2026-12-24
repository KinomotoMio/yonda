import AppKit
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// What goes with the connection to the windows while the servers have theirs, and what stays.
@MainActor
@Suite final class EndedWindowsTests {
    private let mirrors = TestMirrors()
    private let pasteboard = NSPasteboard.withUniqueName()
    private let player = TestPlayer()
    private let session: Session
    private let shop = DevServer(project: "shop", process: "node", port: 5173, localPort: 15173, pid: 7)
    private let list = [4, 5].map { WindowInfo(id: $0, title: "a", app: "Editor", width: 64, height: 48, kind: .window, deeds: ["close"]) }

    init() {
        session = Session(
            arguments: Arguments(["--host", "studio"]), servers: mirrors.servers(), clipboard: SharedClipboard(pasteboard: pasteboard), player: player)
    }

    isolated deinit {
        session.disconnect()
        pasteboard.releaseGlobally()
    }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(done(), sourceLocation: place)
    }

    /// The servers are reached and stay so.
    private func reachServers() async throws {
        session.servers.connect(host: "studio", sshArgs: [], remoteYonda: nil)
        let observer = try await mirrors.latest(1).observer
        // Said after the windows are connected, or they would be tried for real.
        observer.serving(servers: [shop])
        try await until { session.servers.running == [shop] }
    }

    private func reachWindows() async throws -> (TestConnection, Listener) {
        let listener = try #require(session.beginConnection())
        let connection = TestConnection()
        session.finishConnection(.success(connection), for: listener)
        listener.connected(hostname: "studio")
        await flush(listener)
        return (connection, listener)
    }

    private func pasted(_ connection: TestConnection) -> Int {
        connection.recorded.input.count { if case .clipboard = $0 { true } else { false } }
    }

    @Test func whatIsOfTheWindowsGoesAndTheServersStay() async throws {
        let (first, listener) = try await reachWindows()
        try await reachServers()
        try await mirrors.latest(1).observer.connected(hostname: "studio")
        try await until { session.servers.state == .connected }
        listener.windows(windows: list)
        listener.locked(isLocked: true)
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        listener.hears(can: true, problem: nil)
        listener.audible()
        await flush(listener)
        session.typed = "half a sentence"
        pasteboard.clearContents()
        pasteboard.setString("words", forType: .string)
        session.video.willPaste?()
        session.video.willPaste?()
        #expect(pasted(first) == 1 && player.next != nil && session.sound == .on)

        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(first.recorded.disconnected)
        #expect(session.phase == .connected && session.servers.running == [shop] && session.hostLabel == "studio")
        #expect(session.windows.isEmpty && !session.isLocked && session.openWindow == nil && session.pictureSize == nil)
        #expect(session.windowsProblem == "gone" && session.sound == .unknown && player.next == nil)
        #expect(session.typed == "half a sentence")

        // The one that was open comes back, and that Mac may have lost what it was given.
        let (second, next) = try await reachWindows()
        #expect(second.recorded.lists == 1 && second.recorded.opened.isEmpty && session.windowsProblem == nil)
        next.windows(windows: list)
        await flush(next)
        #expect(second.recorded.opened == [4])
        next.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(next)
        session.video.willPaste?()
        #expect(pasted(second) == 1 && pasted(first) == 1)
    }

    @Test func aWindowThatWasLeftOrIsGoneDoesNotComeBack() async throws {
        for isGone in [true, false] {
            let (_, listener) = try await reachWindows()
            listener.windows(windows: list)
            listener.opened(window: 4, width: 64, height: 48, codec: "h264")
            // Without a failure it was ended from here.
            listener.disconnected(failure: isGone ? ConnectionFailure(kind: .transport, message: "gone") : nil)
            await flush(listener)
            for _ in 0..<2 {
                let (connection, next) = try await reachWindows()
                next.windows(windows: isGone ? [list[1]] : list)
                await flush(next)
                #expect(connection.recorded.opened.isEmpty)
            }
        }
    }

    @Test func whatWasSoughtIsForgottenWithTheConnection() async throws {
        let (first, listener) = try await reachWindows()
        session.seek(.init(name: "Editor"))
        #expect(first.recorded.lists == 2)
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        let (second, next) = try await reachWindows()
        next.windows(windows: list)
        await flush(next)
        #expect(second.recorded.opened.isEmpty)

        session.seek(.init(name: "Editor"))
        next.windows(windows: list)
        await flush(next)
        #expect(second.recorded.opened == [4])

        // Nor when there was no connection to be had.
        session.seek(.init(name: "Editor"))
        let failing = try #require(session.beginConnection())
        session.finishConnection(.failure(YondaError.Failed(message: "refused")), for: failing)
        let (third, last) = try await reachWindows()
        last.windows(windows: list)
        await flush(last)
        #expect(third.recorded.opened.isEmpty)
    }

    /// The window that was shown stands for as long as it takes, over several attempts.
    @Test func anAttemptThatFailsDoesNotLoseTheWindowThatWasShown() async throws {
        let (_, listener) = try await reachWindows()
        listener.windows(windows: list)
        listener.opened(window: 5, width: 64, height: 48, codec: "h264")
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        let failing = try #require(session.beginConnection())
        session.finishConnection(.success(TestConnection()), for: failing)
        failing.disconnected(failure: ConnectionFailure(kind: .transport, message: "still gone"))
        await flush(failing)
        let (connection, next) = try await reachWindows()
        next.windows(windows: list)
        await flush(next)
        #expect(connection.recorded.opened == [5])
    }
}
