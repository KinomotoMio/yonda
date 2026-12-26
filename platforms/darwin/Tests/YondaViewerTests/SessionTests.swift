import AppKit
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Exercise the same observer and handle handoff as SSH, with explicit
/// control of the order in which attempts and requests complete.
final class TestConnection: WindowConnectionProtocol {
    struct Calls {
        var disconnected = false
        var lists = 0
        var opened = [UInt32]()
        var closes = 0
        var rejectOpen = false
        var input = [InputEvent]()
        var rests = [Bool]()
        var limits = [UInt32?]()
        var hears = [Bool]()
        var turns = 0
        var acts = [Act]()
    }
    struct Act: Equatable {
        var window: UInt32
        var app: String
        var what: String
        var sure: Bool
    }
    let calls = Mutex(Calls())
    var recorded: Calls { calls.withLock { $0 } }
    func disconnect() { calls.withLock { $0.disconnected = true } }
    func list() { calls.withLock { $0.lists += 1 } }
    func open(window: UInt32, options: CaptureOptions) throws {
        try calls.withLock {
            if $0.rejectOpen { throw YondaError.Failed(message: "write failed") }
            $0.opened.append(window)
        }
    }
    func act(window: UInt32, app: String, what: String, sure: Bool) {
        calls.withLock { $0.acts.append(Act(window: window, app: app, what: what, sure: sure)) }
    }
    func closeWindow() { calls.withLock { $0.closes += 1 } }
    func input(event: InputEvent) { calls.withLock { $0.input.append(event) } }
    func shown(timestampUs: UInt64) {}
    func requestKeyframe() {}
    func background(bitrate: UInt32?) { calls.withLock { $0.limits.append(bitrate) } }
    func rest(resting: Bool) { calls.withLock { $0.rests.append(resting) } }
    func hear(on: Bool) { calls.withLock { $0.hears.append(on) } }
    func nextSound() -> SoundTurn {
        calls.withLock { $0.turns += 1 }
        return .rest
    }
}

/// A callback travels through the listener's serial queue and then the main
/// queue. Wait for both without sleeping or relying on a real SSH connection.
func flush(_ listener: Listener) async {
    await withCheckedContinuation { done in
        listener.events.async {
            DispatchQueue.main.async { done.resume() }
        }
    }
}

@MainActor
@Suite struct SessionTests {
    @Test func aLateHandleAndItsQueuedCallbacksCannotReplaceANewerAttempt() async throws {
        let session = Session(arguments: Arguments(["--host", "1"]))
        let old = try #require(session.first.beginConnection())
        old.connected(hostname: "1")
        old.failed(message: "stale")
        let current = try #require(session.first.beginConnection())
        current.connected(hostname: "2")
        #expect(session.phase == .connecting)
        let active = TestConnection()
        session.first.finishConnection(.success(active), for: current)
        await flush(current)
        #expect(session.phase == .connected)
        #expect(active.recorded.lists == 1)
        let obsolete = TestConnection()
        session.first.finishConnection(.success(obsolete), for: old)
        old.disconnected(failure: ConnectionFailure(kind: .hostClosed, message: "late"))
        await flush(old)
        session.first.connected(attempt: old.attempt, hostname: "1")
        #expect(active.recorded.lists == 1)
        #expect(obsolete.recorded.disconnected)
        #expect(!active.recorded.disconnected)
        #expect(session.hostname == "2")
        #expect(session.problem == nil)
        #expect(session.phase == .connected)
        session.disconnect()
        #expect(active.recorded.disconnected)
    }

    @Test func cancellationSuppressesLateErrorsButCurrentErrorsAreReported() async throws {
        let session = Session(arguments: Arguments(["--host", "  "]))
        #expect(session.first.beginConnection() == nil)
        session.host = " 1 "
        let old = try #require(session.first.beginConnection())
        #expect(session.host == "1")
        session.disconnect()
        session.first.finishConnection(.failure(YondaError.Failed(message: "obsolete")), for: old)
        await flush(old)
        #expect(session.phase == .idle)
        #expect(session.problem == nil)
        let current = try #require(session.first.beginConnection())
        session.first.finishConnection(.failure(YondaError.Failed(message: "current")), for: current)
        await flush(current)
        #expect(session.phase == .idle)
        #expect(session.problem == "current")
    }

    @Test func selectionTracksWhatWasSentAndWhatTheHostOpened() async throws {
        let session = Session(arguments: Arguments(["--host", "1"]))
        let listener = try #require(session.first.beginConnection())
        listener.connected(hostname: nil)
        let connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
        await flush(listener)
        session.open(1)
        session.open(1)
        #expect(session.first.opening == 1)
        #expect(session.first.selection == 1)
        #expect(session.first.openWindow == nil)
        listener.opened(window: 1, width: 1280, height: 960, codec: "h264")
        await flush(listener)
        session.open(1)
        connection.calls.withLock { $0.rejectOpen = true }
        session.open(2)
        #expect(session.first.opening == nil)
        #expect(session.problem == "write failed")
        #expect(session.first.selection == 1)
        connection.calls.withLock { $0.rejectOpen = false }
        session.open(2)
        #expect(session.problem == nil)
        #expect(session.first.opening == 2)
        #expect(session.first.openWindow == 1)
        #expect(session.first.selection == 1)
        #expect(connection.recorded.opened == [1, 2])
        listener.closed(reason: "closed")
        await flush(listener)
        #expect(session.first.openWindow == nil)
        #expect(session.first.opening == 2)
        #expect(session.first.selection == 2)
        session.first.closeWindow()
        #expect(session.first.selection == nil)
        #expect(session.first.opening == nil)
        #expect(connection.recorded.closes == 1)
        session.disconnect()
    }

    private func startedSession() throws -> (Session, Listener) {
        let session = Session(arguments: Arguments(["--host", "1"]))
        let listener = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(TestConnection()), for: listener)
        return (session, listener)
    }

    @Test func closingAStreamLeavesTheConnectionAndWindowListUsable() async throws {
        let (session, listener) = try startedSession()
        let window = WindowInfo(id: 4, title: "Editor", app: "Example", width: 640, height: 480, kind: .window)
        listener.connected(hostname: nil)
        listener.windows(windows: [window])
        listener.opened(window: 4, width: 1280, height: 960, codec: "h264")
        listener.stats(steady: true, delayMs: 15, bitrate: 4000, sentBitrate: 2000, framesPerSecond: 20)
        await flush(listener)
        #expect(session.phase == .connected)
        #expect(session.first.openWindowInfo == window)
        #expect(session.first.pictureSize == CGSize(width: 1280, height: 960))
        #expect(session.first.stats?.framesPerSecond == 20)
        #expect(listener.activity().steady)

        listener.failed(message: "unavailable")
        await flush(listener)
        #expect(session.first.openWindow == 4)
        #expect(session.problem == "unavailable")
        session.dismissProblem()
        listener.closed(reason: "closed")
        await flush(listener)
        #expect(session.phase == .connected)
        #expect(session.windows == [window])
        #expect(session.first.openWindow == nil)
        #expect(session.first.pictureSize == nil)
        #expect(session.first.stats == nil)
        #expect(session.problem == nil)

        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(session.phase == .idle)
        #expect(session.windows.isEmpty)
        #expect(session.problem == "gone")
        #expect(session.first.connectionFailure?.kind == .transport)
        session.dismissProblem()
        #expect(session.first.connectionFailure == nil)
        #expect(session.problem == nil)
    }

    /// Each click and each new list of the windows brings the refusal again.
    @Test func aPermissionThatIsMissingThereIsSaidOnceForEachWindow() async throws {
        let (session, listener) = try startedSession()
        let windows = [4, 5].map { WindowInfo(id: $0, title: "Editor", app: "Example", width: 640, height: 480, kind: .window) }
        listener.connected(hostname: "studio")
        listener.windows(windows: windows)
        await flush(listener)
        session.open(4)
        listener.opened(window: 4, width: 1280, height: 960, codec: "h264")
        listener.failed(message: "Yonda is not allowed to control this Mac yet.", code: "noControl")
        await flush(listener)
        #expect(session.problem == "Yonda on studio may not click or type yet. Allow it there, under Accessibility.")
        #expect(session.first.openWindow == 4)
        session.dismissProblem()
        listener.failed(message: "Yonda is not allowed to control this Mac yet.", code: "noControl")
        await flush(listener)
        #expect(session.problem == nil, "said once")
        // Something else is said all the same.
        listener.failed(message: "it is no longer there to act on")
        await flush(listener)
        #expect(session.problem == "it is no longer there to act on")

        session.open(5)
        #expect(session.problem == nil)
        // A click in the window before it.
        listener.failed(message: "Yonda is not allowed to control this Mac yet.", code: "noControl")
        await flush(listener)
        #expect(session.problem != nil && session.first.opening == 5, "it is opened all the same")
        // This is why it is not opened.
        listener.failed(message: "Yonda is not allowed to see this Mac's screen yet.", code: "noScreen")
        await flush(listener)
        #expect(session.problem == "Yonda on studio may not see its screen yet. Allow Screen & System Audio Recording there, then reopen it.")
        #expect(session.first.opening == nil)
        session.disconnect()
    }

    @Test func aMissingHelperAndASshFailureCanHaveTheSameMessage() async throws {
        for kind in [ConnectionFailureKind.helperUnavailable, .transport, .channelRead, .hostClosed] {
            let (session, listener) = try startedSession()
            listener.disconnected(failure: ConnectionFailure(kind: kind, message: "stopped"))
            await flush(listener)
            #expect(session.first.connectionFailure?.kind == kind)
            #expect(session.problem == "stopped")
            let next = try #require(session.first.beginConnection())
            #expect(session.first.connectionFailure == nil)
            #expect(session.problem == nil)
            session.first.finishConnection(.success(TestConnection()), for: next)
            next.disconnected(failure: nil)
            await flush(next)
            #expect(session.problem == nil)
            #expect(session.phase == .idle)
        }
    }

    @Test func thatNobodyLooksIsSaidAgainToANewConnection() async throws {
        let session = Session(
            arguments: Arguments(["--host", "1"]), servers: HostServers(), clipboard: SharedClipboard(), player: TestPlayer())
        var (isVisible, now) = (true, 100.0)
        session.first.unseen.isVisible = { isVisible }
        session.first.unseen.now = { now }
        func connect() async throws -> TestConnection {
            let listener = try #require(session.first.beginConnection())
            let connection = TestConnection()
            session.first.finishConnection(.success(connection), for: listener)
            listener.connected(hostname: nil)
            await flush(listener)
            return connection
        }
        let first = try await connect()
        #expect(first.recorded.rests.isEmpty)
        isVisible = false
        session.first.unseen.look()
        now += 3
        session.first.unseen.look()
        #expect(first.recorded.rests == [true])
        let second = try await connect()
        #expect(second.recorded.rests == [true])
        isVisible = true
        session.first.unseen.look()
        #expect(second.recorded.rests == [true, false])
        #expect(first.recorded.rests == [true])
        session.disconnect()
    }

    /// What the person chose holds for every connection, and is there the next time.
    @Test func soundIsOnUntilItIsSwitchedOffAndThenStaysOff() async throws {
        // One name each time: the system keeps an empty file of every one there was.
        let suite = "yonda-sound-there"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        let player = TestPlayer()
        func session() -> Session {
            Session(
                arguments: Arguments(["--host", "1"]), servers: HostServers(), clipboard: SharedClipboard(), player: player,
                soundDefaults: defaults)
        }
        func connect(_ session: Session) async throws -> (TestConnection, Listener) {
            let listener = try #require(session.first.beginConnection())
            let connection = TestConnection()
            session.first.finishConnection(.success(connection), for: listener)
            listener.connected(hostname: nil)
            listener.opened(window: 4, width: 640, height: 480, codec: "h264")
            await flush(listener)
            return (connection, listener)
        }
        let first = session()
        let (connection, listener) = try await connect(first)
        #expect(connection.recorded.hears == [true])
        #expect(first.first.sound == .unknown, "a host from before sound never answers")
        listener.hears(can: true, problem: nil)
        await flush(listener)
        #expect(first.first.sound == .on)
        #expect(player.next == nil)
        listener.audible()
        await flush(listener)
        #expect(player.next?() == .rest)
        #expect(connection.recorded.turns == 1)

        first.play(sound: false)
        #expect(connection.recorded.hears == [true, false])
        #expect(player.next == nil)
        #expect(first.first.sound == .off)
        // Both were on their way.
        listener.audible()
        listener.hears(can: false, problem: nil)
        await flush(listener)
        #expect(player.next == nil)
        #expect(first.first.sound == .off)

        let (again, _) = try await connect(first)
        #expect(again.recorded.hears == [false])
        #expect(first.first.sound == .unknown)
        first.disconnect()
        let second = session()
        let (other, _) = try await connect(second)
        #expect(other.recorded.hears == [false])
        second.play(sound: true)
        #expect(other.recorded.hears == [false, true])
        second.disconnect()
    }

    @Test func whySoundDoesNotComeIsKeptUntilItDoes() async throws {
        let (session, listener) = try startedSession()
        listener.connected(hostname: nil)
        listener.opened(window: 4, width: 640, height: 480, codec: "h264")
        listener.hears(can: false, problem: "it is Yonda")
        await flush(listener)
        #expect(session.first.sound == .impossible("it is Yonda"))
        #expect(session.first.openWindow == 4)
        #expect(session.problem == nil, "the picture is there, so there is no banner")
        listener.hears(can: true, problem: nil)
        await flush(listener)
        #expect(session.first.sound != .impossible("it is Yonda"))
        session.disconnect()
        #expect(session.first.sound == .unknown)
    }

    @Test func thatTheHostIsLockedIsSaidOnceOverAWindowAndTakenBack() async throws {
        let (session, listener) = try startedSession()
        let window = WindowInfo(id: 4, title: "Editor", app: "Example", width: 640, height: 480, kind: .window)
        listener.connected(hostname: "studio.local")
        listener.windows(windows: [window])
        await flush(listener)
        #expect(!session.isLocked, "an older host does not say")
        // With the list in front, the list says it.
        listener.locked(isLocked: true)
        await flush(listener)
        #expect(session.isLocked)
        #expect(session.problem == nil)
        listener.locked(isLocked: false)
        session.open(4)
        listener.opened(window: 4, width: 640, height: 480, codec: "h264")
        listener.locked(isLocked: true)
        await flush(listener)
        #expect(session.problem == session.lockedNote)
        #expect(session.lockedNote.hasPrefix("studio is locked."))
        #expect(session.first.openWindow == 4)
        session.dismissProblem()
        listener.locked(isLocked: true)
        await flush(listener)
        #expect(session.problem == nil, "said once")
        listener.locked(isLocked: false)
        listener.locked(isLocked: true)
        await flush(listener)
        listener.locked(isLocked: false)
        await flush(listener)
        #expect(session.problem == nil)
        #expect(!session.isLocked)
        listener.locked(isLocked: true)
        listener.failed(message: "something else")
        listener.locked(isLocked: false)
        await flush(listener)
        #expect(session.problem == "something else")
        listener.locked(isLocked: true)
        await flush(listener)
        #expect(session.problem == session.lockedNote)
        session.disconnect()
        #expect(!session.isLocked)
        #expect(session.problem == nil, "nothing is known of it any more")
    }

    /// Coming back to a window that was shown, nobody passes the list where it is said.
    @Test func aWindowThatIsShownAgainByItselfSaysThatItsHostIsLocked() async throws {
        let (session, listener) = try startedSession()
        let window = WindowInfo(id: 4, title: "Editor", app: "Example", width: 640, height: 480, kind: .window)
        listener.connected(hostname: "studio")
        listener.windows(windows: [window])
        listener.opened(window: 4, width: 640, height: 480, codec: "h264")
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        let next = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(TestConnection()), for: next)
        next.connected(hostname: "studio")
        next.locked(isLocked: true)
        next.windows(windows: [window])
        await flush(next)
        #expect(session.first.opening == 4)
        #expect(session.problem == session.lockedNote)
        session.disconnect()
    }

    @Test func aHostWithoutPeriodicFeedbackCanBeQuiet() async throws {
        let (session, listener) = try startedSession()
        #expect(session.phase == .connecting)
        #expect(!listener.activity().steady)
        listener.stats(steady: false, delayMs: 0, bitrate: 0, sentBitrate: 0, framesPerSecond: 0)
        await flush(listener)
        #expect(!listener.activity().steady)
    }

    @Test func silenceNeedsAnOpenPictureAndPeriodicFeedback() async throws {
        let (session, listener) = try startedSession()
        listener.connected(hostname: nil)
        await flush(listener)
        session.first.updateSilence(steady: true, elapsed: 10)
        #expect(session.first.silentSeconds == nil)
        listener.opened(window: 4, width: 640, height: 480, codec: "h264")
        await flush(listener)
        session.first.updateSilence(steady: false, elapsed: 60)
        #expect(session.first.silentSeconds == nil)
        session.first.updateSilence(steady: true, elapsed: 2.499)
        #expect(session.first.silentSeconds == nil)
        session.first.updateSilence(steady: true, elapsed: 2.5)
        #expect(session.first.silentSeconds == 2)
        session.first.updateSilence(steady: true, elapsed: 3.9)
        #expect(session.first.silentSeconds == 3)
        session.first.updateSilence(steady: true, elapsed: 0.1)
        #expect(session.first.silentSeconds == nil)
        session.first.updateSilence(steady: true, elapsed: 7)
        listener.closed(reason: "closed")
        await flush(listener)
        session.first.updateSilence(steady: true, elapsed: 8)
        #expect(session.first.silentSeconds == nil)
    }

    @Test func unsupportedVideoAndUnexpectedClosureRemainVisible() async throws {
        let (session, listener) = try startedSession()
        listener.connected(hostname: nil)
        listener.opened(window: 4, width: 640, height: 480, codec: "unknown")
        await flush(listener)
        #expect(session.first.openWindow == nil)
        #expect(session.problem == "This host sends unknown pictures, which this app cannot show.")
        listener.closed(reason: "window disappeared")
        await flush(listener)
        #expect(session.problem == "The window’s stream ended: window disappeared")
        #expect(session.phase == .connected)
    }

    @Test func theClipboardGoesOnlyWhenPastedAndComesBackOnceCopied() async throws {
        let pasteboard = NSPasteboard(name: .init("yonda-test-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        let session = Session(
            arguments: Arguments(["--host", "1"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: pasteboard), player: TestPlayer())
        let listener = try #require(session.first.beginConnection())
        let connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
        listener.connected(hostname: nil)
        await flush(listener)

        Clipboard(text: "from here", png: nil).put(on: pasteboard)
        session.first.video.send?(.key(usage: 4, down: true, modifiers: 0))
        #expect(connection.recorded.input.count == 1)
        session.first.video.willPaste?()
        session.first.video.willPaste?()
        guard case .clipboard(let sent) = connection.recorded.input.last else { throw YondaError.Failed(message: "nothing was sent") }
        #expect(sent == Clipboard(text: "from here", png: nil))
        #expect(connection.recorded.input.count == 2, "pasted twice, it is sent once")

        // A one-pixel picture, as a screenshot is: no text, and larger as TIFF than as PNG.
        let picture = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 1, pixelsHigh: 1, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        pasteboard.clearContents()
        pasteboard.setData(picture.tiffRepresentation, forType: .tiff)
        session.first.video.willPaste?()
        guard case .clipboard(let shot) = connection.recorded.input.last else { throw YondaError.Failed(message: "no picture was sent") }
        #expect(shot.text == nil)
        #expect(shot.png.flatMap { Data(base64Encoded: $0) }.flatMap(NSBitmapImageRep.init(data:))?.pixelsWide == 1)

        listener.copied(clipboard: Clipboard(text: "from there", png: nil))
        await flush(listener)
        #expect(pasteboard.string(forType: .string) == "from there")
        session.first.video.willPaste?()
        #expect(connection.recorded.input.count == 3, "the host has it already")
        session.disconnect()
    }
}
