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
    private var lastConfirmedInFront: ContinuousClock.Instant?
    private let modifierBits = YondaCore.modifierBits()
    private let keyboard = LatinKeyboard()

    init(target: Target) {
        self.target = target
    }

    static var isAllowed: Bool { AXIsProcessTrusted() }

    /// The client is done with this window.
    func finish() { keyboard.restore() }

    func handle(_ event: InputEvent) throws {
        guard Self.isAllowed else {
            throw YondaError.Failed(
                message: "Yonda is not allowed to control this Mac yet. "
                    + "Allow it in System Settings → Privacy & Security → Accessibility.")
        }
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
            guard let list = CGWindowListCopyWindowInfo([.optionIncludingWindow], windowID) as? [[CFString: Any]],
                let bounds = list.first?[kCGWindowBounds]
            else { return nil }
            return CGRect(dictionaryRepresentation: bounds as! CFDictionary)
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

    /// Whether this window is where clicks and keys go: its app is the active one and it is
    /// that app's main window. Asked of the app itself rather than read off the window list,
    /// where small windows that are not really in the way (tooltips, badges other apps keep
    /// on top) come first.
    private func isInFront(process: pid_t) -> Bool {
        let application = AXUIElementCreateApplication(process)
        guard boolean(application, kAXFrontmostAttribute) else { return false }
        if accessibilityWindow == nil { accessibilityWindow = findAccessibilityWindow(of: application) }
        guard let window = accessibilityWindow else { return true }
        return boolean(window, kAXMainAttribute) && !boolean(window, kAXMinimizedAttribute)
    }

    private func boolean(_ element: AXUIElement, _ attribute: String) -> Bool {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success && (value as? Bool) == true
    }

    /// Clicks and keys go to what is in front, so the window has to be: this puts it there if
    /// it is not, and waits until it is, so that the event that follows lands on it. Called
    /// when the window is first shown to a client, and before every press and key.
    func bringToFront() {
        guard Self.isAllowed, case .window(_, let process) = target else { return }
        // Asking costs a round trip to the app; while typing, the last answer is good enough.
        if let confirmed = lastConfirmedInFront, ContinuousClock.now - confirmed < .milliseconds(250) { return }
        if !isInFront(process: process) {
            raise(process: process)
            let deadline = ContinuousClock.now + .milliseconds(500)
            while !isInFront(process: process), ContinuousClock.now < deadline { usleep(15_000) }
        }
        lastConfirmedInFront = .now
    }

    /// Done through accessibility, as a person's assistant would: an app that is not in front
    /// itself is not allowed to simply activate another one.
    private func raise(process: pid_t) {
        let application = AXUIElementCreateApplication(process)
        // Looked up afresh: a window that was moved or renamed may not have been found before.
        accessibilityWindow = findAccessibilityWindow(of: application)
        if let window = accessibilityWindow {
            // A window in the Dock comes back out; one on another desktop takes the host there.
            if boolean(window, kAXMinimizedAttribute) {
                AXUIElementSetAttributeValue(window, kAXMinimizedAttribute as CFString, kCFBooleanFalse)
            }
            AXUIElementPerformAction(window, kAXRaiseAction as CFString)
            AXUIElementSetAttributeValue(window, kAXMainAttribute as CFString, kCFBooleanTrue)
        }
        AXUIElementSetAttributeValue(application, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        NSRunningApplication(processIdentifier: process)?.activate()
    }

    /// This window as accessibility knows it. The window list and the accessibility tree have
    /// no identifier in common, so it is found by its frame, then by its title.
    private func findAccessibilityWindow(of application: AXUIElement) -> AXUIElement? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(application, kAXWindowsAttribute as CFString, &value) == .success,
            let windows = value as? [AXUIElement], !windows.isEmpty
        else { return nil }
        if windows.count == 1 { return windows[0] }

        if let bounds = targetBounds() {
            let match = windows.first { window in
                var position = CGPoint.zero, size = CGSize.zero
                var positionValue: CFTypeRef?, sizeValue: CFTypeRef?
                guard AXUIElementCopyAttributeValue(window, kAXPositionAttribute as CFString, &positionValue) == .success,
                    AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &sizeValue) == .success,
                    let positionValue, let sizeValue,
                    AXValueGetValue(positionValue as! AXValue, .cgPoint, &position),
                    AXValueGetValue(sizeValue as! AXValue, .cgSize, &size)
                else { return false }
                return abs(position.x - bounds.minX) < 2 && abs(position.y - bounds.minY) < 2
                    && abs(size.width - bounds.width) < 2 && abs(size.height - bounds.height) < 2
            }
            if let match { return match }
        }

        guard case .window(let windowID, _) = target else { return nil }
        let list = CGWindowListCopyWindowInfo([.optionIncludingWindow], windowID) as? [[CFString: Any]]
        guard let title = list?.first?[kCGWindowName] as? String, !title.isEmpty else { return nil }
        return windows.first { window in
            var titleValue: CFTypeRef?
            return AXUIElementCopyAttributeValue(window, kAXTitleAttribute as CFString, &titleValue) == .success
                && (titleValue as? String) == title
        }
    }
}
