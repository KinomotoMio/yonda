import AppKit

/// Whether the picture can be seen at all: not in a window that is covered, minimised, on
/// another desktop or on a display that is off. After a moment of that the host is told to
/// rest, and as soon as it can be seen again to go on. The last picture stays meanwhile.
/// Lives on the main thread.
final class Unseen {
    /// Passing over the window on the way to another is not worth a pause.
    static let patience: TimeInterval = 3

    private(set) var isResting = false
    /// Told when that changes.
    var changed: ((Bool) -> Void)?
    var isVisible: () -> Bool
    var now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }

    private var unseenSince: TimeInterval?
    private var again: DispatchWorkItem?
    private var watch: NSObjectProtocol?

    init(_ view: VideoView) {
        // A view with no window is on its way into one or out of it.
        isVisible = { [weak view] in view?.window?.occlusionState.contains(.visible) ?? true }
        watch = NotificationCenter.default.addObserver(
            forName: NSWindow.didChangeOcclusionStateNotification, object: nil, queue: .main
        ) { [weak self, weak view] note in
            if let window = view?.window, note.object as? NSWindow === window { self?.look() }
        }
        view.windowChanged = { [weak self] in self?.look() }
    }

    deinit {
        again?.cancel()
        if let watch { NotificationCenter.default.removeObserver(watch) }
    }

    func look() {
        again?.cancel()
        again = nil
        guard !isVisible() else {
            unseenSince = nil
            rest(false)
            return
        }
        let since = unseenSince ?? now()
        unseenSince = since
        let left = Self.patience - (now() - since)
        guard left > 0 else { return rest(true) }
        let later = DispatchWorkItem { [weak self] in self?.look() }
        again = later
        DispatchQueue.main.asyncAfter(deadline: .now() + left, execute: later)
    }

    private func rest(_ resting: Bool) {
        guard resting != isResting else { return }
        isResting = resting
        changed?(resting)
    }
}
