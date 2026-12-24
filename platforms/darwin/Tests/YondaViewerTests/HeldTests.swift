import AppKit
import CoreVideo
import Testing
import YondaCore
@testable import YondaViewerKit

/// What the host is told comes up, from events made here and given to the view directly.
@MainActor
@Suite final class HeldTests {
    private var window: NSWindow
    private let view: VideoView
    private var sent: [InputEvent] = []

    init() {
        // Never ordered in: nothing of it is seen.
        window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: .titled, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        view = VideoView(frame: CGRect(x: 0, y: 0, width: 400, height: 300))
        window.contentView = view
        var picture: CVPixelBuffer?
        CVPixelBufferCreate(nil, 400, 300, kCVPixelFormatType_32BGRA, nil, &picture)
        view.show(picture)
        view.send = { [weak self] in self?.sent.append($0) }
    }

    private func modifier(_ code: UInt16, _ flags: NSEvent.ModifierFlags) {
        view.flagsChanged(with: key(.flagsChanged, code, flags))
    }

    private func key(_ type: NSEvent.EventType, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.keyEvent(
            with: type, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code)!
    }

    private func mouse(_ type: NSEvent.EventType, _ x: CGFloat, _ y: CGFloat) -> NSEvent {
        NSEvent.mouseEvent(
            with: type, location: CGPoint(x: x, y: y), modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
            context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
    }

    private func resignKey() {
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
    }

    private func up(_ usage: UInt16) -> InputEvent { .key(usage: usage, down: false, modifiers: 0) }

    @Test func commandComesUpWhenAnotherAppIsSwitchedTo() {
        modifier(0x37, .command)
        #expect(sent.count == 1)
        resignKey()
        #expect(Array(sent.dropFirst()) == [up(0xE3)])
        // The key itself comes up later, perhaps heard here and perhaps not.
        modifier(0x37, [])
        resignKey()
        #expect(sent.count == 2)
        // And it is a key as before afterwards.
        modifier(0x37, .command)
        modifier(0x37, [])
        #expect(sent.count == 4)
    }

    @Test func oneOfTwoShiftsComesUp() {
        modifier(0x38, .shift)
        modifier(0x3C, .shift)
        modifier(0x38, .shift)
        let downs = sent.map { event -> String in
            guard case .key(let usage, let down, _) = event else { return "" }
            return "\(usage) \(down)"
        }
        #expect(downs == ["225 true", "229 true", "225 false"])
        resignKey()
        #expect(Array(sent.dropFirst(3)) == [up(0xE5)])
    }

    @Test func capsLockIsAStateAndIsNotLetGoOf() {
        modifier(0x39, .capsLock)
        resignKey()
        #expect(sent.count == 1)
    }

    @Test func aButtonComesUpWhereThePointerWasLast() {
        view.mouseDown(with: mouse(.leftMouseDown, 100, 150))
        view.mouseDragged(with: mouse(.leftMouseDragged, 200, 75))
        resignKey()
        #expect(sent.last == .pointerUp(x: 0.5, y: 0.75, button: 0))
        let count = sent.count
        view.mouseUp(with: mouse(.leftMouseUp, 200, 75))
        #expect(sent.count == count)
    }

    @Test func keysComeUpWhenTheKeyboardGoesElsewhereInTheWindow() {
        window.makeFirstResponder(view)
        modifier(0x3A, .option)
        view.press(key(.keyDown, 0x00))
        window.makeFirstResponder(nil)
        #expect(Array(sent.dropFirst(2)) == [up(0x04), up(0xE2)])
        view.keyUp(with: key(.keyUp, 0x00))
        #expect(sent.count == 4)
    }

    @Test func anotherWindowIsWatchedAfterTheViewMovedToIt() {
        let old = window
        let new = NSWindow(contentRect: old.frame, styleMask: .titled, backing: .buffered, defer: true)
        new.isReleasedWhenClosed = false
        modifier(0x37, .command)
        old.contentView = nil
        #expect(Array(sent.dropFirst()) == [up(0xE3)])
        new.contentView = view
        window = new
        modifier(0x37, .command)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: old)
        #expect(sent.count == 3)
        resignKey()
        #expect(sent.count == 4)
    }
}
