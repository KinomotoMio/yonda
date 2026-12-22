import Carbon.HIToolbox

/// Keeps this Mac's own input method out of the way of text that was composed on the
/// client. It would take the letters among it for the beginning of a word of its own.
final class LatinKeyboard {
    private var before: TISInputSource?

    /// Switches to a keyboard that types letters as letters, if this is not one.
    func use() {
        onMain {
            guard let current = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
                let latin = TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue(),
                !CFEqual(current, latin), TISSelectInputSource(latin) == noErr
            else { return }
            before = before ?? current
        }
    }

    /// Back to what the person at this Mac had chosen.
    func restore() {
        onMain {
            if let before { TISSelectInputSource(before) }
            before = nil
        }
    }

    /// The input sources may only be asked for there.
    private func onMain(_ work: () -> Void) {
        if Thread.isMainThread { work() } else { DispatchQueue.main.sync(execute: work) }
    }
}
