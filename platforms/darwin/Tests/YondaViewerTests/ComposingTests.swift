import AppKit
import Testing
import YondaCore
@testable import YondaViewerKit

/// What an input method does to the view, without one: it calls these, whichever it is.
@MainActor
@Suite struct ComposingTests {
    private final class Sent { var events: [InputEvent] = [] }

    private func view() -> (VideoView, Sent) {
        let view = VideoView(frame: CGRect(x: 0, y: 0, width: 800, height: 600))
        let sent = Sent()
        view.send = { sent.events.append($0) }
        return (view, sent)
    }

    private func key(_ characters: String, code: UInt16) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
    }

    private let anywhere = NSRange(location: NSNotFound, length: 0)

    @Test func onlyTheChosenCharactersAreSent() {
        let (view, sent) = view()
        for spelling in ["n", "ni", "ni hao"] {
            view.setMarkedText(spelling, selectedRange: NSRange(location: spelling.count, length: 0), replacementRange: anywhere)
        }
        #expect(view.hasMarkedText())
        #expect(view.markedRange() == NSRange(location: 0, length: 6))
        #expect(!view.composition.isHidden)
        #expect(view.bounds.contains(view.composition.frame))
        #expect(sent.events.isEmpty)

        view.insertText("你好", replacementRange: anywhere)
        #expect(!view.hasMarkedText())
        #expect(view.composition.isHidden)
        guard case .text(let text) = sent.events.first, sent.events.count == 1 else { Issue.record("\(sent.events)"); return }
        #expect(text == "你好")
    }

    @Test func aLetterTypedAsALetterIsAKey() throws {
        let (view, sent) = view()
        view.offered = try key("a", code: 0)
        view.insertText("a", replacementRange: anywhere)
        #expect(view.passes)
        #expect(sent.events.isEmpty)

        // The same key, which this input method makes into something else.
        view.passes = false
        view.offered = try key(",", code: 43)
        view.insertText("，", replacementRange: anywhere)
        #expect(!view.passes)
        #expect(sent.events.count == 1)
    }

    @Test func whatIsLeftHalfComposedIsNotSentWhenTheKeyboardGoesElsewhere() {
        let (view, sent) = view()
        view.setMarkedText("ni", selectedRange: NSRange(location: 2, length: 0), replacementRange: anywhere)
        view.stopComposing()
        #expect(!view.hasMarkedText())
        #expect(sent.events.isEmpty)
    }

    @Test func theCompositionStaysOnThePicture() {
        let (view, _) = view()
        for anchor in [CGPoint(x: 0, y: 0), CGPoint(x: 799, y: 599), CGPoint(x: 799, y: 2)] {
            view.composition.anchor = anchor
            view.setMarkedText("zhong wen shu ru", selectedRange: NSRange(location: 0, length: 0), replacementRange: anywhere)
            #expect(view.bounds.contains(view.composition.frame), "\(anchor)")
        }
    }

    @Test func aKeyTheHostNeverSawGoDownDoesNotComeUp() throws {
        let (view, sent) = view()
        view.keyUp(with: try key("n", code: 45))
        #expect(sent.events.isEmpty)
    }
}
