import AppKit
import SwiftUI
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Several windows of the other Mac at once, each with a window and a connection of its own.
@MainActor
@Suite final class OtherWindowsTests {
    /// Connects at once, unless it is to refuse.
    private final class Host: Sendable {
        struct Made {
            let connection: TestConnection
            let listener: Listener
        }
        let made = Mutex([Made]())
        let refuses = Mutex(false)
        func reach(_ observer: any WindowObserver) throws -> any WindowConnectionProtocol {
            let made = Made(connection: TestConnection(), listener: try #require(observer as? Listener))
            self.made.withLock { $0.append(made) }
            if refuses.withLock({ $0 }) {
                made.listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "Permission denied"))
            } else {
                made.listener.connected(hostname: "studio")
            }
            return made.connection
        }
        var all: [Made] { made.withLock { $0 } }
    }

    private let host = Host()
    private let mirrors = TestMirrors()
    private let pasteboard = NSPasteboard.withUniqueName()
    private let session: Session
    private let shown: Shown
    private var forward: [RemoteWindow] = []

    private static func window(_ id: UInt32, _ app: String, title: String? = nil, kind: WindowKind = .window) -> WindowInfo {
        WindowInfo(id: id, title: title ?? "\(app) \(id)", app: app, width: 640, height: 480, kind: kind, deeds: kind == .window ? ["close", "quit"] : [])
    }
    private let (editor, notes, mail) = (window(4, "Editor"), window(5, "Notes"), window(6, "Mail"))
    private let display = window(1000, "Desktop", title: "Studio Display", kind: .display)
    private var list: [WindowInfo] { [display, editor, notes, mail] }

    init() {
        session = Session(
            arguments: Arguments(["--host", "studio"]), servers: mirrors.servers(), clipboard: SharedClipboard(pasteboard: pasteboard),
            player: TestPlayer(), soundDefaults: Unsaved(), anotherPlayer: { TestPlayer() })
        shown = Shown(session: session, here: ServersHere { [] })
        session.reach = { [host] _, _, _, observer in try host.reach(observer) }
        session.bringsForward = { [weak self] in self?.forward.append($0) }
    }

    isolated deinit {
        session.disconnect()
        pasteboard.releaseGlobally()
    }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(done(), sourceLocation: place)
    }

    /// The main window's connection, with the list of windows.
    private func connected(_ list: [WindowInfo]? = nil) async throws -> (TestConnection, Listener) {
        let listener = try #require(session.first.beginConnection()), connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
        listener.connected(hostname: "studio")
        listener.windows(windows: list ?? self.list)
        await flush(listener)
        return (connection, listener)
    }

    private func show(_ window: UInt32, _ listener: Listener) async {
        listener.opened(window: window, width: 64, height: 48, codec: "h264")
        await flush(listener)
    }

    /// Opened in a window of its own, with its picture there.
    private func turnedOut(_ window: WindowInfo) async throws -> (RemoteWindow, TestConnection, Listener) {
        let count = host.all.count
        let place = try #require(session.turnOut(window))
        let other = try #require(session.other(at: place))
        try await until { host.all.count == count + 1 && other.opening == window.id }
        let made = host.all[count]
        await show(window.id, made.listener)
        #expect(other.standing == .shown && other.openWindowInfo == window)
        return (other, made.connection, made.listener)
    }

    // MARK: Opening and closing

    @Test func aWindowReplyBelongsToThePictureOnThisConnectionAndItsOwnQuestion() async throws {
        let (_, listener) = try await connected()
        let calls = Calls(desk: CallDesk.open(directory: nil))
        calls.follow(session)
        let remote = session.first!
        func question(_ number: UInt32, about name: String) -> HostCall {
            let call = Call(
                number: number, at: UInt64(number), question: "Where?", wants: .answer,
                page: nil, window: name, project: nil, servedFrom: nil, caller: nil)
            return HostCall(call: call, state: .waiting, standing: .same, localPort: nil)
        }
        let pending = [question(1, about: editor.app), question(2, about: notes.app), question(3, about: "editor")]
        session.servers.onCalls?(pending, false)
        session.open(editor.id)
        await show(editor.id, listener)
        #expect(calls.questions(for: remote).isEmpty)
        var pixels: CVPixelBuffer?
        _ = CVPixelBufferCreate(nil, 64, 48, kCVPixelFormatType_32BGRA, nil, &pixels)
        let picture = try #require(pixels)
        remote.show(picture)
        let offered = calls.questions(for: remote)
        #expect(offered.map(\.call.number) == [1, 3])
        let asked = try #require(offered.first)
        let source = try #require(calls.source(for: asked, in: remote))
        let frame = try await FrozenWindow(asked: asked, title: source.title, image: source.take(), destination: session.host)
        #expect(calls.canAnswer(frame))
        #expect(frame.size == CGSize(width: 64, height: 48))
        session.locked(true)
        #expect(calls.questions(for: remote).isEmpty)
        session.locked(false)
        session.open(notes.id)
        #expect(calls.questions(for: remote).isEmpty)
        await show(notes.id, listener)
        #expect(remote.video.still() != nil, "the last picture is still visible")
        #expect(calls.questions(for: remote).isEmpty, "it is not yet the new window")
        remote.show(picture)
        #expect(calls.questions(for: remote).map(\.call.number) == [2])
        await #expect(throws: YondaError.self) { try await source.take() }
        #expect(calls.canAnswer(frame), "the frozen picture still answers the old question")
        session.open(display.id)
        await show(display.id, listener)
        remote.show(picture)
        #expect(remote.windowForReply == nil)
        session.servers.onCalls?(pending, true)
        #expect(!calls.canAnswer(frame))
        session.servers.onCalls?(pending, false)
        #expect(calls.canAnswer(frame))
        session.host = "another"
        #expect(!calls.canAnswer(frame))
    }

    @Test func eachHasItsOwnConnectionAndEndsWithoutTheOther() async throws {
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (other, two, _) = try await turnedOut(notes)
        #expect(two.recorded.opened == [5] && one.recorded.opened == [4] && two.recorded.lists == 0)
        #expect(session.windows == list && session.first.openWindow == 4)
        other.video.send?(.text(text: "for the notes"))
        session.first.video.send?(.text(text: "for the editor"))
        #expect(two.recorded.input == [.text(text: "for the notes")] && one.recorded.input == [.text(text: "for the editor")])

        // It has a window already, which is found again.
        #expect(session.turnOut(notes).map(ViewerPlace.window) == other.place && session.others.count == 1 && host.all.count == 1)
        // So does a plain click.
        session.open(5)
        #expect(forward.map(ObjectIdentifier.init) == [ObjectIdentifier(other)] && one.recorded.opened == [4])

        session.end(other)
        #expect(two.recorded.disconnected && session.others.isEmpty && other.pictureSize == nil)
        #expect(!one.recorded.disconnected && session.first.openWindow == 4 && session.first.pictureSize != nil && session.windows == list)
        _ = try await turnedOut(notes)
    }

    @Test func noMoreAreOpenThanTheConnectionCanCarry() async throws {
        #expect(mostWindows() == 2)
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (other, _, _) = try await turnedOut(notes)
        #expect(session.turnOut(mail) == nil && host.all.count == 1)
        #expect(session.problem == "Two windows of studio are open. Close one to open another.")
        // The one in the main window gives way to another, and may move out.
        session.open(6)
        #expect(one.recorded.opened == [4, 6])
        await show(6, listener)
        #expect(session.problem == nil)
        _ = try await turnedOut(mail)
        #expect(one.recorded.closes == 1)
        listener.closed(reason: "closed")
        await flush(listener)
        #expect(session.first.selection == nil && session.others.count == 2 && session.problem == nil)
        session.open(4)
        #expect(session.problem == "Two windows of studio are open. Close one to open another." && one.recorded.opened == [4, 6])
        session.end(other)
        #expect(session.problem == nil, "it is not true any more")
        session.open(4)
        #expect(one.recorded.opened == [4, 6, 4] && session.problem == nil)
    }

    @Test func thatThereAreTooManyIsSaidForAsLongAsItIsSo() async throws {
        let (_, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (other, _, its) = try await turnedOut(notes)
        #expect(session.turnOut(mail) == nil && session.problem != nil)
        session.first.closeWindow()
        listener.closed(reason: "closed")
        await flush(listener)
        #expect(session.problem == nil)

        // The same in a window that has no picture, where it was said why.
        its.closed(reason: "no display")
        await flush(its)
        listener.windows(windows: list)
        await flush(listener)
        let why = RemoteWindow.Standing.failed("The window’s stream ended: no display")
        #expect(other.standing == why)
        let (third, _, _) = try await turnedOut(mail)
        session.open(4)
        await show(4, listener)
        session.tryAgain(other)
        session.tryAgain(other)
        #expect(other.standing != why && other.problem?.isEmpty == false && other.phase == .idle)
        session.end(third)
        #expect(other.standing == why)
        // Something else that is said stays.
        session.problem = "something else"
        session.first.closeWindow()
        #expect(session.problem == "something else")
    }

    @Test func aHostThatTakesNoMoreConnectionsLeavesTheOthers() async throws {
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        host.refuses.withLock { $0 = true }
        let place = try #require(session.turnOut(notes)), other = try #require(session.other(at: place))
        #expect(other.standing == .opening)
        try await until { other.standing == .failed("No further window can be opened on studio.") }
        #expect(!one.recorded.disconnected && session.first.openWindow == 4 && session.problem == nil)
        // It does not count while it has no stream.
        #expect(!other.isWanted)
        host.refuses.withLock { $0 = false }
        session.tryAgain(other)
        try await until { other.opening == 5 }
        #expect(session.others.count == 1 && host.all.count == 2)
    }

    @Test func leavingTheMacEndsThemAll() async throws {
        _ = try await connected()
        let (_, one, _) = try await turnedOut(editor), (_, two, _) = try await turnedOut(notes)
        // The same one again is no reason to.
        session.host = "studio"
        session.disconnect()
        #expect(one.recorded.disconnected && two.recorded.disconnected && session.others.isEmpty)
    }

    // MARK: What becomes of a window there

    @Test func oneThatIsClosedThereSaysSo() async throws {
        let (_, listener) = try await connected()
        let (other, connection, its) = try await turnedOut(notes)
        its.closed(reason: "the window was closed")
        await flush(its)
        #expect(other.standing == .opening && other.pictureSize == nil, "the list tells")
        listener.windows(windows: [editor])
        await flush(listener)
        #expect(other.standing == .gone && session.problem == nil && connection.recorded.disconnected && !other.isWanted)
        #expect(session.apart(5) == nil)

        // The window is there, and only its picture ended.
        let (second, _, last) = try await turnedOut(editor)
        last.closed(reason: "no display")
        await flush(last)
        listener.windows(windows: [editor])
        await flush(listener)
        #expect(second.standing == .failed("The window’s stream ended: no display"))
        listener.windows(windows: [])
        await flush(listener)
        #expect(second.standing == .gone)
    }

    @Test func withoutAListItSaysWhatItKnows() async throws {
        _ = try await connected()
        let (other, _, its) = try await turnedOut(notes)
        other.waitsForList = 0.05
        its.closed(reason: "no display")
        try await until { other.standing == .failed("The window’s stream ended: no display") }
    }

    /// The picture may end before or after the other Mac says that the window is closed.
    @Test(arguments: [true, false]) func closingItThereFromHereClosesItsWindow(endsFirst: Bool) async throws {
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (_, two, its) = try await turnedOut(notes)
        session.managing.close(notes)
        #expect(one.recorded.acts.map(\.window) == [5] && two.recorded.acts.isEmpty, "the first connection carries it")
        if endsFirst {
            its.closed(reason: "the window was closed")
            await flush(its)
        }
        listener.acted(window: 5, what: "close", came: .done, message: nil)
        await flush(listener)
        #expect(session.others.isEmpty && two.recorded.disconnected)
        #expect(session.problem == nil && session.managing.said == nil && session.first.openWindow == 4 && one.recorded.closes == 0)
    }

    @Test func quittingEndsEveryWindowOfTheApplicationAndNoOther() async throws {
        let second = Self.window(7, "Editor")
        let (_, listener) = try await connected(list + [second])
        session.open(6)
        await show(6, listener)
        session.end(try await turnedOut(notes).0)
        let (other, _, its) = try await turnedOut(second)
        session.managing.askToQuit(editor)
        session.managing.confirm(try #require(session.managing.question))
        listener.acted(window: 4, what: "quit", came: .done, message: nil)
        await flush(listener)
        #expect(session.others.count == 1, "it may be of a second copy")
        its.closed(reason: "the application quit")
        await flush(its)
        #expect(session.others.isEmpty && other.notice == nil && session.first.openWindow == 6 && session.problem == nil)
    }

    @Test func aSecondCopyThatRunsOnDoesNotVanishLater() async throws {
        let second = Self.window(7, "Editor")
        let (_, listener) = try await connected(list + [second])
        let (other, _, its) = try await turnedOut(second)
        session.managing.lag = 0.05
        session.managing.askToQuit(editor)
        session.managing.confirm(try #require(session.managing.question))
        listener.acted(window: 4, what: "quit", came: .done, message: nil)
        await flush(listener)
        try await until { session.managing.act(on: second) == nil }
        #expect(other.closedThere == 7, "its picture may be about to end with it")
        let left = [display, notes, mail, second]
        listener.windows(windows: left)
        await flush(listener)
        its.closed(reason: "no display")
        await flush(its)
        listener.windows(windows: left)
        await flush(listener)
        #expect(session.others.count == 1 && other.standing == .failed("The window’s stream ended: no display"))
    }

    @Test func whatIsAskedThereIsInViewOnlyInTheWindowThatIsUsed() async throws {
        let (_, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (other, _, _) = try await turnedOut(notes)
        shown.use(.main)
        shown.use(other.place)
        let deeds = session.managing
        deeds.close(notes)
        listener.acted(window: 5, what: "close", came: .asks, message: nil)
        await flush(listener)
        #expect(deeds.said?.offer == nil && deeds.said != nil)
        #expect(SessionNotes(shown: shown, place: other.place).said.count == 1 && SessionNotes(shown: shown).said.isEmpty)
        deeds.close(editor)
        listener.acted(window: 4, what: "close", came: .asks, message: nil)
        await flush(listener)
        #expect(deeds.said?.offer == .show(editor))
        shown.use(.main)
        deeds.close(notes)
        listener.acted(window: 5, what: "close", came: .asks, message: nil)
        await flush(listener)
        deeds.dismiss()
        #expect(deeds.said?.offer == .show(notes))
        deeds.take(.show(notes))
        #expect(forward.last === other && session.first.openWindow == 4)
    }

    // MARK: After the connection was lost

    @Test func eachComesBackAndTheOneUsedLastComesLast() async throws {
        let (_, listener) = try await connected()
        let (one, _, itsOne) = try await turnedOut(editor), (two, _, itsTwo) = try await turnedOut(notes)
        shown.use(two.place)
        shown.use(one.place)
        let size = one.pictureSize
        let gone = ConnectionFailure(kind: .transport, message: "gone")
        for each in [itsOne, itsTwo, listener] {
            each.disconnected(failure: gone)
            await flush(each)
        }
        #expect(one.isLost && two.isLost && one.pictureSize == size && size != nil && session.windows.isEmpty)
        // It is said why nothing comes only where nothing will.
        #expect(!session.canReturn && one.standing == .failed("gone"))
        #expect(session.first.standing != .returning && session.first.pictureSize == nil)
        session.servers.connect(host: "studio", sshArgs: [], remoteYonda: nil)
        #expect(one.standing == .returning && two.standing == .returning)

        // Its screen is known by another number now.
        _ = try await connected()
        try await until { host.all.count == 3 }
        try await until { two.opening == 5 }
        #expect(one.phase == .idle, "one after the other")
        await show(5, host.all[2].listener)
        #expect(two.standing == .shown)
        try await until { host.all.count == 4 && one.opening == 4 }
        await show(4, host.all[3].listener)
        #expect(one.standing == .shown && one.pictureSize != nil && session.others.count == 2)
        #expect(host.all[2].connection.recorded.limits == [250_000])
        #expect(host.all[3].connection.recorded.limits.isEmpty)
    }

    @Test func whatWasInTheMainWindowTakesItsTurn() async throws {
        let (_, listener) = try await connected()
        let (other, _, its) = try await turnedOut(notes)
        session.open(4)
        await show(4, listener)
        shown.use(.main)
        for each in [its, listener] {
            each.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
            await flush(each)
        }
        let (again, _) = try await connected()
        #expect(again.recorded.opened.isEmpty)
        try await until { host.all.count == 2 && other.opening == 5 }
        await show(5, host.all[1].listener)
        #expect(again.recorded.opened == [4])
    }

    /// A window in the main one, and the network away.
    private func lost(_ window: WindowInfo, _ list: [WindowInfo]? = nil) async throws -> any ServerObserver {
        session.servers.connect(host: "studio", sshArgs: [], remoteYonda: nil)
        let observer = try await mirrors.latest(1).observer
        let (_, listener) = try await connected(list)
        observer.connected(hostname: "studio")
        observer.serving(servers: [])
        try await until { session.servers.state == .connected && session.servers.running != nil }
        session.open(window.id)
        await show(window.id, listener)
        // Long enough for the servers to hear of it too, however busy this Mac is.
        session.windowsOutage.patience = 2
        // The windows hear of it first.
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(session.first.isLost && session.first.standing == .returning)
        observer.interrupted()
        try await until { session.windowsOutage.isMissed && session.servers.outage.isOn }
        return observer
    }

    @Test func theMainWindowKeepsItsPictureUntilTheWindowIsThereAgain() async throws {
        let main = PageDownloadTests.Window(
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        main.isReleasedWhenClosed = false
        main.contentView = NSHostingView(rootView: ViewerView(session: session, shown: shown) { EmptyView() })
        let first = session.first!
        let observer = try await lost(display)
        try await until { first.video.window === main }
        // It has taken the shape of the picture, which moves for a moment.
        var size = CGSize(width: 900, height: 0)
        for _ in 0..<20 where main.frame.width == 900 || main.frame.size != size {
            size = main.frame.size
            try await Task.sleep(for: .milliseconds(400))
        }
        #expect(first.isLost && first.pictureSize == CGSize(width: 64, height: 48) && first.shownWindowInfo == display)
        // What is written waits, and what is pressed goes nowhere.
        first.typed = "half a sentence"
        first.sendTyped()
        #expect(first.typed == "half a sentence")
        let command = NSEvent.keyEvent(
            with: .flagsChanged, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: main.windowNumber, context: nil,
            characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 0x37)!
        first.video.flagsChanged(with: command)
        let touches = session.touches
        first.video.send?(.text(text: "a"))
        #expect(session.touches == touches)

        // The display has another number now.
        let there = Self.window(1003, "Desktop", title: "Studio Display", kind: .display)
        host.made.withLock { $0 = [] }
        observer.connected(hostname: "studio")
        try await until { host.all.count == 1 && first.phase == .connected }
        let made = host.all[0]
        made.listener.windows(windows: [there, editor])
        await flush(made.listener)
        #expect(made.connection.recorded.opened == [1003] && first.isLost && first.pictureSize != nil, "until there is a new one")
        first.video.send?(.text(text: "a"))
        await show(1003, made.listener)
        #expect(!first.isLost && first.openWindow == 1003)
        first.video.letGo()
        #expect(made.connection.recorded.input.isEmpty, "nothing that was held is let go of there")
        first.video.send?(.text(text: "a"))
        #expect(made.connection.recorded.input == [.text(text: "a")])
        try await Task.sleep(for: .milliseconds(400))
        #expect(main.frame.size == size)
        main.contentView = nil
        main.close()
    }

    @Test func thatTheWindowInTheMainOneIsGoneIsSaid() async throws {
        let observer = try await lost(editor)
        observer.connected(hostname: "studio")
        try await until { host.all.count == 1 && session.first.phase == .connected }
        host.all[0].listener.windows(windows: [Self.window(4, "Mail"), notes])
        await flush(host.all[0].listener)
        #expect(session.first.standing == .gone && session.first.pictureSize == nil && host.all[0].connection.recorded.opened.isEmpty)
        #expect(!session.first.isWanted && session.first.isInUse)
        // It stays said until the person goes on.
        host.all[0].listener.windows(windows: [notes])
        await flush(host.all[0].listener)
        #expect(session.first.isGone)
        shown.leave()
        #expect(!session.first.isInUse && host.all[0].connection.recorded.closes == 0)
        session.open(5)
        #expect(host.all[0].connection.recorded.opened == [5])
    }

    @Test func anApplicationThatNamesItsWindowAfterItselfIsNamedOnce() {
        let session = Session(arguments: Arguments(["--host", "studio"]))
        func said(_ title: String, _ kind: WindowKind = .window) -> [String?] {
            let window = WindowInfo(id: 4, title: title, app: "Notes", width: 64, height: 48, kind: kind)
            // The name of a display is all there is to tell it from the other one.
            #expect(session.shortTitle(of: window) == title)
            return [session.title(of: window), session.subtitle(of: window), window.appBeside]
        }
        #expect(said("Shopping") == ["Shopping", "Notes on studio", "Notes"])
        #expect(said("Notes") == ["Notes", "studio", nil])
        #expect(said("Studio Display", .display) == ["studio", "Studio Display", nil])
    }

    @Test func whoGoesOnToSomethingElseIsNotTakenBack() async throws {
        for goesOn in [{ $0.show(server: 5173) }, { $0.leave() }, { $0.turnedToPageHere() }] as [(Session) -> Void] {
            host.made.withLock { $0 = [] }
            mirrors.made.withLock { $0 = [] }
            let observer = try await lost(editor)
            goesOn(session)
            #expect(!session.first.isInUse && session.first.pictureSize == nil && session.windows == list)
            observer.connected(hostname: "studio")
            try await until { host.all.count == 1 && session.first.phase == .connected }
            host.all[0].listener.windows(windows: list)
            await flush(host.all[0].listener)
            #expect(session.first.selection == nil && host.all[0].connection.recorded.opened.isEmpty)
            session.disconnect()
        }
    }

    /// The other Mac would send it, and nobody would see it.
    @Test(arguments: ["given up", "sought", "leaving"]) func nothingIsOpenedForAMainWindowThatWasClosed(before: String) async throws {
        let main = PageDownloadTests.Window(
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        main.isReleasedWhenClosed = false
        main.contentView = NSHostingView(rootView: AnyView(ViewerView(session: session, shown: shown) { EmptyView() }))
        session.windowsOutage.patience = 0.05
        session.servers.connect(host: "studio", sshArgs: [], remoteYonda: nil)
        let observer = try await mirrors.latest(1).observer, (_, listener) = try await connected()
        host.refuses.withLock { $0 = true }
        observer.connected(hostname: "studio")
        try await until { session.servers.state == .connected }
        session.open(4)
        await show(4, listener)
        try await until { session.first.video.window === main }
        func lose() async throws {
            listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
            await flush(listener)
        }
        // Yonda there was quit, and the main window went home and said so.
        if before == "given up" {
            try await lose()
            try await until { session.windowsProblem != nil && !session.first.isInUse }
        }
        if before == "sought" { session.seek(.init(name: "Notes")) }
        (main.contentView as? NSHostingView<AnyView>)?.rootView = AnyView(EmptyView())
        main.close()
        try await until { shown.inUse == .main && session.first.video.window == nil }
        try await Task.sleep(for: .milliseconds(100))
        // The connection may be dead by then, so that nothing comes of closing the picture.
        if before == "leaving" { try await lose() }

        let (connection, next) = before == "sought" ? (nil, listener) : try await connected()
        if before == "sought" {
            next.windows(windows: list)
            await flush(next)
        }
        #expect(connection?.recorded.opened.isEmpty ?? true)
        #expect(session.first.opening == nil && !session.first.isLost)
    }

    /// The other Mac is there, and its Yonda was quit.
    @Test func aPictureThatWillNotComeBackMakesRoomForWhy() async throws {
        let observer = try await lost(editor)
        host.refuses.withLock { $0 = true }
        observer.connected(hostname: "studio")
        try await until { !session.first.isInUse }
        #expect(session.windowsProblem == "Permission denied" && session.windows.isEmpty && session.first.pictureSize == nil)
        // Trying again brings back what was there.
        host.refuses.withLock { $0 = false }
        session.retryWindows()
        try await until { host.all.count == 2 && session.first.phase == .connected }
        host.all[1].listener.windows(windows: list)
        await flush(host.all[1].listener)
        #expect(host.all[1].connection.recorded.opened == [4])
    }

    @Test func anotherWindowIsNeverShownInItsPlace() async throws {
        let (_, listener) = try await connected()
        let (one, _, its) = try await turnedOut(notes), (screen, _, last) = try await turnedOut(display)
        for each in [its, last, listener] {
            each.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
            await flush(each)
        }
        // Its number is another application's by now, and the display has another number.
        let there = Self.window(1003, "Desktop", title: "Studio Display", kind: .display)
        _ = try await connected([there, Self.window(5, "Mail"), Self.window(8, "Notes")])
        #expect(one.standing == .gone && one.pictureSize == nil)
        try await until { host.all.count == 3 && screen.opening == 1003 }
        #expect(host.all[2].connection.recorded.opened == [1003])
    }

    @Test func itIsNotTriedForEver() async throws {
        let (_, listener) = try await connected()
        let (other, _, its) = try await turnedOut(notes)
        host.refuses.withLock { $0 = true }
        its.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(its)
        #expect(other.standing == .returning && session.first.phase == .connected)
        for count in 2...4 {
            listener.windows(windows: list)
            await flush(listener)
            try await until { host.all.count == count && other.phase == .idle }
        }
        #expect(other.standing == .failed("No further window can be opened on studio.") && other.pictureSize == nil)
        listener.windows(windows: list)
        await flush(listener)
        #expect(host.all.count == 4)
    }

    @Test func onlyTheOtherVisiblePictureYieldsAndItDoesNotReopen() async throws {
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        #expect(one.recorded.limits.isEmpty)
        let (other, two, its) = try await turnedOut(notes)
        #expect(one.recorded.limits == [250_000] && two.recorded.limits.isEmpty)
        its.stats(steady: true, delayMs: 40, bitrate: 12_000_000, sentBitrate: 8_000_000, framesPerSecond: 30)
        await flush(its)
        #expect(one.recorded.limits == [250_000, 2_000_000])
        session.used(.main)
        #expect(one.recorded.limits == [250_000, 2_000_000, nil] && two.recorded.limits == [250_000])
        let unseen = session.first.unseen
        unseen.isVisible = { false }
        unseen.now = { 0 }
        unseen.look()
        unseen.now = { Unseen.patience + 1 }
        unseen.look()
        #expect(two.recorded.limits == [250_000, nil])
        unseen.isVisible = { true }
        unseen.look()
        #expect(two.recorded.limits == [250_000, nil, 250_000])
        session.used(other.place)
        session.end(other)
        #expect(one.recorded.limits.suffix(2) == [2_000_000, nil])
        #expect(one.recorded.opened == [4] && two.recorded.opened == [5])
        #expect(one.recorded.hears == [true] && two.recorded.hears == [true])
    }

    // MARK: Sound, keys and files

    /// A window brings the sound of its application, and a display that of all of them.
    @Test func nothingIsHeardTwice() async throws {
        let second = Self.window(7, "Editor")
        let (one, listener) = try await connected(list + [second])
        session.open(4)
        await show(4, listener)
        #expect(one.recorded.hears == [true], "alone nothing is said of it but at the beginning")
        let (same, two, _) = try await turnedOut(second)
        #expect(one.recorded.hears == [true, false] && two.recorded.hears.last == true)
        shown.use(same.place)
        shown.use(.main)
        #expect(one.recorded.hears == [true, false, true] && two.recorded.hears.last == false)
        // Turned off and on for all, which wakes only the one that is heard.
        session.play(sound: false)
        #expect(one.recorded.hears.last == false && two.recorded.hears.last == false)
        session.play(sound: true)
        #expect(one.recorded.hears.last == true && two.recorded.hears.last == false)
        session.end(same)

        // Two applications are heard both, and beside a display none.
        let (notes, three, _) = try await turnedOut(notes)
        #expect(session.first.isHeard && notes.isHeard && three.recorded.hears == [true])
        session.end(notes)
        let (screen, _, _) = try await turnedOut(display)
        #expect(!session.first.isHeard && screen.isHeard)
        session.first.audible()
        session.end(screen)
        #expect(session.first.isHeard && one.recorded.hears.last == true)
    }

    @Test func whatIsHeldInOneComesUpThere() async throws {
        _ = try await connected()
        let (one, first, its) = try await turnedOut(editor), (_, second, _) = try await turnedOut(notes)
        let window = PageDownloadTests.Window(contentRect: CGRect(x: 0, y: 0, width: 64, height: 48), styleMask: .titled, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = one.video
        func command(_ flags: NSEvent.ModifierFlags) {
            one.video.flagsChanged(with: NSEvent.keyEvent(
                with: .flagsChanged, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 0x37)!)
        }
        command(.command)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        #expect(first.recorded.input.count == 2 && second.recorded.input.isEmpty)
        // A connection that is lost has let go of what was held, and the next hears nothing of it.
        command(.command)
        its.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(its)
        let listener = try #require(one.beginConnection()), next = TestConnection()
        one.finishConnection(.success(next), for: listener)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        #expect(next.recorded.input.isEmpty)
        window.contentView = nil
    }

    @Test func filesGoIntoTheirWindowUnlessThePersonHasGoneOnInAnother() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-others-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appending(path: "a.txt")
        try Data("a".utf8).write(to: file)
        let (one, listener) = try await connected()
        session.open(4)
        await show(4, listener)
        let (other, two, _) = try await turnedOut(notes)
        let arrives = DispatchSemaphore(value: 0)
        for window in [session.first!, other] {
            window.copyFiles = { _, _, files in
                arrives.wait()
                return files.map { "/there/" + URL(filePath: $0).lastPathComponent }
            }
        }
        let clipboard = InputEvent.clipboard(clipboard: Clipboard(text: "/there/a.txt", png: nil, files: ["/there/a.txt"]))
        other.video.filesDropped?([file])
        #expect(other.bringing != nil && session.first.bringing == nil)
        arrives.signal()
        try await until { other.bringing == nil }
        #expect(two.recorded.input.first == clipboard && two.recorded.input.count == 3 && one.recorded.input.isEmpty)

        // The person types in the other one meanwhile: a paste would take that window there away.
        other.video.filesDropped?([file])
        session.first.video.send?(.text(text: "a"))
        arrives.signal()
        try await until { other.bringing?.isThere == true }
        #expect(two.recorded.input.count == 4 && two.recorded.input.last == clipboard)
        // They are on the one clipboard there, and a paste in either window is of them.
        session.first.video.willPaste?()
        #expect(other.bringing == nil && one.recorded.input == [.text(text: "a")])
    }

    /// What the menu bar offers to open in a new window.
    @Test func whatIsInTheMainWindowCanMoveOut() async throws {
        let (_, listener) = try await connected()
        #expect(shown.movable == nil)
        session.open(4)
        #expect(shown.movable == nil, "it is not there yet")
        await show(4, listener)
        #expect(shown.movable == .window(editor))
        let (other, _, _) = try await turnedOut(notes)
        shown.use(other.place)
        #expect(shown.movable == nil, "it has one")
        shown.use(.main)
        #expect(shown.movable == .window(editor))
        session.managing.close(editor)
        #expect(shown.movable == nil)

        // A page is only there while something serves it.
        shown.show(here: 5173)
        #expect(shown.front != nil && shown.movable == nil)
    }

    // MARK: Being led to one

    @Test func anAgentsWindowComesForwardWhereItIsOpen() async throws {
        let (shop, blog) = (Self.window(8, "Terminal", title: "shop — zsh"), Self.window(9, "Terminal", title: "blog — zsh"))
        let (one, listener) = try await connected([shop, blog])
        let (other, _, _) = try await turnedOut(blog)
        #expect(session.seek(.init(name: "Terminal", project: "blog")) == false)
        #expect(forward.last === other && one.recorded.opened.isEmpty && one.recorded.lists == 1)
        // The one of another project is opened in the main window.
        #expect(session.seek(.init(name: "Terminal", project: "shop")))
        listener.windows(windows: [shop, blog])
        await flush(listener)
        #expect(one.recorded.opened == [8] && forward.count == 1)
        await show(8, listener)
        // Which of them it is about is not known.
        #expect(session.seek(.init(name: "Terminal", project: "other")))
        listener.windows(windows: [shop, blog])
        await flush(listener)
        #expect(forward.count == 2)
    }

    @Test func theApplicationInHandIsThatOfTheWindowInUse() async throws {
        var bundled = notes
        bundled.bundle = "com.notes"
        _ = try await connected([bundled])
        let (other, _, _) = try await turnedOut(bundled)
        let window = PageDownloadTests.Window(contentRect: CGRect(x: 0, y: 0, width: 64, height: 48), styleMask: .titled, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = other.video
        window.isInUse = false
        #expect(session.applicationInHand == nil)
        window.isInUse = true
        #expect(session.applicationInHand == "com.notes")
        window.contentView = nil
    }

    // MARK: The window

    private func inWindow(_ place: WindowPlace, closes: @escaping () -> Void = {}) -> NSWindow {
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AnyView(RemoteInWindow(place: place, shown: shown, main: "main", close: closes)))
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    @Test func closingItsWindowEndsOnlyTheView() async throws {
        let (one, _) = try await connected()
        let (other, connection, _) = try await turnedOut(notes)
        guard case .window(let place) = other.place else { return }
        let window = inWindow(place)
        try await until { other.video.window === window && shown.inUse == other.place }
        #expect(other.nsWindow === window)
        (window.contentView as? NSHostingView<AnyView>)?.rootView = AnyView(EmptyView())
        window.close()
        try await until { session.others.isEmpty }
        #expect(connection.recorded.disconnected && connection.recorded.acts.isEmpty && one.recorded.acts.isEmpty && shown.inUse == .main)
    }

    @Test func itsWindowClosesWithTheMacAndFromTheMenu() async throws {
        for fromMenu in [true, false] {
            _ = try await connected()
            let (other, _, _) = try await turnedOut(notes)
            guard case .window(let place) = other.place else { return }
            var closes = 0
            let window = inWindow(place) { closes += 1 }
            try await until { other.video.window === window }
            #expect(closes == 0)
            if fromMenu { session.stopViewing(other) } else { session.disconnect() }
            try await until { closes == 1 }
            window.close()
        }
    }

    /// The main window alone has it asked for every five seconds, and so do several together.
    @Test func severalWindowsKeepOneListCurrent() async throws {
        let (one, _) = try await connected()
        let before = one.recorded.lists
        let keeping = (0..<3).map { _ in Task { await session.keepListed() } }
        // On a busy Mac that may be late. Three that ask would do so at about the same time.
        for _ in 0..<1500 where one.recorded.lists == before { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(500))
        #expect(one.recorded.lists == before + 1)
        // The one that did it is closed.
        keeping[0].cancel()
        try await until { one.recorded.lists > before + 1 }
        keeping.forEach { $0.cancel() }
        for each in keeping { await each.value }
    }

    @Test func itIsOpenedInTheShapeOfItsPictureAndOnTheScreen() {
        let screen = CGRect(x: 0, y: 25, width: 1500, height: 900)
        func frame(_ width: UInt32, _ height: UInt32, beside: CGRect? = nil) -> CGRect {
            RemoteInWindow.frame(
                for: WindowInfo(id: 1, title: "", app: "", width: width, height: height, kind: .window), in: screen, beside: beside)
        }
        #expect(frame(800, 500, beside: CGRect(x: 100, y: 100, width: 900, height: 600)) == CGRect(x: 128, y: 128, width: 800, height: 552))
        // No larger than two thirds of the screen, in its own shape.
        #expect(frame(3000, 1500).size == CGSize(width: 1000, height: 552))
        #expect(frame(1500, 3000).size == CGSize(width: 460, height: 652))
        let last = frame(800, 500, beside: CGRect(x: 1400, y: 800, width: 900, height: 600))
        #expect(last.maxX == screen.maxX && last.maxY == screen.maxY)
    }
}

/// Preferences that leave no file behind.
private final class Unsaved: UserDefaults {
    private var values: [String: Any] = [:]
    override func object(forKey key: String) -> Any? { values[key] }
    override func bool(forKey key: String) -> Bool { values[key] as? Bool ?? false }
    override func set(_ value: Any?, forKey key: String) { values[key] = value }
    override func set(_ value: Bool, forKey key: String) { values[key] = value }
}
