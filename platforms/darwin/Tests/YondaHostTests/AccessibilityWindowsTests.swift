import AppKit
import Testing
@testable import YondaHostKit

@Suite struct AccessibilityWindowsTests {
    private typealias Described = AccessibilityWindows.Described
    private let here = CGRect(x: 10, y: 20, width: 800, height: 600)
    private let elsewhere = CGRect(x: 60, y: 20, width: 800, height: 600)

    private func window(_ number: UInt32, _ frame: CGRect, _ title: String? = "a") -> Described {
        .init(number: number, frame: frame, title: title)
    }

    private func window(_ frame: CGRect, _ title: String? = "a") -> Described {
        .init(number: nil, frame: frame, title: title)
    }

    @Test func aNumberDecidesWhateverTheWindowsLookLike() {
        let wanted = window(7, here)
        // Two of the same frame and title, as two new terminals have.
        #expect(AccessibilityWindows.choose(wanted, among: [window(6, here), window(7, here)]) == .at(1))
        // It moved and was renamed between the two looks.
        #expect(AccessibilityWindows.choose(wanted, among: [window(7, elsewhere, "b"), window(6, here)]) == .at(0))
        // The only one there is, and one that looks the same: neither is it.
        #expect(AccessibilityWindows.choose(wanted, among: [window(6, here)]) == .none)
        #expect(AccessibilityWindows.choose(wanted, among: []) == .none)
    }

    @Test func withoutNumbersFrameAndTitleDecideTogether() {
        let wanted = window(7, here)
        #expect(AccessibilityWindows.choose(wanted, among: [window(here, "b"), window(here)]) == .at(1))
        #expect(AccessibilityWindows.choose(wanted, among: [window(elsewhere), window(here)]) == .at(1))
        #expect(AccessibilityWindows.choose(wanted, among: [window(here), window(here)]) == .unsure)
        // One lone wrong window: the one wanted is on another desktop.
        #expect(AccessibilityWindows.choose(wanted, among: [window(elsewhere)]) == .none)
        #expect(AccessibilityWindows.choose(wanted, among: [window(here, "b")]) == .none)
        #expect(AccessibilityWindows.choose(window(7, here, nil), among: [window(here, "")]) == .at(0))
        #expect(AccessibilityWindows.choose(wanted, among: [window(here.offsetBy(dx: 1, dy: -1))]) == .at(0))
        #expect(AccessibilityWindows.choose(wanted, among: [window(here.offsetBy(dx: 2, dy: 0))]) == .none)
        // One known to be another is not it, however much it looks it.
        #expect(AccessibilityWindows.choose(wanted, among: [window(6, here), window(here)]) == .at(1))
    }

    @Test func aTitleThatChangesBetweenTheTwoLooksIsReadAgain() {
        var reads = 0
        func choose(_ known: @escaping (Int) -> [Described]) -> AccessibilityWindows.Choice? {
            reads = 0
            return AccessibilityWindows.choose(reading: {
                reads += 1
                return (window(7, here, "\(reads)"), known(reads))
            })
        }
        #expect(choose { [window(here, $0 < 3 ? "0" : "3")] } == .at(0))
        #expect(reads == 3)
        #expect(choose { _ in [window(here, "0")] } == AccessibilityWindows.Choice.none)
        #expect(reads == 3)
        // Nothing that changes matters where each has a number.
        #expect(choose { _ in [window(6, here, "0")] } == AccessibilityWindows.Choice.none)
        #expect(reads == 1)
        #expect(AccessibilityWindows.choose(reading: { nil }) == nil)
    }

    /// The system's list is asked, and accessibility is not: that needs a permission.
    @MainActor @Test func aWindowThatIsNotOnScreenIsNotTakenForAClosedOne() async throws {
        _ = NSApplication.shared
        let window = NSWindow(contentRect: CGRect(x: -20000, y: -20000, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderBack(nil)
        let number = CGWindowID(window.windowNumber)
        for _ in 0..<200 where !AccessibilityWindows.isOnScreen(number) { try await Task.sleep(for: .milliseconds(10)) }
        #expect(AccessibilityWindows.isOnScreen(number))
        // As with its application, or into the Dock.
        window.orderOut(nil)
        for _ in 0..<200 where AccessibilityWindows.isOnScreen(number) { try await Task.sleep(for: .milliseconds(10)) }
        #expect(!AccessibilityWindows.isOnScreen(number))
        #expect(AccessibilityWindows.listed(number)?.frame.size == window.frame.size)
        #expect(AccessibilityWindows.listed(.max) == nil)
        window.close()
    }
}
