import AppKit
import ApplicationServices
import Darwin
import YondaCore

/// Closing a window of this Mac and quitting its application, each as a person would: with the
/// window's own button and the application's own menu, so that it can ask before anything is lost.
/// Nothing is forced, and nothing is brought forward.
enum WindowDeeds {
    enum Deed: String {
        case close, quit
    }

    // MARK: What is offered

    struct Owner: Equatable {
        /// One with a menu bar and a place in the Dock.
        var isRegular = true
        var isFinder = false
        var isYonda = false
        /// Such as a VPN or a filter: the way to this Mac may lead through it.
        var hasSystemExtension = false

        init(isRegular: Bool = true, isFinder: Bool = false, isYonda: Bool = false, hasSystemExtension: Bool = false) {
            self.isRegular = isRegular
            self.isFinder = isFinder
            self.isYonda = isYonda
            self.hasSystemExtension = hasSystemExtension
        }

        init(process: pid_t, bundle: String?) {
            let application = NSRunningApplication(processIdentifier: process)
            isRegular = application?.activationPolicy == .regular
            isFinder = bundle == "com.apple.finder"
            isYonda = ScreenSound.isYonda(process: process, bundle: bundle ?? "")
            let extensions = application?.bundleURL?.appending(path: "Contents/Library/SystemExtensions")
            let inside = extensions.flatMap { try? FileManager.default.contentsOfDirectory(atPath: $0.path) }
            hasSystemExtension = inside?.isEmpty == false
        }
    }

    /// What may be done to a window of `owner`. Asked when it is listed and again before it is
    /// done, since a client may ask for anything.
    static func offered(to owner: Owner, canControl: Bool) -> [Deed] {
        guard canControl else { return [] }
        let mayQuit = owner.isRegular && !owner.isFinder && !owner.isYonda && !owner.hasSystemExtension
        return mayQuit ? [.close, .quit] : [.close]
    }

    /// Why nothing could be pressed. A viewer knows these sentences and says them in the
    /// language of the person, so one that is changed there is changed here too.
    enum Obstacle: String, CaseIterable {
        case looksTheSame = "Two windows look the same."
        case noAnswer = "The application does not answer."
        case noCloseButton = "The window has no close button."
        case noMenu = "The application does not show its menu."
        case noQuit = "The application has no Quit in its menu."

        var error: YondaError { .Failed(message: rawValue) }
    }

    // MARK: What came of it

    /// How things stand after the button or the menu item was pressed.
    struct Seen: Equatable {
        var hasQuit = false
        /// The window is among those of its application, as accessibility has them.
        var isListed = true
        /// Accessibility says that there is no such window any more.
        var isInvalid = false
        /// It has a sheet.
        var hasSheet = false
        /// There is a question, in a sheet or a window of its own, that was not there before.
        var asksAnew = false
    }

    /// Nil while it cannot be told yet. That a window is not listed does not prove that it
    /// closed: when the host changes desktop it is not listed either.
    static func closing(_ seen: Seen) -> ActCame? {
        if seen.hasQuit || (!seen.isListed && seen.isInvalid) { return .done }
        return seen.hasSheet || seen.asksAnew ? .asks : nil
    }

    static func quitting(_ seen: Seen) -> ActCame? {
        if seen.hasQuit { return .done }
        return seen.asksAnew ? .asks : nil
    }

    /// The key shown beside a menu item.
    struct Shortcut: Equatable {
        var character: String?
        /// As accessibility counts them: 0 is Command alone.
        var modifiers: Int?
    }

    /// Which item of the application's own menu quits it: the one with Command and Q, whatever
    /// it is called. That menu is the second. The first is the Apple menu, in which Lock Screen
    /// and Log Out have a Q as well, and it is never looked into.
    static func quitItem<Menu>(in bar: [Menu], shortcuts: (Menu) -> [Shortcut]) -> Int? {
        guard bar.count > 1 else { return nil }
        return shortcuts(bar[1]).firstIndex(of: Shortcut(character: "Q", modifiers: 0))
    }

    // MARK: Doing it

    /// Presses the window's close button. In a window with tabs that closes the one tab, and the
    /// next takes its place as another window: that is all that was asked for.
    static func close(_ window: CGWindowID, of process: pid_t) throws -> ActCame {
        let element: AXUIElement
        switch AccessibilityWindows.find(window: window, of: process) {
        case .window(let found): element = found
        case .notReachable: return AccessibilityWindows.entry(window) == nil ? .gone : .elsewhere
        case .unsure: throw Obstacle.looksTheSame.error
        case .notAnswering: throw Obstacle.noAnswer.error
        }
        guard let button = AccessibilityWindows.value(element, kAXCloseButtonAttribute) else {
            throw Obstacle.noCloseButton.error
        }
        return press(button as! AXUIElement, within: .seconds(2), of: process, window: element, came: closing)
    }

    /// Presses Quit in the application's menu. Asking it to terminate would need a permission of
    /// its own for each application, and forcing it could lose work.
    static func quit(_ process: pid_t) throws -> ActCame {
        let application = AccessibilityWindows.application(process)
        guard let bar = AccessibilityWindows.value(application, kAXMenuBarAttribute) else {
            throw Obstacle.noMenu.error
        }
        var items: [AXUIElement] = []
        let quits = quitItem(in: children(bar as! AXUIElement)) { menu in
            items = children(menu).flatMap(children)
            return items.map {
                Shortcut(
                    character: AccessibilityWindows.value($0, kAXMenuItemCmdCharAttribute) as? String,
                    modifiers: AccessibilityWindows.value($0, kAXMenuItemCmdModifiersAttribute) as? Int)
            }
        }
        guard let quits else { throw Obstacle.noQuit.error }
        return press(items[quits], within: .seconds(5), of: process, window: nil, came: quitting)
    }

    private static func press(
        _ element: AXUIElement, within limit: Duration, of process: pid_t, window: AXUIElement?,
        came: (Seen) -> ActCame?
    ) -> ActCame {
        AXUIElementSetMessagingTimeout(element, AccessibilityWindows.patience)
        let application = AccessibilityWindows.application(process)
        let before = questions(in: AccessibilityWindows.elements(of: application) ?? [])
        let started = startTime(of: process)
        // What this returns means nothing: a window that refuses says it went well, and one that
        // asks something in a window of its own does not answer in time.
        AXUIElementPerformAction(element, kAXPressAction as CFString)
        let deadline = ContinuousClock.now + limit
        while true {
            var seen = Seen(hasQuit: started == nil || startTime(of: process) != started)
            if !seen.hasQuit, let windows = AccessibilityWindows.elements(of: application) {
                seen.asksAnew = !questions(in: windows).allSatisfy(before.contains)
                if let window {
                    seen.isListed = windows.contains(window)
                    seen.isInvalid = isInvalid(window)
                    seen.hasSheet = !sheets(of: window).isEmpty
                }
            }
            if let came = came(seen) { return came }
            if ContinuousClock.now >= deadline { return .stays }
            usleep(100_000)
        }
    }

    private static func children(_ element: AXUIElement) -> [AXUIElement] {
        let children = AccessibilityWindows.value(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
        for child in children { AXUIElementSetMessagingTimeout(child, AccessibilityWindows.patience) }
        return children
    }

    private static func sheets(of window: AXUIElement) -> [AXUIElement] {
        children(window).filter { AccessibilityWindows.value($0, kAXRoleAttribute) as? String == kAXSheetRole }
    }

    private static func questions(in windows: [AXUIElement]) -> [AXUIElement] {
        windows.flatMap { window in
            let isModal = AccessibilityWindows.value(window, kAXModalAttribute) as? Bool == true
            return sheets(of: window) + (isModal ? [window] : [])
        }
    }

    private static func isInvalid(_ element: AXUIElement) -> Bool {
        var role: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role) == .invalidUIElement
    }

    /// Nil if there is no such process. A number may be given to another one afterwards.
    private static func startTime(of process: pid_t) -> UInt64? {
        var information = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(process, PROC_PIDTBSDINFO, 0, &information, size) == size else { return nil }
        return information.pbi_start_tvsec * 1_000_000 + information.pbi_start_tvusec
    }
}
