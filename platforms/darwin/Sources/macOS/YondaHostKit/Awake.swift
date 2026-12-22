import Foundation
import IOKit.pwr_mgt

/// Keeps this Mac from going to sleep by itself, for as long as it is held on to. Closing
/// the lid still puts a laptop to sleep.
final class Awake: @unchecked Sendable {
    enum What {
        /// Reachable, with the display free to turn off.
        case system
        /// Being looked at: a display that is off has no picture to send.
        case display
    }

    private var assertion = IOPMAssertionID(0)

    init?(_ what: What, because reason: String) {
        if what == .display {
            // Turned on as a key press would, if it is off now.
            var activity = IOPMAssertionID(0)
            IOPMAssertionDeclareUserActivity(reason as CFString, kIOPMUserActiveLocal, &activity)
        }
        let type = what == .display ? kIOPMAssertPreventUserIdleDisplaySleep : kIOPMAssertPreventUserIdleSystemSleep
        guard
            IOPMAssertionCreateWithName(type as CFString, IOPMAssertionLevel(kIOPMAssertionLevelOn), reason as CFString, &assertion)
                == kIOReturnSuccess
        else { return nil }
    }

    deinit { IOPMAssertionRelease(assertion) }
}
