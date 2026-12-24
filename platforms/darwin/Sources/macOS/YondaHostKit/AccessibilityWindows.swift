import ApplicationServices
import CoreGraphics

/// Accessibility can confirm an offscreen window, but a missing match does not prove
/// that a window closed. A full-screen Space can hide other desktops from this query.
enum AccessibilityWindows {
    /// A window as the window list or accessibility describes it.
    struct Described: Equatable {
        /// Its number in the window list. Nil where accessibility does not say it.
        var number: CGWindowID?
        var frame: CGRect
        var title: String?
    }

    enum Choice: Equatable {
        case at(Int)
        case none
        /// Several look the same.
        case unsure
    }

    enum Found {
        case window(AXUIElement)
        /// Accessibility does not have it: it is closed, or on another desktop.
        case notReachable
        /// Several look the same, and nothing says which it is.
        case unsure([AXUIElement])
        /// The app says nothing: it is busy or hangs, or this program may not ask.
        case notAnswering
    }

    /// How long an app is waited for when it is asked something, in seconds. The system would
    /// wait for several.
    static let patience: Float = 1

    /// The app's windows. Empty if this program may not ask, or the app does not answer promptly.
    static func known(of process: pid_t) -> [Described] {
        // An app that is busy must not hold up the list for everything else.
        (elements(of: application(process, patience: 0.3), patience: 0.3) ?? []).map(described)
    }

    /// Whether accessibility has the window that the window list has under this number and at
    /// this place.
    static func has(_ window: CGWindowID, at frame: CGRect, among known: [Described]) -> Bool {
        known.contains { $0.number.map { $0 == window } ?? isSame($0.frame, frame) }
    }

    /// The window list and accessibility have no documented identifier in common; without one,
    /// a window is the same when it is in the same place.
    static func isSame(_ one: CGRect, _ other: CGRect) -> Bool {
        abs(one.minX - other.minX) < 2 && abs(one.minY - other.minY) < 2 && abs(one.width - other.width) < 2
            && abs(one.height - other.height) < 2
    }

    /// Which of `known` is the one wanted. One that has a number is that window and no other.
    /// One without is it if frame and title say so, and of no other. That there is only one
    /// means nothing: accessibility leaves out windows on other desktops.
    static func choose(_ wanted: Described, among known: [Described]) -> Choice {
        if let number = wanted.number, let index = known.firstIndex(where: { $0.number == number }) { return .at(index) }
        let alike = known.indices.filter {
            known[$0].number == nil && isSame(known[$0].frame, wanted.frame)
                && (known[$0].title ?? "") == (wanted.title ?? "")
        }
        return alike.count > 1 ? .unsure : alike.first.map(Choice.at) ?? .none
    }

    /// The window with this number, as accessibility knows it.
    static func find(window: CGWindowID, of process: pid_t, patience: Float = patience) -> Found {
        let application = application(process, patience: patience)
        var last: [AXUIElement] = []
        let choice = choose(reading: {
            guard let wanted = listed(window), let elements = elements(of: application, patience: patience) else { return nil }
            last = elements
            return (wanted, elements.map(described))
        })
        switch choice {
        case .at(let index)?: return .window(last[index])
        case .unsure?:
            guard let bounds = listed(window)?.frame else { return .notReachable }
            return .unsure(last.filter { frame($0).map { isSame($0, bounds) } == true })
        case Choice.none?: return .notReachable
        case nil: return listed(window) == nil ? .notReachable : .notAnswering
        }
    }

    /// Reads both sides up to three times until the window is among them: the title of a
    /// terminal can change between the two. Not again where each has a number, since then
    /// nothing that changes matters. Nil if there was nothing to read.
    static func choose(reading: () -> (wanted: Described, known: [Described])?) -> Choice? {
        for attempt in 1... {
            guard let (wanted, known) = reading() else { return nil }
            let choice = choose(wanted, among: known)
            if choice != .none || attempt == 3 || known.allSatisfy({ $0.number != nil }) { return choice }
        }
        return nil
    }

    /// What the window list has under this number, also of a window in the Dock, of a hidden app
    /// or on another desktop. Nil if it is no longer there.
    static func listed(_ window: CGWindowID) -> Described? {
        guard let entry = entry(window), let bounds = entry[kCGWindowBounds],
            let frame = CGRect(dictionaryRepresentation: bounds as! CFDictionary)
        else { return nil }
        return Described(number: window, frame: frame, title: entry[kCGWindowName] as? String)
    }

    static func entry(_ window: CGWindowID) -> [CFString: Any]? {
        // `CGWindowListCopyWindowInfo` with the number of a window leaves out what is not on
        // screen. The array holds the numbers themselves in the place of pointers.
        var numbers = [UnsafeRawPointer(bitPattern: UInt(window))]
        let windows = CFArrayCreate(nil, &numbers, 1, nil)
        return windows.flatMap { CGWindowListCreateDescriptionFromArray($0) as? [[CFString: Any]] }?.first
    }

    static func isOnScreen(_ window: CGWindowID) -> Bool {
        entry(window)?[kCGWindowIsOnscreen] as? Bool == true
    }

    static func application(_ process: pid_t, patience: Float = patience) -> AXUIElement {
        let application = AXUIElementCreateApplication(process)
        AXUIElementSetMessagingTimeout(application, patience)
        return application
    }

    /// The app's windows on the desktops shown, also those in the Dock. Nil if it does not say.
    static func elements(of application: AXUIElement, patience: Float = patience) -> [AXUIElement]? {
        guard let windows = value(application, kAXWindowsAttribute) as? [AXUIElement] else { return nil }
        // What was set for the app does not hold for its windows.
        for window in windows { AXUIElementSetMessagingTimeout(window, patience) }
        return windows
    }

    static func value(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success ? value : nil
    }

    /// Its place and title only where it has no number: asking takes longer.
    private static func described(_ window: AXUIElement) -> Described {
        if let number = number(of: window) { return Described(number: number, frame: .null) }
        return Described(frame: frame(window) ?? .null, title: value(window, kAXTitleAttribute) as? String)
    }

    private static func frame(_ window: AXUIElement) -> CGRect? {
        var position = CGPoint.zero, size = CGSize.zero
        guard let positionValue = value(window, kAXPositionAttribute), let sizeValue = value(window, kAXSizeAttribute),
            AXValueGetValue(positionValue as! AXValue, .cgPoint, &position),
            AXValueGetValue(sizeValue as! AXValue, .cgSize, &size)
        else { return nil }
        return CGRect(origin: position, size: size)
    }

    /// `_AXUIElementGetWindow` is not documented, and is used nowhere but here. It has been in
    /// macOS for many versions and window managers rely on it. It tells two windows apart that
    /// have the same frame and title, which nothing else does. A macOS without it is noticed,
    /// and then frame and title have to do.
    private typealias NumberOf = @convention(c) (AXUIElement, UnsafeMutablePointer<CGWindowID>) -> AXError
    private static let numberOf: NumberOf? = {
        // RTLD_DEFAULT, which Swift does not import.
        let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "_AXUIElementGetWindow")
        return symbol.map { unsafeBitCast($0, to: NumberOf.self) }
    }()

    static func number(of window: AXUIElement) -> CGWindowID? {
        var number: CGWindowID = 0
        guard let numberOf, numberOf(window, &number) == .success, number != 0 else { return nil }
        return number
    }
}
