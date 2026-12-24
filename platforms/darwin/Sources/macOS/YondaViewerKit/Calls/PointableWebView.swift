import AppKit
import WebKit

/// A web view with a layer over it that is there only while the person points at something:
/// it takes the clicks, so that pointing at a button does not press it.
@MainActor
final class PointableWebView: NSView {
    let web = UsedWebView(frame: .zero, configuration: WKWebViewConfiguration())
    let catcher = Catcher()
    private let outlined = Outline()
    /// Lies between the page and the line around what the person points at.
    var marks: MarksView? {
        didSet {
            oldValue?.removeFromSuperview()
            guard let marks else { return }
            marks.frame = bounds
            marks.autoresizingMask = [.width, .height]
            addSubview(marks, positioned: .above, relativeTo: web)
            marks.open = open
        }
    }

    /// What is outlined, in the page's own coordinates.
    var outline: CGRect? {
        didSet { if outline != oldValue { drawOutline() } }
    }

    /// How much of each edge is under something that floats over the page. The page runs on
    /// under it, and lays itself out in what is left.
    var covered = NSEdgeInsets() {
        didSet {
            guard !NSEdgeInsetsEqual(covered, oldValue) else { return }
            web.obscuredContentInsets = covered
            drawOutline()
            marks?.open = open
        }
    }

    /// The part of this view that nothing floats over: where the page's own coordinates begin.
    var open: CGRect {
        CGRect(
            x: covered.left, y: covered.top, width: max(0, bounds.width - covered.left - covered.right),
            height: max(0, bounds.height - covered.top - covered.bottom))
    }

    /// Whether something is said in its place, such as that it has stopped. It is not seen then.
    var isReplaced = false

    /// Whether the person has it before them: in a window that is there, and not behind another
    /// version of the page.
    var isInFront: Bool {
        !isReplaced && window?.isVisible == true && superview?.subviews.last { $0 is PointableWebView } === self
    }

    private func drawOutline() {
        outlined.show(outline?.offsetBy(dx: covered.left, dy: covered.top), gliding: isCatching)
    }

    var isCatching = false {
        didSet {
            guard isCatching != oldValue else { return }
            catcher.isHidden = !isCatching
            window?.makeFirstResponder(isCatching ? catcher : web)
        }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        catcher.isHidden = true
        catcher.behind = web
        for view in [web, outlined, catcher] {
            view.frame = bounds
            view.autoresizingMask = [.width, .height]
            addSubview(view)
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override var isFlipped: Bool { true }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        marks?.open = open
    }
}

/// Says when the person turns to the page: what floats over it can make room then.
@MainActor
final class UsedWebView: WKWebView {
    var used: () -> Void = {}

    override func mouseDown(with event: NSEvent) {
        used()
        super.mouseDown(with: event)
    }

    override func scrollWheel(with event: NSEvent) {
        if abs(event.scrollingDeltaY) > 1 { used() }
        super.scrollWheel(with: event)
    }
}

/// Takes the pointer while the person points. Scrolling still reaches the page.
@MainActor
final class Catcher: NSView {
    var moved: (CGPoint) -> Void = { _ in }
    var clicked: (CGPoint) -> Void = { _ in }
    var cancelled: () -> Void = {}
    weak var behind: NSView?

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(
            NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect, .cursorUpdate], owner: self))
    }

    override func cursorUpdate(with event: NSEvent) { NSCursor.crosshair.set() }
    override func mouseMoved(with event: NSEvent) { moved(convert(event.locationInWindow, from: nil)) }
    override func mouseDragged(with event: NSEvent) { mouseMoved(with: event) }
    override func mouseDown(with event: NSEvent) { mouseMoved(with: event) }
    override func mouseUp(with event: NSEvent) { clicked(convert(event.locationInWindow, from: nil)) }
    override func scrollWheel(with event: NSEvent) { behind?.scrollWheel(with: event) }
    override func cancelOperation(_ sender: Any?) { cancelled() }
    override func keyDown(with event: NSEvent) { interpretKeyEvents([event]) }
}

/// The line around what is pointed at.
@MainActor
final class Outline: NSView {
    private let line = CALayer()
    private static let width: CGFloat = 2
    private static let radius: CGFloat = 6

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        line.isHidden = true
        line.borderWidth = Self.width
        line.cornerRadius = Self.radius
        line.cornerCurve = .continuous
        layer?.addSublayer(line)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override var isFlipped: Bool { true }
    /// Only to be seen: the page below keeps the pointer.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    /// `gliding` from one thing to the next while the person looks for what to point at. A
    /// page that scrolls takes the line with it at once.
    func show(_ box: CGRect?, gliding: Bool) {
        CATransaction.begin()
        defer { CATransaction.commit() }
        let still = !gliding || line.isHidden || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        CATransaction.setDisableActions(still)
        CATransaction.setAnimationDuration(0.12)
        CATransaction.setAnimationTimingFunction(CAMediaTimingFunction(name: .easeOut))
        line.isHidden = box == nil
        guard let box else { return }
        effectiveAppearance.performAsCurrentDrawingAppearance {
            line.borderColor = NSColor.call.cgColor
            line.backgroundColor = NSColor.call.withAlphaComponent(0.1).cgColor
        }
        line.frame = Self.around(box)
    }

    /// The same line in a picture of the page, without the tint: the agent is to see the
    /// colours as they are.
    static func draw(_ box: CGRect) {
        let path = NSBezierPath(roundedRect: around(box).insetBy(dx: width / 2, dy: width / 2), xRadius: radius, yRadius: radius)
        path.lineWidth = width
        NSColor.call.setStroke()
        path.stroke()
    }

    private static func around(_ box: CGRect) -> CGRect { box.insetBy(dx: -width - 1, dy: -width - 1) }
}
