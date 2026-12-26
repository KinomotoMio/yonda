import AppKit
import CoreVideo
import YondaCore

/// Shows the host window's picture and turns what the person does over it into input for
/// the host. While this view has the keyboard, keys go to the host, not to this app.
final class VideoView: NSView {
    /// Where input goes. Called on the main thread.
    var send: ((InputEvent) -> Void)?
    /// Called before the keys that paste are sent.
    var willPaste: (() -> Void)?
    /// Called before that: whether files are to be pasted, which takes longer. The keys are
    /// then not sent now.
    var willPasteFiles: (() -> Bool)?
    /// Whether files can be dropped here now, and what takes them.
    var takesFiles: (() -> Bool)?
    var filesDropped: (([URL]) -> Void)?
    /// Told what the picture's top edge looks like, when it begins and while it changes.
    var edgeChanged: ((PictureEdge) -> Void)?
    /// Told when the view has come into a window, or out of one.
    var windowChanged: (() -> Void)?
    /// How round the corners of what is shown are, as a share of its width. What a picture
    /// has outside of them is black, and is left out.
    var roundness: CGFloat = 0 {
        didSet { needsLayout = true }
    }

    private var picture: CVPixelBuffer?
    private var edgeAwaited = false
    private var hadEdge = false
    private var pressed: Set<UInt8> = []
    /// Keys the host was told went down, which are the ones it is told come up.
    private var keysDown: Set<UInt16> = []
    /// The same for modifier keys, left and right apart.
    private var modifiersDown: Set<UInt16> = []
    /// Where the host was last told the pointer is.
    private var lastPosition = (x: 0.0, y: 0.0)
    private var resignWatch: NSObjectProtocol?
    let composition = Composition()
    /// There is nobody to give anything to, so commands are this Mac's meanwhile.
    var isIdle = false
    /// The key an input method is being offered, and whether it had no use for it.
    var offered: NSEvent?
    var passes = false
    private let bits = modifierBits()

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.contentsGravity = .resizeAspect
        layer?.cornerCurve = .continuous
        layer?.masksToBounds = true
        registerForDraggedTypes([.fileURL])
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    deinit { if let resignWatch { NotificationCenter.default.removeObserver(resignWatch) } }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        guard newWindow !== window else { return }
        letGo()
        if let resignWatch { NotificationCenter.default.removeObserver(resignWatch) }
        resignWatch = newWindow.map { window in
            NotificationCenter.default.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: nil) {
                [weak self] _ in self?.letGo()
            }
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        windowChanged?()
    }

    /// Has everything come up that the host was told is down. From here on this view does not
    /// hear of it: after ⌘Tab, Command comes up in another app.
    func letGo() {
        let (x, y) = lastPosition
        for button in pressed.sorted() { send?(.pointerUp(x: x, y: y, button: button)) }
        for code in keysDown.sorted() + modifiersDown.sorted() {
            guard let usage = usageForMacKey(keyCode: code) else { continue }
            send?(.key(usage: usage, down: false, modifiers: 0))
        }
        pressed = []
        keysDown = []
        modifiersDown = []
    }

    func show(_ picture: CVPixelBuffer?) {
        // Holding on to the picture keeps the decoder from reusing its memory while it is shown.
        self.picture = picture
        layer?.contents = picture
        if picture == nil { hadEdge = false } else { lookAtEdge() }
        if !hadEdge { needsLayout = true }
    }

    /// Freeze the decoder's pixels at their own resolution, before the layer fits
    /// them into this window. Neither the local desktop nor the toolbar is in it.
    func still() -> CGImage? {
        guard let picture else { return nil }
        let frame = CIImage(cvPixelBuffer: picture)
        return Self.edges.context.createCGImage(frame, from: frame.extent)
    }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.cornerRadius = roundness * bounds.width
        if let picture {
            let size = CGSize(width: CVPixelBufferGetWidth(picture), height: CVPixelBufferGetHeight(picture))
            layer?.contentsGravity = RemotePicture.isShaped(bounds.size, as: size) ? .resize : .resizeAspect
        }
        CATransaction.commit()
    }

    private static let edges = (queue: DispatchQueue(label: "yonda.viewer.edge"), context: CIContext())

    /// At once for the first picture, then no more than twice a second, and never without a
    /// look at the last one.
    private func lookAtEdge() {
        guard edgeChanged != nil, !edgeAwaited else { return }
        edgeAwaited = true
        DispatchQueue.main.asyncAfter(deadline: .now() + (hadEdge ? 0.5 : 0)) { [weak self] in
            guard let self else { return }
            edgeAwaited = false
            guard let picture else { return }
            hadEdge = true
            let size = CGSize(width: CVPixelBufferGetWidth(picture), height: CVPixelBufferGetHeight(picture))
            let (corners, reach) = (Int((roundness * size.width).rounded(.up)), max(1, Int(size.width / 800)))
            // The first few rows: a window has a line of light along its edge.
            let top = CGRect(x: 0, y: size.height - 4, width: size.width, height: 4)
            Self.edges.queue.async { [weak self] in
                let image = CIImage(cvPixelBuffer: picture)
                guard let strip = Self.edges.context.createCGImage(image, from: top),
                    let edge = PictureEdge(of: strip, reach: reach, corners: corners)
                else { return }
                DispatchQueue.main.async { self?.edgeChanged?(edge) }
            }
        }
    }

    override var acceptsFirstResponder: Bool { true }

    override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(
            NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    /// Where the picture sits inside the view (it keeps its shape, so there may be bars).
    private var pictureRect: CGRect? {
        guard let picture, bounds.width > 0, bounds.height > 0 else { return nil }
        let size = CGSize(width: CVPixelBufferGetWidth(picture), height: CVPixelBufferGetHeight(picture))
        // Where the shapes are all but the same, it fills the view: see `RemotePicture`.
        if RemotePicture.isShaped(bounds.size, as: size) { return bounds }
        let scale = min(bounds.width / size.width, bounds.height / size.height)
        let fitted = CGSize(width: size.width * scale, height: size.height * scale)
        return CGRect(
            x: bounds.midX - fitted.width / 2, y: bounds.midY - fitted.height / 2, width: fitted.width, height: fitted.height)
    }

    /// The pointer's position as fractions of the picture, origin at the top left.
    private func position(of event: NSEvent) -> (x: Double, y: Double)? {
        guard let rect = pictureRect else { return nil }
        let point = convert(event.locationInWindow, from: nil)
        let x = (point.x - rect.minX) / rect.width
        let y = 1 - (point.y - rect.minY) / rect.height
        return (min(max(x, 0), 1), min(max(y, 0), 1))
    }

    private func pointer(_ event: NSEvent, _ make: (Double, Double) -> InputEvent) {
        guard let position = position(of: event) else { return }
        lastPosition = position
        send?(make(position.x, position.y))
    }

    private func down(_ event: NSEvent, button: UInt8) {
        window?.makeFirstResponder(self)
        // As anywhere else, a click takes what was being composed as it stands.
        if hasMarkedText() {
            unmarkText()
            inputContext?.discardMarkedText()
        }
        composition.anchor = convert(event.locationInWindow, from: nil)
        // A drag may leave the picture and is held at its edge, but a press that is not on
        // the picture is not a press on the host's window: pass nothing on.
        guard let rect = pictureRect, rect.contains(convert(event.locationInWindow, from: nil)) else { return }
        pressed.insert(button)
        pointer(event) { .pointerDown(x: $0, y: $1, button: button, clicks: UInt8(min(max(event.clickCount, 1), 3))) }
    }

    /// Only a button the host saw go down is reported coming up.
    private func up(_ event: NSEvent, button: UInt8) {
        guard pressed.remove(button) != nil else { return }
        pointer(event) { .pointerUp(x: $0, y: $1, button: button) }
    }

    override func mouseDown(with event: NSEvent) { down(event, button: 0) }
    override func rightMouseDown(with event: NSEvent) { down(event, button: 1) }
    override func otherMouseDown(with event: NSEvent) { down(event, button: 2) }
    override func mouseUp(with event: NSEvent) { up(event, button: 0) }
    override func rightMouseUp(with event: NSEvent) { up(event, button: 1) }
    override func otherMouseUp(with event: NSEvent) { up(event, button: 2) }
    override func mouseMoved(with event: NSEvent) { pointer(event) { .pointerMove(x: $0, y: $1) } }
    override func mouseDragged(with event: NSEvent) { pointer(event) { .pointerMove(x: $0, y: $1) } }
    override func rightMouseDragged(with event: NSEvent) { pointer(event) { .pointerMove(x: $0, y: $1) } }
    override func otherMouseDragged(with event: NSEvent) { pointer(event) { .pointerMove(x: $0, y: $1) } }

    override func scrollWheel(with event: NSEvent) {
        // A mouse wheel reports lines; a trackpad reports points.
        let scale: CGFloat = event.hasPreciseScrollingDeltas ? 1 : 10
        pointer(event) { .scroll(x: $0, y: $1, dx: event.scrollingDeltaX * scale, dy: event.scrollingDeltaY * scale) }
    }

    private func modifiers(_ flags: NSEvent.ModifierFlags) -> UInt8 {
        var result: UInt8 = 0
        if flags.contains(.shift) { result |= bits.shift }
        if flags.contains(.control) { result |= bits.control }
        if flags.contains(.option) { result |= bits.alt }
        if flags.contains(.command) { result |= bits.meta }
        if flags.contains(.capsLock) { result |= bits.capsLock }
        if flags.contains(.function) { result |= bits.function }
        return result
    }

    private func key(_ event: NSEvent, down: Bool) {
        guard let usage = usageForMacKey(keyCode: event.keyCode) else { return }
        send?(.key(usage: usage, down: down, modifiers: modifiers(event.modifierFlags)))
    }

    override func keyDown(with event: NSEvent) {
        if Self.isComposing, compose(event) { return }
        press(event)
    }

    /// A key that goes to the host as it is.
    func press(_ event: NSEvent) {
        keysDown.insert(event.keyCode)
        key(event, down: true)
    }

    override func keyUp(with event: NSEvent) {
        if keysDown.remove(event.keyCode) != nil { key(event, down: false) }
    }

    override func resignFirstResponder() -> Bool {
        stopComposing()
        letGo()
        return super.resignFirstResponder()
    }

    override func flagsChanged(with event: NSEvent) {
        // The event names the modifier key that changed. The flags say whether one of its kind
        // is down, which with both Shifts held is no answer to whether this one is.
        let flag: NSEvent.ModifierFlags? =
            switch event.keyCode {
            case 0x38, 0x3C: .shift
            case 0x3B, 0x3E: .control
            case 0x3A, 0x3D: .option
            case 0x37, 0x36: .command
            case 0x39: .capsLock
            default: nil
            }
        guard let flag else { return }
        let isOn = event.modifierFlags.contains(flag)
        if flag == .capsLock {
            key(event, down: isOn)
        } else if modifiersDown.remove(event.keyCode) != nil {
            key(event, down: false)
        } else if isOn {
            modifiersDown.insert(event.keyCode)
            key(event, down: true)
        }
    }

    /// Command shortcuts are offered to every view before anything else. While this view has
    /// the keyboard they belong to the host — except ⌘Q, which must stay a way out. The system
    /// never reports the key going up while Command is held, so both are sent here.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard !isIdle, window?.firstResponder === self, event.type == .keyDown, event.modifierFlags.contains(.command),
            event.charactersIgnoringModifiers?.lowercased() != "q"
        else { return super.performKeyEquivalent(with: event) }
        if event.charactersIgnoringModifiers?.lowercased() == "v" {
            // With another key held it is another command, such as Finder's to move files.
            if event.modifierFlags.isDisjoint(with: [.shift, .option, .control]), willPasteFiles?() == true { return true }
            willPaste?()
        }
        key(event, down: true)
        key(event, down: false)
        return true
    }

    // MARK: Files dropped here. They go where the host's cursor is and not where they are let
    // go of: a click there could press a button.

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        sender.draggingSourceOperationMask.contains(.copy) && takesFiles?() == true && !files(of: sender).isEmpty ? .copy : []
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        let files = files(of: sender)
        guard !files.isEmpty, takesFiles?() == true else { return false }
        filesDropped?(files)
        return true
    }

    private func files(of sender: any NSDraggingInfo) -> [URL] {
        sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }
}
