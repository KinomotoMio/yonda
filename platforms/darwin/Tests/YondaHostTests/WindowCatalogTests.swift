import Foundation
import Testing
@testable import YondaHostKit

@Suite struct WindowCatalogTests {
    private let bounds = CGRect(x: 10, y: 20, width: 800, height: 600)

    private func window(
        _ id: UInt32, process: pid_t = 10, visible: Bool = true, title: String = "Document"
    ) -> WindowCatalog.Candidate {
        .init(id: .init(process: process, window: id), title: title, app: "Editor", frame: bounds, isOnScreen: visible)
    }

    @Test func enteringFullScreenKeepsKnownWindowsThroughRepeatedRefreshes() {
        var catalog = WindowCatalog()
        let desktop = (1...28).map { window(UInt32($0)) }
        let fullScreen = window(29, process: 20)
        let first = catalog.update(desktop + [fullScreen], canControl: true) { _ in [] }
        let offscreen = (1...28).reversed().map { window(UInt32($0), visible: false) }
        let hidden = window(30, visible: false)
        for _ in 0..<3 {
            let result = catalog.update([fullScreen, hidden] + offscreen, canControl: true) { _ in [] }
            #expect(result.map(\.id) == first.map(\.id))
        }
        let restored = catalog.update(desktop, canControl: true) { _ in [] }
        #expect(restored.map(\.id) == desktop.map(\.id))
    }

    @Test func usesLiveMetadataAndForgetsMissingOrReusedIDs() {
        var catalog = WindowCatalog()
        _ = catalog.update([window(1), window(2)], canControl: true) { _ in [] }
        let changed = window(1, visible: false, title: "Renamed")
        let reused = window(2, process: 99, visible: false)
        let next = catalog.update([changed, reused], canControl: true) { _ in [] }
        #expect(next.map(\.title) == ["Renamed"])
        let closed = catalog.update([], canControl: true) { _ in [] }
        #expect(closed.isEmpty)
        let reusedLater = catalog.update([changed], canControl: true) { _ in [] }
        #expect(reusedLater.isEmpty)
    }

    @Test func aClosedWindowThatItsAppKeepsIsNotListedUntilItIsThereAgain() {
        var catalog = WindowCatalog()
        _ = catalog.update([window(1), window(2), window(3, process: 20)], canControl: true) { _ in [] }
        catalog.forget { $0 == .init(process: 10, window: 1) }
        // The system still has it, in the same place as another window of the app.
        let kept = [window(1, visible: false), window(2, visible: false), window(3, process: 20)]
        let other = AccessibilityWindows.Described(number: 2, frame: bounds, title: nil)
        #expect(catalog.update(kept, canControl: true) { _ in [other] }.map(\.id.window) == [2, 3])
        #expect(catalog.update(kept, canControl: true) { _ in [other] }.map(\.id.window) == [2, 3])
        let again = AccessibilityWindows.Described(number: 1, frame: .null, title: nil)
        #expect(catalog.update(kept, canControl: true) { _ in [other, again] }.map(\.id.window) == [2, 3, 1])
        catalog.forget { $0.window == 1 }
        #expect(catalog.update([window(1)], canControl: true) { _ in [] }.map(\.id.window) == [1])
    }

    @Test func discoveryStillNeedsAccessibilityAndQueriesEachProcessOnce() {
        var catalog = WindowCatalog()
        var queries: [pid_t] = []
        let candidates = [window(1, visible: false), window(2, visible: false), window(3, process: 20)]
        let result = catalog.update(candidates, canControl: true) { process in
            queries.append(process)
            return [.init(number: nil, frame: bounds, title: nil)]
        }
        #expect(queries == [10])
        #expect(result.map(\.id.window) == [3, 1, 2])
        let denied = catalog.update(candidates, canControl: false) { _ in
            Issue.record("Must not query Accessibility without permission")
            return []
        }
        #expect(denied.map(\.id.window) == [3])
        let restored = catalog.update(candidates, canControl: true) { _ in [] }
        #expect(restored.map(\.id.window) == [3])
    }
}
