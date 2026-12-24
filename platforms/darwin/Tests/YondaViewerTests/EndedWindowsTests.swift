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
        let listener = try #require(session.first.beginConnection())
        let connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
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
        session.first.typed = "half a sentence"
        pasteboard.clearContents()
        pasteboard.setString("words", forType: .string)
        session.first.video.willPaste?()
        session.first.video.willPaste?()
        #expect(pasted(first) == 1 && player.next != nil && session.first.sound == .on)

        session.windowsOutage.patience = 0.1
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(first.recorded.disconnected)
        // The servers may be about to hear that it was the network.
        #expect(session.windows == list && session.windowsProblem == nil)
        try await until { session.windowsProblem != nil }
        #expect(session.phase == .connected && session.servers.running == [shop] && session.hostLabel == "studio")
        #expect(session.windows.isEmpty && !session.isLocked && session.first.openWindow == nil && session.first.pictureSize == nil)
        #expect(session.windowsProblem == "gone" && session.first.sound == .unknown && player.next == nil)
        #expect(session.first.typed == "half a sentence")

        // The one that was open comes back, and that Mac may have lost what it was given.
        let (second, next) = try await reachWindows()
        #expect(second.recorded.lists == 1 && second.recorded.opened.isEmpty && session.windowsProblem == nil)
        next.windows(windows: list)
        await flush(next)
        #expect(second.recorded.opened == [4])
        next.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(next)
        session.first.video.willPaste?()
        #expect(pasted(second) == 1 && pasted(first) == 1)
    }

    /// The network is away: both connections end, and come back one after the other.
    @Test func theWindowsStandUntilTheyAreListedAgain() async throws {
        let (first, listener) = try await reachWindows()
        try await reachServers()
        let observer = try await mirrors.latest(1).observer
        observer.connected(hostname: "studio")
        try await until { session.servers.state == .connected }
        listener.windows(windows: list)
        listener.locked(isLocked: true)
        await flush(listener)
        #expect(session.managing.acts(on: list[0]) == [.close])
        session.windowsOutage.patience = 0.1
        observer.interrupted()
        try await until { session.servers.outage.isOn }
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        try await until { session.windowsOutage.isMissed }
        #expect(session.windows == list && session.isLocked && session.windowsProblem == nil && session.isKnown)
        #expect(session.hostLabel == "studio" && session.canReturn)
        // Nothing can be done to them, or with them.
        #expect(session.managing.acts(on: list[0]).isEmpty && !session.managing.isReached())
        session.open(4)
        #expect(session.first.opening == nil && session.turnOut(list[0]) == nil && first.recorded.opened.isEmpty)

        // The next attempt fails too, and is no reason to give them up while the host is away.
        let failing = try #require(session.first.beginConnection())
        session.first.finishConnection(.failure(YondaError.Failed(message: "still gone")), for: failing)
        #expect(session.windows == list && session.windowsProblem == nil)

        let (_, next) = try await reachWindows()
        #expect(session.windows == list && session.windowsOutage.isOn, "they are not listed yet")
        next.windows(windows: [list[1]])
        await flush(next)
        #expect(session.windows == [list[1]] && !session.windowsOutage.isOn && session.managing.acts(on: list[1]) == [.close])

        // It is there again, and does not share its windows any more.
        next.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(next)
        try await until { session.windowsOutage.isMissed }
        let refused = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(TestConnection()), for: refused)
        observer.connected(hostname: "studio")
        try await until { session.servers.state == .connected }
        refused.disconnected(failure: ConnectionFailure(kind: .refused, message: "not sharing"))
        await flush(refused)
        #expect(session.windows.isEmpty && !session.isLocked && session.windowsProblem == "not sharing" && !session.windowsOutage.isOn)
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
        let failing = try #require(session.first.beginConnection())
        session.first.finishConnection(.failure(YondaError.Failed(message: "refused")), for: failing)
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
        let failing = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(TestConnection()), for: failing)
        failing.disconnected(failure: ConnectionFailure(kind: .transport, message: "still gone"))
        await flush(failing)
        let (connection, next) = try await reachWindows()
        next.windows(windows: list)
        await flush(next)
        #expect(connection.recorded.opened == [5])
    }

    // MARK: A second window

    @Test func aSecondWindowEndsWithoutTouchingTheFirstOrTheHost() async throws {
        let (one, listener) = try await reachWindows()
        listener.windows(windows: list)
        listener.locked(isLocked: true)
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        listener.hears(can: true, problem: nil)
        listener.audible()
        await flush(listener)
        let other = TestPlayer(), second = RemoteWindow(of: session, player: other), two = TestConnection()
        let its = try #require(second.beginConnection())
        second.finishConnection(.success(two), for: its)
        its.connected(hostname: "another name")
        // The first says these, and once is enough.
        its.windows(windows: [])
        its.locked(isLocked: false)
        await flush(its)
        #expect(second.phase == .connected && second.open(5))
        its.opened(window: 5, width: 32, height: 24, codec: "h264")
        its.audible()
        await flush(its)
        #expect(session.windows == list && session.isLocked && session.hostname == "studio")
        #expect(two.recorded.opened == [5] && one.recorded.opened.isEmpty)
        #expect(second.openWindowInfo == list[1] && session.first.openWindowInfo == list[0])
        #expect(other.next != nil && player.next != nil)

        // What is typed goes to its own window. The clipboard is one for the host.
        pasteboard.clearContents()
        pasteboard.setString("words", forType: .string)
        second.video.willPaste?()
        second.typed = "text"
        second.sendTyped()
        #expect(pasted(two) == 1 && two.recorded.input.last == .text(text: "text") && one.recorded.input.isEmpty)
        session.first.video.willPaste?()
        #expect(pasted(one) == 0)

        its.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(its)
        #expect(second.problem == "gone" && second.openWindow == nil && second.pictureSize == nil && other.next == nil)
        #expect(session.phase == .connected && session.windows == list && session.isLocked && session.problem == nil)
        #expect(session.first.openWindow == 4 && session.first.pictureSize == CGSize(width: 64, height: 48) && player.next != nil)
        #expect(!one.recorded.disconnected && one.recorded.closes == 0)
        session.first.video.willPaste?()
        #expect(pasted(one) == 0, "the host still has it")
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        let (next, last) = try await reachWindows()
        last.windows(windows: list)
        await flush(last)
        #expect(next.recorded.opened == [4])
    }

    @Test func aHostAndItsWindowGoTogether() async throws {
        weak var (gone, window): (Session?, RemoteWindow?)
        do {
            let session = Session(
                arguments: Arguments(["--host", "studio"]), servers: mirrors.servers(), clipboard: SharedClipboard(pasteboard: pasteboard), player: TestPlayer())
            (gone, window) = (session, session.first)
        }
        try await until { gone == nil && window == nil }
    }
}
