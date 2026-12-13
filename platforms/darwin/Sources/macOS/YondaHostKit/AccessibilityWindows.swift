import ApplicationServices
import CoreGraphics

/// Accessibility can confirm an offscreen window, but a missing match does not prove
/// that a window closed. A full-screen Space can hide other desktops from this query.
enum AccessibilityWindows {
    /// Where each of the app's windows is. Empty if this program may not ask, or the app does
    /// not answer promptly.
    static func frames(of process: pid_t) -> [CGRect] {
        let application = AXUIElementCreateApplication(process)
        // An app that is busy must not hold up the list for everything else.
        AXUIElementSetMessagingTimeout(application, 0.3)
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(application, kAXWindowsAttribute as CFString, &value) == .success,
            let windows = value as? [AXUIElement]
        else { return [] }
        return windows.compactMap { window in
            var position = CGPoint.zero, size = CGSize.zero
            var positionValue: CFTypeRef?, sizeValue: CFTypeRef?
            guard AXUIElementCopyAttributeValue(window, kAXPositionAttribute as CFString, &positionValue) == .success,
                AXUIElementCopyAttributeValue(window, kAXSizeAttribute as CFString, &sizeValue) == .success,
                let positionValue, let sizeValue,
                AXValueGetValue(positionValue as! AXValue, .cgPoint, &position),
                AXValueGetValue(sizeValue as! AXValue, .cgSize, &size)
            else { return nil }
            return CGRect(origin: position, size: size)
        }
    }

    /// The window list and accessibility have no identifier in common; a window is the same
    /// one when it is in the same place.
    static func isSame(_ one: CGRect, _ other: CGRect) -> Bool {
        abs(one.minX - other.minX) < 2 && abs(one.minY - other.minY) < 2 && abs(one.width - other.width) < 2
            && abs(one.height - other.height) < 2
    }
}
