import AppKit
import SwiftUI
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Which page is shown where, and what becomes of it.
@MainActor
@Suite final class ShownTests {
    private let session = Session(
        arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
    private lazy var shown = Shown(session: session, here: ServersHere { [] })

    isolated deinit { session.disconnect() }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        #expect(done(), sourceLocation: place)
    }

    /// Never ordered in: nothing of it is seen.
    private func window(_ view: some View) -> NSWindow {
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: -20000, y: -20000, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: AnyView(view))
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    private func close(_ window: NSWindow) {
        (window.contentView as? NSHostingView<AnyView>)?.rootView = AnyView(EmptyView())
        window.close()
    }

    private var main: some View { ViewerView(session: session, shown: shown) { EmptyView() } }

    @Test func aPageOfThisMacIsStillThereWhenTheWindowIsOpenedAgain() async throws {
        shown.show(here: 5173)
        let page = shown.pagesHere.page(at: 5173)
        let first = window(main)
        try await until { page.view.window === first }
        close(first)
        try await until { page.view.window == nil }
        #expect(shown.pageHere == 5173)
        let second = window(main)
        try await until { page.view.window === second }
        close(second)
    }

    /// With the window closed nothing sees that, and it would open with what was left in it.
    @Test func whatWasFollowedWhileTheWindowWasClosedComesFirst() async throws {
        let listener = try #require(session.beginConnection())
        session.finishConnection(.success(TestConnection()), for: listener)
        listener.connected(hostname: "studio")
        await flush(listener)
        shown.show(here: 5173)
        session.seek(.init(name: "Editor"))
        #expect(shown.pageHere == nil)

        shown.show(here: 5173)
        let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let calls = Calls(desk: CallDesk.open(directory: folder.path))
        calls.showHome()
        let window = window(ViewerView(session: session, calls: calls, shown: shown) { EmptyView() })
        try await until { shown.pageHere == nil }
        close(window)
    }
}
