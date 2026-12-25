import AppKit
import SwiftUI
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// What the viewer's window says and does while a page is in front.
@MainActor
@Suite final class OverPageTests {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-over-\(UUID().uuidString)")
    private let session = Session(
        arguments: Arguments(["--host", "studio"]), servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
    private let screen = [WindowInfo(id: 4, title: "a", app: "b", width: 64, height: 48, kind: .window)]

    init() throws { try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }

    isolated deinit {
        session.disconnect()
        try? FileManager.default.removeItem(at: folder)
    }

    private func connect() async throws -> (TestConnection, Listener) {
        let listener = try #require(session.first.beginConnection())
        let connection = TestConnection()
        session.first.finishConnection(.success(connection), for: listener)
        listener.connected(hostname: "studio")
        await flush(listener)
        return (connection, listener)
    }

    /// Never ordered in: nothing of it is seen.
    private func window(pages: ServerPages? = nil, shownHere: UInt16? = nil) -> NSWindow {
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: 0, y: 0, width: 900, height: 560), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let shown = Shown(session: session, here: ServersHere { [] }, pages: pages)
        if let shownHere { shown.show(here: shownHere) }
        window.contentView = NSHostingView(rootView: ViewerView(session: session, shown: shown) { EmptyView() })
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(25)) }
        #expect(done(), sourceLocation: place)
    }

    /// The glass that is in the middle at the top, from the uppermost down. Every piece is a view
    /// of its own, and all else is about as wide as the window.
    private func lines(in window: NSWindow) -> [CGRect] {
        let views = window.contentView?.subviews ?? []
        return views.filter { !$0.isHidden && $0.frame.height > 20 && $0.frame.width < 800 }
            .map { $0.convert($0.bounds, to: nil) }.sorted { $0.maxY > $1.maxY }
    }

    @Test func whatIsSaidOfTheConnectionDoesNotCoverWhatThePageSaved() async throws {
        let server = try await FileServer()
        let downloads = PageDownloads(folder: folder, lingering: .seconds(60), show: { _ in })
        let page = LivePage(downloads: downloads)
        let (_, listener) = try await connect()
        listener.windows(windows: screen)
        listener.opened(window: 4, width: 64, height: 48, codec: "h264")
        listener.locked(isLocked: true)
        await flush(listener)
        let copying = DispatchSemaphore(value: 0)
        defer { copying.signal() }
        session.first.copyFiles = { _, _, files in
            copying.wait()
            return files
        }
        session.first.bring(files: [folder.appending(path: "index.html")])
        session.show(server: 1)
        let window = window(pages: ServerPages { page })
        page.open(server.address.appending(path: "attachment"))
        try await until { page.isFile }
        page.saveFile()
        try await until { downloads.note == .saved("report.csv") }

        try await until { lines(in: window).count == 3 }
        // They slide into their places, and on a busy Mac may stand still on the way there.
        func areApart(_ lines: [CGRect]) -> Bool { zip(lines, lines.dropFirst()).allSatisfy { $0.minY >= $1.maxY } }
        var lines: [CGRect] = [], looks = 0
        while looks < 40, lines.isEmpty || lines != self.lines(in: window) || !areApart(lines) {
            lines = self.lines(in: window)
            looks += 1
            try await Task.sleep(for: .milliseconds(500))
        }
        #expect(lines.count == 3)
        for (upper, lower) in zip(lines, lines.dropFirst()) { #expect(upper.minY >= lower.maxY, "\(lines)") }
        window.close()
    }

    @Test(arguments: [nil, UInt16(5173)]) func aWindowDoesNotComeBackBehindAPageOfThisMac(shownHere: UInt16?) async throws {
        let (_, first) = try await connect()
        first.windows(windows: screen)
        first.opened(window: 4, width: 64, height: 48, codec: "h264")
        first.disconnected(failure: ConnectionFailure(kind: .transport, message: "gone"))
        await flush(first)
        let window = window(shownHere: shownHere)
        // The view has appeared, and so has what follows from that.
        try await Task.sleep(for: .milliseconds(200))
        let (connection, second) = try await connect()
        second.windows(windows: screen)
        await flush(second)
        #expect(connection.recorded.opened == (shownHere == nil ? [4] : []))
        #expect(session.first.opening == (shownHere == nil ? 4 : nil))
        window.close()
    }
}
