import AppKit
import ApplicationServices
import CoreGraphics
import YondaCore

/// Acts on one window, or anywhere on one display, as if a person at this Mac did: moves the pointer, clicks, scrolls,
/// types. The events are real ones, so they move the Mac's own pointer and take its focus —
/// right for a machine nobody is sitting at, and the reason this needs the Accessibility
/// permission.
final class InputInjector {
    enum Target {
        case window(CGWindowID, process: pid_t)
        /// The whole display: positions are places on it, and nothing is brought forward.
        case display(CGDirectDisplayID)
    }

    private let target: Target
    private let source = CGEventSource(stateID: .hidSystemState)
    private var buttonsDown: Set<UInt8> = []
    private var accessibilityWindow: AXUIElement?
    private let front: FrontWindow
    private let modifierBits = YondaCore.modifierBits()
    private let keyboard = LatinKeyboard()

    /// Everything that acts on this Mac shares one `front`, and does so on one queue.
    init(target: Target, front: FrontWindow) {
        self.target = target
        self.front = front
    }

    /// How long an app is waited for, in seconds: one that hangs must not hold up keys for the
    /// windows of others.
    private static let patience: Float = 0.3

    static var isAllowed: Bool { AXIsProcessTrusted() }
    static let notAllowed = YondaError.Refused(
        message: "Yonda is not allowed to control this Mac yet. "
            + "Allow it in System Settings → Privacy & Security → Accessibility.", code: "noControl")

    /// The client is done with this window.
    func finish() { keyboard.restore() }

    func handle(_ event: InputEvent) throws {
        guard Self.isAllowed else { throw Self.notAllowed }
        switch event {
        case .pointerMove(let x, let y):
            let held = [UInt8(0), 1, 2].first(where: buttonsDown.contains)
            let type: CGEventType =
                switch held {
                case 0: .leftMouseDragged
                case 1: .rightMouseDragged
                case 2: .otherMouseDragged
                default: .mouseMoved
                }
            try postMouse(type, x: x, y: y, button: held ?? 0)
        case .pointerDown(let x, let y, let button, let clicks):
            bringToFront()
            buttonsDown.insert(button)
            let type: CGEventType = button == 0 ? .leftMouseDown : button == 1 ? .rightMouseDown : .otherMouseDown
            try postMouse(type, x: x, y: y, button: button, clicks: clicks)
        case .pointerUp(let x, let y, let button):
            buttonsDown.remove(button)
            let type: CGEventType = button == 0 ? .leftMouseUp : button == 1 ? .rightMouseUp : .otherMouseUp
            // A button must come up also where the window it went down in is gone: then it does
            // where the pointer is.
            if targetBounds() == nil, let pointer = CGEvent(source: nil)?.location {
                postMouse(type, at: pointer, button: button)
            } else {
                try postMouse(type, x: x, y: y, button: button)
            }
        case .scroll(let x, let y, let dx, let dy):
            if let raising { front.bringForScrolling(raising) }
            // Scrolling goes to whatever is under the pointer, so put the pointer there first.
            try postMouse(.mouseMoved, x: x, y: y, button: 0)
            let scroll = CGEvent(
                scrollWheelEvent2Source: source, units: .pixel, wheelCount: 2, wheel1: Int32(dy.rounded()),
                wheel2: Int32(dx.rounded()), wheel3: 0)
            scroll?.post(tap: .cghidEventTap)
        case .key(let usage, let down, let modifiers):
            guard let keyCode = macKeyForUsage(usage: usage) else { return }
            if down { bringToFront() }
            let key = CGEvent(keyboardEventSource: source, virtualKey: keyCode, keyDown: down)
            key?.flags = flags(for: modifiers)
            key?.post(tap: .cghidEventTap)
        case .clipboard(let clipboard):
            HostClipboard.put(clipboard)
        case .text(let text):
            bringToFront()
            keyboard.use()
            // The system accepts a limited amount of text per event.
            let units = Array(text.utf16)
            for start in stride(from: 0, to: units.count, by: 20) {
                let chunk = Array(units[start..<min(start + 20, units.count)])
                for down in [true, false] {
                    let key = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                    key?.flags = []
                    key?.keyboardSetUnicodeString(stringLength: chunk.count, unicodeString: chunk)
                    key?.post(tap: .cghidEventTap)
                }
            }
        }
    }

    /// Where the window or display is right now, in the coordinates events use (origin at the
    /// top left of the main display).
    private func targetBounds() -> CGRect? {
        switch target {
        case .window(let windowID, _):
            // Where one was that is in the Dock or on another desktop, there is another now.
            return AccessibilityWindows.isOnScreen(windowID) ? AccessibilityWindows.listed(windowID)?.frame : nil
        case .display(let displayID):
            let bounds = CGDisplayBounds(displayID)
            return bounds.isEmpty ? nil : bounds
        }
    }

    private func postMouse(_ type: CGEventType, x: Double, y: Double, button: UInt8, clicks: UInt8 = 1) throws {
        guard let bounds = targetBounds() else { throw YondaError.Failed(message: "it is no longer there to act on") }
        let point = CGPoint(
            x: bounds.minX + min(max(x, 0), 1) * bounds.width, y: bounds.minY + min(max(y, 0), 1) * bounds.height)
        postMouse(type, at: point, button: button, clicks: clicks)
    }

    private func postMouse(_ type: CGEventType, at point: CGPoint, button: UInt8, clicks: UInt8 = 1) {
        let mouseButton: CGMouseButton = button == 0 ? .left : button == 1 ? .right : .center
        let event = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: mouseButton)
        event?.setIntegerValueField(.mouseEventClickState, value: Int64(max(clicks, 1)))
        event?.post(tap: .cghidEventTap)
    }

    private func flags(for modifiers: UInt8) -> CGEventFlags {
        var flags: CGEventFlags = []
        if modifiers & modifierBits.shift != 0 { flags.insert(.maskShift) }
        if modifiers & modifierBits.control != 0 { flags.insert(.maskControl) }
        if modifiers & modifierBits.alt != 0 { flags.insert(.maskAlternate) }
        if modifiers & modifierBits.meta != 0 { flags.insert(.maskCommand) }
        if modifiers & modifierBits.capsLock != 0 { flags.insert(.maskAlphaShift) }
        if modifiers & modifierBits.function != 0 { flags.insert(.maskSecondaryFn) }
        return flags
    }

    /// Clicks and keys go to what is in front, so the window has to be. Called when the window
    /// is first shown to a client, and before every press and key.
    func bringToFront() {
        if Self.isAllowed, let raising { front.bring(raising) }
    }

    /// Nil for a display.
    private var raising: Raising? {
        guard case .window(let window, let process) = target else { return nil }
        return Raising(window: window, process: process, injector: self)
    }

    private struct Raising: Raisable {
        let window: CGWindowID
        let process: pid_t
        let injector: InputInjector

        func isInFront() -> Bool? { injector.isInFront(process: process) }
        func raise() { injector.raise(process: process) }
    }

    /// Whether this window is where clicks and keys go: its app is the active one and it is
    /// that app's main window. Asked of the app itself rather than read off the window list,
    /// where small windows that are not really in the way (tooltips, badges other apps keep
    /// on top) come first. Nil if the app does not say.
    private func isInFront(process: pid_t) -> Bool? {
        let application = AccessibilityWindows.application(process, patience: Self.patience)
        guard let isActive = boolean(application, kAXFrontmostAttribute) else { return nil }
        guard isActive else { return false }
        if accessibilityWindow == nil { accessibilityWindow = findAccessibilityWindow() }
        guard let window = accessibilityWindow else { return true }
        guard let isMain = boolean(window, kAXMainAttribute), let isInTheDock = boolean(window, kAXMinimizedAttribute)
        else { return nil }
        return isMain && !isInTheDock
    }

    /// False where the element has no such attribute, or is gone. Nil if its app does not say.
    private func boolean(_ element: AXUIElement, _ attribute: String) -> Bool? {
        var value: CFTypeRef?
        switch AXUIElementCopyAttributeValue(element, attribute as CFString, &value) {
        case .success: return (value as? Bool) == true
        case .cannotComplete: return nil
        default: return false
        }
    }

    /// Done through accessibility, as a person's assistant would: an app that is not in front
    /// itself is not allowed to simply activate another one.
    private func raise(process: pid_t) {
        // Looked up afresh: a window that was moved or renamed may not have been found before.
        accessibilityWindow = findAccessibilityWindow()
        if let window = accessibilityWindow {
            // A window in the Dock comes back out; one on another desktop takes the host there.
            if boolean(window, kAXMinimizedAttribute) == true {
                AXUIElementSetAttributeValue(window, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
            }
            AXUIElementPerformAction(window, kAXRaiseAction as CFString)
            AXUIElementSetAttributeValue(window, kAXMainAttribute as CFString, kCFBooleanTrue)
        }
        let application = AccessibilityWindows.application(process, patience: Self.patience)
        AXUIElementSetAttributeValue(application, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        NSRunningApplication(processIdentifier: process)?.activate()
    }

    /// This window as accessibility knows it. Of several that look the same the first will do:
    /// raising the wrong one does no harm.
    private func findAccessibilityWindow() -> AXUIElement? {
        guard case .window(let window, let process) = target else { return nil }
        switch AccessibilityWindows.find(window: window, of: process, patience: Self.patience) {
        case .window(let found): return found
        case .unsure(let alike): return alike.first
        case .notReachable, .notAnswering: return nil
        }
    }
}
