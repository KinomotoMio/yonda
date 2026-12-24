import AppKit
import CoreVideo
import Synchronization
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Files that are dropped on the picture or pasted into it. Nothing is copied anywhere: the
/// test says when a copy has arrived.
@MainActor
@Suite final class BringingTests {
    /// Stands in for the copying, and holds it up until it is let go.
    private final class Copying: Sendable {
        let asked = Mutex([[String]]())
        let problem = Mutex(String?.none)
        private let done = DispatchSemaphore(value: 0)
        func arrives() { done.signal() }
        func copy(_ files: [String]) throws -> [String] {
            asked.withLock { $0.append(files) }
            done.wait()
            if let problem = problem.withLock({ $0 }) { throw YondaError.Failed(message: problem) }
            return files.map { "/there/" + URL(filePath: $0).lastPathComponent }
        }
    }

    private let copying = Copying()
    private let pasteboard = NSPasteboard.withUniqueName()
    private let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-bring-\(UUID().uuidString)")
    private let session: Session
    private let connection = TestConnection()
    private let listener: Listener
    private let window: NSWindow
    private let picture = [WindowInfo(id: 4, title: "a", app: "b", width: 64, height: 48, kind: .window)]

    init() async throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        session = Session(
            arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: pasteboard),
            player: TestPlayer())
        session.first.copyFiles = { [copying] host, _, files in
            #expect(host == "studio")
            return try copying.copy(files)
        }
        listener = try #require(session.first.beginConnection())
        session.first.finishConnection(.success(connection), for: listener)
        // Never ordered in: nothing of it is seen.
        window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 64, height: 48), styleMask: .titled, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = session.first.video
        listener.connected(hostname: "studio")
        listener.windows(windows: picture)
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        await flush(listener)
        window.makeFirstResponder(session.first.video)
    }

    isolated deinit {
        session.disconnect()
        pasteboard.releaseGlobally()
        try? FileManager.default.removeItem(at: folder)
    }

    private func file(_ name: String, bytes: Int = 1) throws -> URL {
        let file = folder.appending(path: name)
        FileManager.default.createFile(atPath: file.path, contents: nil)
        let handle = try FileHandle(forWritingTo: file)
        try handle.truncate(atOffset: UInt64(bytes))
        try handle.close()
        return file
    }

    private func copyHere(_ files: [URL]) {
        pasteboard.clearContents()
        pasteboard.writeObjects(files as [NSURL])
    }

    @discardableResult private func press(_ code: UInt16, _ letter: String, _ flags: NSEvent.ModifierFlags = .command) -> Bool {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: letter, charactersIgnoringModifiers: letter, isARepeat: false, keyCode: code)!
        return session.first.video.performKeyEquivalent(with: event)
    }

    /// The copy arrives, and what follows from that has happened.
    private func arrive() async throws {
        copying.arrives()
        try await until { session.first.bringing?.isThere != false }
    }

    private func until(_ isSo: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(10)
        while !isSo() {
            try #require(ContinuousClock.now < limit)
            try await Task.sleep(for: .milliseconds(2))
        }
    }

    private var input: [InputEvent] { connection.recorded.input }
    private let pasted: [InputEvent] = [true, false].map { .key(usage: 0x19, down: $0, modifiers: modifierBits().meta) }
    private func clipboard(_ paths: String...) -> InputEvent {
        .clipboard(clipboard: Clipboard(text: paths.joined(separator: "\n"), png: nil, files: paths))
    }

    @Test func droppedFilesAreCopiedThenPasted() async throws {
        let files = try [file("a.png"), file("b.log")]
        let drag = Drag(files, on: pasteboard)
        #expect(session.first.video.draggingEntered(drag) == .copy)
        #expect(session.first.video.performDragOperation(drag))
        #expect(session.first.bringing == Bringing(files))
        // One lot at a time, and nothing is sent before it is there.
        #expect(session.first.video.draggingEntered(drag) == [])
        #expect(!session.first.video.performDragOperation(drag))
        #expect(input.isEmpty)
        try await arrive()
        #expect(input == [clipboard("/there/a.png", "/there/b.log")] + pasted)
        #expect(copying.asked.withLock { $0 } == [files.map(\.path)])
        #expect(session.first.bringing == nil && session.problem == nil)
        #expect(session.first.video.draggingEntered(drag) == .copy)
    }

    @Test func whatWasCopiedHereIsStillPastedAfterADrop() async throws {
        pasteboard.clearContents()
        pasteboard.setString("words", forType: .string)
        session.first.bring(files: [try file("a")])
        try await arrive()
        press(9, "v")
        #expect(input.dropFirst(3).first == .clipboard(clipboard: Clipboard(text: "words", png: nil)))
    }

    @Test func filesCopiedHereArePastedOnceTheyAreThereAndCopiedOnlyOnce() async throws {
        copyHere([try file("a.png")])
        #expect(press(9, "v"))
        // Impatience is not typing, and starts nothing.
        #expect(press(9, "v"))
        #expect(input.isEmpty)
        try await arrive()
        #expect(input == [clipboard("/there/a.png")] + pasted)
        press(9, "v")
        #expect(input == [clipboard("/there/a.png")] + pasted + pasted)
        #expect(copying.asked.withLock { $0.count } == 1)
        // With another key held it is another command, which carries no files.
        copyHere([try file("b")])
        press(9, "v", [.command, .option])
        #expect(session.first.bringing == nil)
    }

    @Test func otherFilesPastedMeanwhileAreRefusedWithAWord() async throws {
        copyHere([try file("a")])
        press(9, "v")
        press(9, "v")
        #expect(session.problem == nil)
        copyHere([try file("b")])
        #expect(press(9, "v"))
        #expect(session.problem == "Something is still being copied to studio. Paste again once it is there.")
        try await arrive()
        #expect(session.problem == nil, "it is there")
        #expect(input == [clipboard("/there/a")] + pasted)
        press(9, "v")
        try await arrive()
        #expect(input.suffix(3) == ([clipboard("/there/b")] + pasted)[...])
    }

    @Test func nothingIsPastedIntoTheMiddleOfTyping() async throws {
        session.first.bring(files: [try file("a.png")])
        session.first.video.send?(.key(usage: 4, down: true, modifiers: 0))
        pasteboard.clearContents()
        pasteboard.setString("older by now", forType: .string)
        try await arrive()
        #expect(input.dropFirst() == [clipboard("/there/a.png")])
        #expect(session.first.bringing?.isThere == true)
        #expect(session.first.bringing?.words(host: "studio") == "a.png is on studio. Press ⌘V to paste it.")
        press(9, "v")
        #expect(input.dropFirst(2) == pasted[...], "as it says, that pastes the file")
        #expect(session.first.bringing == nil)
    }

    /// The line is gone, and with it what it said about the next paste.
    @Test func whatWasCopiedHereMeanwhileIsPastedOnceTheLineIsGone() async throws {
        session.first.saysThere = 0.05
        session.first.bring(files: [try file("a")])
        session.first.video.send?(.text(text: "x"))
        pasteboard.clearContents()
        pasteboard.setString("a sentence", forType: .string)
        try await arrive()
        try await until { session.first.bringing == nil }
        press(9, "v")
        #expect(input.dropFirst(2).first == .clipboard(clipboard: Clipboard(text: "a sentence", png: nil)))

        // Files from here that were not pasted are still what was copied here last.
        copyHere([try file("b")])
        press(9, "v")
        session.first.video.send?(.text(text: "x"))
        try await arrive()
        try await until { session.first.bringing == nil }
        let before = input.count
        press(9, "v")
        #expect(input.dropFirst(before) == pasted[...])
        #expect(copying.asked.withLock { $0.count } == 2)
    }

    @Test func switchingToAnotherAppMeanwhileIsNotTyping() async throws {
        session.first.bring(files: [try file("a")])
        for down in [true, false] { session.first.video.send?(.key(usage: 0xE3, down: down, modifiers: 0)) }
        session.first.video.send?(.pointerMove(x: 0, y: 0))
        try await arrive()
        #expect(input.suffix(3) == ([clipboard("/there/a")] + pasted)[...])
    }

    @Test func filesWaitForAWindowIfNoneIsOpenWhenTheyArrive() async throws {
        session.first.bring(files: [try file("a")])
        listener.closed(reason: "closed")
        await flush(listener)
        copying.arrives()
        try await until { session.first.bringing == nil }
        #expect(input.isEmpty)
        #expect(session.first.video.draggingEntered(Drag([try file("b")], on: pasteboard)) == [], "there is nothing to drop on")
        listener.opened(window: 5, width: 64, height: 48, codec: "h264")
        await flush(listener)
        #expect(input == [clipboard("/there/a")])
        #expect(session.first.bringing?.isThere == true)
    }

    @Test func filesDoNotArriveInAnotherConnection() async throws {
        session.first.bring(files: [try file("a")])
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(listener)
        #expect(session.first.bringing == nil)
        copying.arrives()
        try await Task.sleep(for: .milliseconds(100))
        #expect(input.isEmpty)
        #expect(session.problem == "gone")
    }

    @Test func aCopyThatFailsSaysWhyAndCanBeTriedAgain() async throws {
        copying.problem.withLock { $0 = "no room" }
        copyHere([try file("a")])
        press(9, "v")
        copying.arrives()
        try await until { session.first.bringing == nil }
        #expect(session.problem == "no room")
        #expect(input.isEmpty)
        press(9, "v")
        #expect(session.first.bringing != nil)
        copying.arrives()
    }

    @Test func foldersAndWhatIsTooMuchAreRefused() throws {
        session.first.bring(files: [try file("a"), folder])
        #expect(session.problem == "Folders cannot be copied yet. Choose files.")
        let link = folder.appending(path: "link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: folder)
        #expect(Bringing.refusal(of: [link]) != nil)
        let many = (0...100).map { folder.appending(path: "\($0)") }
        #expect(Bringing.refusal(of: many.dropLast()) == nil)
        #expect(Bringing.refusal(of: many) == "Those are too many files to copy at once. Choose up to 100.")
        let half = Bringing.most / 2
        #expect(Bringing.refusal(of: [try file("b", bytes: half), try file("c", bytes: half)]) == nil)
        session.first.bring(files: [try file("b", bytes: half), try file("c", bytes: half + 1)])
        #expect(session.problem == "That is too large to drop here. Use yonda drop in a terminal.")
        #expect(session.first.bringing == nil)
        #expect(copying.asked.withLock { $0.isEmpty })
    }

    @Test func aTurnedOffClipboardCarriesNoFiles() throws {
        let clipboard = SharedClipboard(pasteboard: pasteboard, isOn: { false })
        copyHere([try file("a")])
        #expect(clipboard.filesToPaste() == nil)
    }
}

/// What the system hands a view that something is dragged over.
private final class Drag: NSObject, NSDraggingInfo {
    let draggingPasteboard: NSPasteboard
    init(_ files: [URL], on pasteboard: NSPasteboard) {
        draggingPasteboard = pasteboard
        pasteboard.clearContents()
        pasteboard.writeObjects(files as [NSURL])
    }
    var draggingDestinationWindow: NSWindow? { nil }
    var draggingSourceOperationMask: NSDragOperation { [.copy, .move] }
    var draggingLocation: NSPoint { .zero }
    var draggedImageLocation: NSPoint { .zero }
    var draggedImage: NSImage? { nil }
    var draggingSource: Any? { nil }
    var draggingSequenceNumber: Int { 1 }
    var draggingFormation: NSDraggingFormation = .default
    var animatesToDestination = false
    var numberOfValidItemsForDrop = 1
    var springLoadingHighlight: NSSpringLoadingHighlight { .none }
    func slideDraggedImage(to screenPoint: NSPoint) {}
    func resetSpringLoading() {}
    func enumerateDraggingItems(
        options: NSDraggingItemEnumerationOptions, for view: NSView?, classes: [AnyClass],
        searchOptions: [NSPasteboard.ReadingOptionKey: Any], using block: (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
    ) {}
}
