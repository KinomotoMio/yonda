import AppKit
import Carbon.HIToolbox

/// Input methods on this Mac, over a picture of another one. Chinese is composed here, where
/// there is no delay, and the host is sent the characters. What is being composed is shown
/// beside where the person last clicked, since only the host knows where its caret is.
extension VideoView: NSTextInputClient {
    /// Whether what is typed goes through an input method here. With a plain keyboard layout
    /// keys are sent as keys, and the host makes of them what it will.
    static var isComposing: Bool {
        guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
            let property = TISGetInputSourceProperty(source, kTISPropertyInputSourceType)
        else { return false }
        let type = Unmanaged<CFString>.fromOpaque(property).takeUnretainedValue()
        return type != kTISTypeKeyboardLayout
    }

    /// Offers the key to the input method. False if it should go to the host as it is: the
    /// input method had no use for it, or it is a letter typed as a letter.
    func compose(_ event: NSEvent) -> Bool {
        guard event.modifierFlags.isDisjoint(with: [.command, .control]), let inputContext else { return false }
        passes = false
        offered = event
        defer { offered = nil }
        return inputContext.handleEvent(event) && !passes
    }

    func insertText(_ string: Any, replacementRange: NSRange) {
        let text = (string as? NSAttributedString)?.string ?? string as? String ?? ""
        let composed = !composition.text.isEmpty
        composition.show("", in: self)
        // An input method in its Latin mode hands the letter back.
        if !composed, let offered, text == offered.characters, text.allSatisfy(\.isASCII) {
            passes = true
        } else if !text.isEmpty {
            send?(.text(text: text))
        }
    }

    /// Return, arrows, delete and the rest, when nothing is being composed.
    override func doCommand(by selector: Selector) { passes = true }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        composition.show((string as? NSAttributedString)?.string ?? string as? String ?? "", in: self)
    }

    func unmarkText() {
        let text = composition.text
        composition.show("", in: self)
        if !text.isEmpty { send?(.text(text: text)) }
    }

    func hasMarkedText() -> Bool { !composition.text.isEmpty }
    func markedRange() -> NSRange {
        composition.text.isEmpty ? NSRange(location: NSNotFound, length: 0) : NSRange(location: 0, length: composition.text.utf16.count)
    }
    func selectedRange() -> NSRange { NSRange(location: composition.text.utf16.count, length: 0) }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func characterIndex(for point: NSPoint) -> Int { NSNotFound }

    /// Where the list of candidates goes: under what is being composed.
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        window?.convertToScreen(convert(composition.place(in: self), to: nil)) ?? .zero
    }

    /// Nothing half composed is left behind when the keyboard goes elsewhere.
    func stopComposing() {
        inputContext?.discardMarkedText()
        composition.show("", in: self)
    }
}

/// What is being composed, over the picture.
final class Composition: NSView {
    private(set) var text = ""
    /// Where the person last clicked, in the view this is shown in.
    var anchor: CGPoint?
    private let label = NSTextField(labelWithString: "")

    init() {
        super.init(frame: .zero)
        let glass = NSGlassEffectView()
        glass.cornerRadius = 8
        glass.contentView = label
        glass.autoresizingMask = [.width, .height]
        addSubview(glass)
        label.alignment = .center
        isHidden = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func show(_ text: String, in view: NSView) {
        self.text = text
        isHidden = text.isEmpty
        guard !text.isEmpty else { return }
        if superview !== view { view.addSubview(self) }
        label.attributedStringValue = NSAttributedString(
            string: text, attributes: [.font: NSFont.systemFont(ofSize: 15), .underlineStyle: NSUnderlineStyle.single.rawValue])
        frame = place(in: view)
        subviews.first?.frame = bounds
    }

    func place(in view: NSView) -> CGRect {
        let fitting = label.fittingSize
        let size = CGSize(width: max(fitting.width + 20, 32), height: fitting.height + 10)
        let anchor = anchor ?? CGPoint(x: view.bounds.midX - size.width / 2, y: view.bounds.minY + 60)
        // Below the click, and never off the picture.
        return CGRect(
            x: min(max(anchor.x, 8), max(view.bounds.width - size.width - 8, 8)),
            y: min(max(anchor.y - size.height - 14, 8), max(view.bounds.height - size.height - 8, 8)),
            width: size.width, height: size.height)
    }
}
