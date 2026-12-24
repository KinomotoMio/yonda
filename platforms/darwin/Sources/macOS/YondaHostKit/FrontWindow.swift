import CoreGraphics
import Foundation

/// A window that can be put where clicks and keys go.
protocol Raisable {
    var window: CGWindowID { get }
    /// Nil if its app does not say.
    func isInFront() -> Bool?
    func raise()
}

/// Which window clicks and keys go to. There is one in front whatever number of clients act
/// here, so all of them share this: bringing one window forward takes the place of another.
/// Used on one queue only.
final class FrontWindow {
    /// Asking costs a round trip to the app; while typing, the last answer is good enough.
    private static let holds = Duration.milliseconds(250)
    /// An app that hangs takes as long as it is waited for each time it is asked, and keys for
    /// other windows wait too.
    private static let holdsWithoutAnAnswer = Duration.seconds(2)
    private static let takesAtMost = Duration.milliseconds(500)
    /// After a pause this long it is another scroll.
    private static let scrollEnds = Duration.seconds(1)

    private let now: () -> ContinuousClock.Instant
    private let pause: () -> Void
    private var known: (window: CGWindowID, until: ContinuousClock.Instant)?
    private var scrolling: (window: CGWindowID, until: ContinuousClock.Instant)?

    init(now: @escaping () -> ContinuousClock.Instant = { .now }, pause: @escaping () -> Void = { usleep(15_000) }) {
        self.now = now
        self.pause = pause
    }

    /// Puts the window in front if it is not, and waits until it is, so that the event that
    /// follows lands on it.
    func bring(_ target: some Raisable) {
        if scrolling?.window != target.window { scrolling = nil }
        if let known, known.window == target.window, now() < known.until { return }
        var isInFront = target.isInFront()
        if isInFront != true {
            known = nil
            target.raise()
            let deadline = now() + Self.takesAtMost
            while isInFront == false, now() < deadline {
                isInFront = target.isInFront()
                if isInFront == false { pause() }
            }
        }
        known = (target.window, now() + (isInFront == nil ? Self.holdsWithoutAnAnswer : Self.holds))
    }

    /// As a scroll begins. What is scrolled is whatever lies under the pointer, which may be
    /// another window. Not again until it ends, and never waited for: some panels never become
    /// the main window of their app, and scrolling would stutter over them.
    func bringForScrolling(_ target: some Raisable) {
        let goesOn = scrolling.map { $0.window == target.window && now() < $0.until } ?? false
        scrolling = (target.window, now() + Self.scrollEnds)
        if goesOn { return }
        if let known, known.window == target.window, now() < known.until { return }
        if target.isInFront() == true {
            known = (target.window, now() + Self.holds)
        } else {
            known = nil
            target.raise()
        }
    }
}
