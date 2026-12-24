import AppKit
import Testing
import YondaCore
@testable import YondaViewerKit

@MainActor
@Suite struct ApplicationsTests {
    private let finder = URL(filePath: "/System/Library/CoreServices/Finder.app")

    @Test func aLinkHasTheIconOfWhatItLeadsTo() throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-icons-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let link = folder.appending(path: "Finder.app")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: finder)
        let plain = try #require(Applications.icon(of: finder)?.tiffRepresentation)
        #expect(NSWorkspace.shared.icon(forFile: link.path).tiffRepresentation != plain, "the system draws an arrow on it")
        #expect(Applications.icon(of: link)?.tiffRepresentation == plain)
        #expect(Applications.icon(of: nil) == nil)
    }

    @Test func anApplicationIsKnownByItsIdentifierBeforeItsName() throws {
        func window(_ app: String, _ bundle: String?) -> WindowInfo {
            WindowInfo(id: 4, title: "a", app: app, bundle: bundle, width: 64, height: 48, kind: .window)
        }
        let find: (String?) -> URL? = { $0 == "com.apple.finder" ? finder : nil }
        let plain = try #require(Applications.icon(of: finder)?.tiffRepresentation)
        // As the Finder is called on a Mac that speaks Chinese.
        #expect(Applications.icon(for: window("访达", "com.apple.finder"), find: find)?.tiffRepresentation == plain)
        // An older host says no identifier.
        #expect(Applications.icon(for: window("Finder", nil), find: find)?.tiffRepresentation == plain)
        #expect(Applications.icon(for: window("访达", nil), find: find) == nil)
    }
}
