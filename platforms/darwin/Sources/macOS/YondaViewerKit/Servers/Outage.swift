import Foundation
import Observation

/// The time in which the other Mac cannot be reached, though nobody has left it. What was known of
/// it stands meanwhile, and is not up to date. Lives on the main thread.
@Observable
final class Outage {
    /// Nil while there is none.
    private(set) var since: Date?
    /// It has gone on for long enough to be spoken of. A blink of the network shows nothing.
    private(set) var isMissed = false
    var isOn: Bool { since != nil }

    /// After how many seconds it is spoken of.
    @ObservationIgnored var patience = 1.5
    /// Called when it has gone on for that long.
    @ObservationIgnored var missed: () -> Void = {}
    @ObservationIgnored private var count = 0

    /// One that goes on has begun when it began.
    func begin() {
        guard since == nil else { return }
        since = .now
        count += 1
        let count = count
        DispatchQueue.main.asyncAfter(deadline: .now() + patience) { [weak self] in
            guard let self, count == self.count, isOn else { return }
            isMissed = true
            missed()
        }
    }

    func end() {
        guard isOn else { return }
        (since, isMissed) = (nil, false)
    }
}
