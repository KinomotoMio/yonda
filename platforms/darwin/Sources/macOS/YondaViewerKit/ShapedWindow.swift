import AppKit
import SwiftUI

/// While it is in a window, gives that window the shape of the picture in it, and afterwards
/// the size it had before.
///
/// The picture keeps its width or its height, whichever fills the room there is, and the
/// window closes in on it. When the person has dragged an edge, the picture follows that
/// edge. A window that fills the screen is left alone.
struct ShapedWindow: NSViewRepresentable {
    struct Shape: Equatable {
        /// What is shown, in points of the host's.
        var size: CGSize
        /// The height of what is under the picture.
        var below: CGFloat
        /// A bar that floats over the picture needs no space above it.
        var underTitleBar = false
    }

    let shape: Shape?
    /// The window is there for this only, and keeps its size.
    var keepsSize = false

    func makeNSView(context: Context) -> ShapingView {
        let view = ShapingView()
        view.keepsSize = keepsSize
        return view
    }
    func updateNSView(_ nsView: ShapingView, context: Context) { nsView.shape = shape }

    /// The size of the picture in a room of `room`: no larger than `most` times what it is on
    /// the host, and never less wide or high than the window can be.
    static func picture(_ size: CGSize, in room: CGSize, most: CGFloat = 1, least: CGSize) -> CGSize {
        let scale = min(room.width / size.width, room.height / size.height, most)
        return CGSize(width: max(least.width, (size.width * scale).rounded()), height: max(least.height, (size.height * scale).rounded()))
    }

    /// The same after the window was dragged from one room to another, no higher than `most`.
    static func picture(_ size: CGSize, dragged from: CGSize, to room: CGSize, least: CGSize, most: CGFloat) -> CGSize {
        let wider = abs(room.width / from.width - 1) >= abs(room.height / from.height - 1)
        let scale = min(wider ? room.width / size.width : room.height / size.height, most / size.height)
        return CGSize(width: max(least.width, (size.width * scale).rounded()), height: max(least.height, (size.height * scale).rounded()))
    }
}

final class ShapingView: NSView {
    var shape: ShapedWindow.Shape? {
        didSet { if shape != oldValue { settle() } }
    }

    var keepsSize = false
    /// The window as it was before, as it was last made, and as the person took hold of it.
    private var before: NSRect?
    private var made: NSRect?
    private var held: NSRect?
    /// The window says it is being dragged also while it is moved from here.
    private var isMoving = false
    private weak var shaped: NSWindow?
    private var watching: [any NSObjectProtocol] = []

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        watching.forEach(NotificationCenter.default.removeObserver)
        watching = []
        guard let window else { return giveBack() }
        shaped = window
        func watch(_ name: Notification.Name, _ act: @escaping @MainActor (ShapingView) -> Void) {
            watching.append(NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { act(self) } }
            })
        }
        watch(NSWindow.willStartLiveResizeNotification) { if !$0.isMoving { $0.held = $0.window?.frame } }
        watch(NSWindow.didEndLiveResizeNotification) { $0.follow() }
        watch(NSWindow.didExitFullScreenNotification) { $0.settle() }
        settle()
    }

    /// In the next turn: a window cannot change its size while its views are laid out.
    private func settle() {
        DispatchQueue.main.async { [weak self] in self?.shapeWindow() }
    }

    private func shapeWindow() {
        guard let window, let shape, !window.styleMask.contains(.fullScreen) else { return }
        if before == nil { before = window.frame }
        let most = room(of: window.screen?.visibleFrame ?? window.frame, under: shape)
        // Once it has its shape, what comes and goes under the picture does so below it, where
        // there is place for that. The picture itself is as large as it is.
        let isMade = made != nil
        let from = room(of: window.frame, under: isMade ? .init(size: shape.size, below: 0) : shape)
        let room = CGSize(width: min(from.width, most.width), height: min(from.height, most.height))
        resize(to: ShapedWindow.picture(shape.size, in: room, most: isMade ? .infinity : 1, least: least))
    }

    private func follow() {
        defer { held = nil }
        guard let window, let shape, let held, held.size != window.frame.size, !window.styleMask.contains(.fullScreen) else { return }
        let most = room(of: window.screen?.visibleFrame ?? window.frame, under: shape)
        resize(to: ShapedWindow.picture(
            shape.size, dragged: room(of: held, under: shape), to: room(of: window.frame, under: shape), least: least, most: most.height))
        // The size is the person's own from here on.
        before = nil
    }

    /// The least the picture's part of the window can be.
    private var least: CGSize {
        guard let window, let shape else { return .zero }
        let least = room(of: NSRect(origin: .zero, size: window.contentMinSize), under: shape)
        return CGSize(width: max(least.width, 200), height: max(least.height, 100))
    }

    private var toolbar: CGFloat {
        if shape?.underTitleBar == true { return 0 }
        return window.map { $0.frame.height - $0.contentLayoutRect.height } ?? 0
    }

    private func room(of frame: NSRect, under shape: ShapedWindow.Shape) -> CGSize {
        CGSize(width: frame.width, height: max(1, frame.height - toolbar - shape.below))
    }

    private func resize(to picture: CGSize) {
        guard let window, let shape else { return }
        let height = picture.height + toolbar + shape.below
        // Its upper left corner stays, where the way back is.
        let frame = NSRect(x: window.frame.minX, y: window.frame.maxY - height, width: picture.width, height: height)
        move(window, to: window.constrainFrameRect(frame, to: window.screen))
    }

    private func move(_ window: NSWindow, to frame: NSRect) {
        made = frame
        guard frame != window.frame else { return }
        isMoving = true
        NSAnimationContext.runAnimationGroup { context in
            context.duration = window.isVisible ? 0.25 : 0
            context.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            window.animator().setFrame(frame, display: true)
        } completionHandler: {
            MainActor.assumeIsolated { self.isMoving = false }
        }
    }

    /// Unless the person has made it another size since, or closed it.
    private func giveBack() {
        guard !keepsSize, let shaped, let before, let made, shaped.isVisible, !shaped.styleMask.contains(.fullScreen) else { return }
        // What is shown next may already have made it wider, where it was too narrow for that.
        guard shaped.frame == made || made.width < shaped.contentMinSize.width else { return }
        let frame = NSRect(x: made.minX, y: made.maxY - before.height, width: before.width, height: before.height)
        DispatchQueue.main.async { [self] in
            move(shaped, to: shaped.constrainFrameRect(frame, to: shaped.screen))
            self.before = nil
            self.made = nil
        }
    }
}
