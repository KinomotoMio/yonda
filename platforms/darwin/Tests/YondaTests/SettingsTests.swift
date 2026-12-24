import AppKit
import SwiftUI
import Testing
import YondaCore
@testable import Yonda
import YondaHostKit
import YondaHostUI
@testable import YondaViewerKit

@MainActor
@Suite struct SettingsTests {
    private func all<View: NSView>(_ kind: View.Type, in view: NSView) -> [View] {
        (view as? View).map { [$0] } ?? view.subviews.flatMap { all(kind, in: $0) }
    }

    /// Beyond every screen.
    private func window(_ content: some View) -> NSWindow {
        let window = NSWindow(contentRect: CGRect(x: -20000, y: -20000, width: 560, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: content)
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    @Test func whatIsSaidOfSharingLeadsToSharing() throws {
        let place = SettingsPlace()
        #expect(place.part == .viewing, "whoever opens the settings by the menu bar")
        let sharing = HostService(source: .testPattern)
        let window = window(SharingButton(sharing: sharing) { place.part = .sharing }.keyboardShortcut("s"))
        defer { window.close() }
        // Pressed by a key, since a click finds nothing in a window that is not on a screen.
        let key = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "s", charactersIgnoringModifiers: "s", isARepeat: false, keyCode: 1))
        #expect(window.performKeyEquivalent(with: key))
        #expect(place.part == .sharing)
    }

    @Test func thePartThatIsMeantIsShown() async throws {
        let place = SettingsPlace(), calls = Calls(desk: CallDesk.open(directory: NSTemporaryDirectory() + "yonda-settings-none"))
        let window = window(SettingsTabs(place: place, calls: calls, sharing: HostService(source: .testPattern)))
        defer { window.close() }
        // The bar is drawn by the settings window only. What is under it has three switches for
        // viewing, and two for sharing.
        func switches() -> Int { all(NSSwitch.self, in: window.contentView!).count }
        func until(_ count: Int) async throws { for _ in 0..<200 where switches() != count { try await Task.sleep(for: .milliseconds(10)) } }
        try await until(3)
        #expect(switches() == 3)
        place.part = .sharing
        try await until(2)
        #expect(switches() == 2)
    }
}
