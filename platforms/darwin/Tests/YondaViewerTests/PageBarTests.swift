import AppKit
import SwiftUI
import Testing
import WebKit
@testable import YondaViewerKit

@MainActor
struct BarPresenceTests {
    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<200 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(20))
        }
        Issue.record("waited four seconds")
    }

    @Test func itIsSeenFirstAndWithdraws() async throws {
        let presence = BarPresence()
        presence.appear()
        #expect(presence.isShown)
        try await until { !presence.isShown }
    }

    @Test func itWithdrawsAtOnceWhenThePageIsUsed() {
        let presence = BarPresence()
        presence.appear()
        presence.withdraw()
        #expect(!presence.isShown)
    }

    @Test func itComesWhileThePointerRestsAtTheEdge() async throws {
        let presence = BarPresence()
        var coming = 0
        presence.comes = { coming += 1 }
        presence.withdraw()
        // On its way out of the window, or to what the page has at its top.
        presence.pointer(is: .near)
        presence.pointer(is: .atEdge)
        presence.pointer(is: .elsewhere)
        try await Task.sleep(for: BarPresence.rest * 2)
        #expect(!presence.isShown)
        presence.pointer(is: .atEdge)
        #expect(!presence.isShown && coming == 2)
        try await until { presence.isShown }

        // It stays while the pointer is with it, and a moment longer.
        presence.pointer(is: .near)
        try await Task.sleep(for: BarPresence.lingering * 2)
        #expect(presence.isShown)
        presence.pointer(is: .elsewhere)
        #expect(presence.isShown)
        try await until { !presence.isShown }
    }

    @Test func itStaysWhereThePointerAlreadyIs() async throws {
        let presence = BarPresence()
        presence.pointer(is: .near)
        presence.appear()
        try await Task.sleep(for: BarPresence.introduction + .milliseconds(300))
        #expect(presence.isShown)
    }
}

@MainActor
struct PageBarTests {
    private final class Eager: NSWindow, NSWindowDelegate {
        var closings = 0
        override var canBecomeKey: Bool { true }
        func windowShouldClose(_ sender: NSWindow) -> Bool {
            closings += 1
            return false
        }
    }

    @Test func thePageHasTheTopOfTheWindowWhileTheBarIsAway() async throws {
        let page = LivePage()
        page.view.web.loadHTMLString(
            "<body style='margin: 0; background: #111'><a style='position: fixed; left: 20px; top: 14px' onclick='document.title = 1'>Name</a>", baseURL: nil)
        var left = 0
        let area = PageArea(page: page, title: "shop", address: nil) {
            Button("Back") { left += 1 }.keyboardShortcut("[")
        } actions: {
        }
        let window = Eager(
            contentRect: CGRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered,
            defer: false)
        window.isReleasedWhenClosed = false
        window.titlebarAppearsTransparent = true
        let host = NSHostingView(rootView: AnyView(area))
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        let own = try [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].map { try #require(window.standardWindowButton($0)) }
        func buttons(in view: NSView) -> [NSButton] { view.subviews.flatMap { ($0 as? NSButton).map { [$0] } ?? buttons(in: $0) } }

        for _ in 0..<50 where !own[0].isHidden { try await Task.sleep(for: .milliseconds(20)) }
        #expect(window.isMovable, "the bar is what a window is moved by")
        #expect(own.map(\.isHidden) == [true, true, true])
        let glass = buttons(in: host)
        #expect(glass.count == 3, "they are on the glass")
        for _ in 0..<200 where window.isMovable { try await Task.sleep(for: .milliseconds(20)) }
        #expect(!window.isMovable, "or the page would not get the clicks at its top")
        try await Task.sleep(for: .milliseconds(100))
        #expect(own.map(\.isHidden) == [true, true, true] && glass.map(\.isHidden) == [false, false, false])
        #expect(page.view.convert(page.view.bounds, to: nil) == CGRect(x: 0, y: 0, width: 800, height: 500))
        let hit = window.contentView?.superview?.hitTest(CGPoint(x: 30, y: 478))
        #expect(hit?.isDescendant(of: page.view) == true)
        await page.look()
        #expect(page.isDarkAbove == true)

        // What the bar does can be done without it.
        func press(_ key: String, _ code: UInt16) throws -> Bool {
            window.performKeyEquivalent(with: try #require(
                NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: key,
                    charactersIgnoringModifiers: key, isARepeat: false, keyCode: code)))
        }
        #expect(try press("[", 33))
        #expect(left == 1)
        #expect(try press("r", 15), "it is loaded again")

        window.delegate = window
        glass[0].performClick(nil)
        #expect(window.closings == 1)

        // In full screen the title bar comes down at the same edge, and has what the glass had.
        func say(_ name: Notification.Name) { NotificationCenter.default.post(name: name, object: window) }
        say(NSWindow.willEnterFullScreenNotification)
        say(NSWindow.didEnterFullScreenNotification)
        try await Task.sleep(for: .milliseconds(100))
        #expect(window.titlebarAccessoryViewControllers.map(\.layoutAttribute) == [.leading, .trailing])
        #expect(window.titlebarAccessoryViewControllers.allSatisfy { $0.view.frame.width > 20 })
        let back = try #require(window.titlebarAccessoryViewControllers.first?.view.subviews.first)
        #expect(back.convert(back.bounds, to: nil).minX > own[2].convert(own[2].bounds, to: nil).maxX, "not over the window's buttons")
        #expect(window.titleVisibility == .visible && own.map(\.isHidden) == [false, false, false])
        #expect(try press("[", 33))
        #expect(left == 2, "once, though it is in two places")
        say(NSWindow.willExitFullScreenNotification)
        say(NSWindow.didExitFullScreenNotification)
        try await Task.sleep(for: .milliseconds(100))
        #expect(window.titlebarAccessoryViewControllers.isEmpty && window.titleVisibility == .hidden)
        #expect(own.map(\.isHidden) == [true, true, true])

        // What comes in its place finds the window as the system made it.
        host.rootView = AnyView(Color.clear)
        host.layoutSubtreeIfNeeded()
        for _ in 0..<50 where own[0].isHidden { try await Task.sleep(for: .milliseconds(20)) }
        #expect(window.isMovable)
        #expect(own.map(\.isHidden) == [false, false, false])
        window.close()
    }

    /// It ends the program to refer to a window weakly while that goes, as it does once closed.
    @Test(arguments: [false, true]) func aWindowCanGoWithThePageInIt(inFullScreen: Bool) async throws {
        weak var gone: NSWindow?
        func show() async throws {
            let window = NSWindow(
                contentRect: CGRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSHostingView(rootView: PageArea(page: LivePage(), title: "shop", address: nil) {} actions: {})
            window.contentView?.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(100))
            if inFullScreen {
                NotificationCenter.default.post(name: NSWindow.willEnterFullScreenNotification, object: window)
                NotificationCenter.default.post(name: NSWindow.didEnterFullScreenNotification, object: window)
                try await Task.sleep(for: .milliseconds(100))
            }
            gone = window
            window.close()
        }
        try await show()
        for _ in 0..<100 where gone != nil { try await Task.sleep(for: .milliseconds(20)) }
        #expect(gone == nil)
    }
}
