import AppKit
import Testing
import YondaCore
@testable import YondaHostKit

@Suite struct HostClipboardTests {
    @Test func onlyFilesThatWereSentHereArePutOnTheClipboardAsFiles() throws {
        let pasteboard = NSPasteboard.withUniqueName()
        defer { pasteboard.releaseGlobally() }
        let home = FileManager.default.temporaryDirectory.appending(path: "yonda-clipboard-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: home) }
        let drops = home.appending(path: "drops")
        // Its name begins the same.
        let beside = home.appending(path: "drops-of-another")
        for folder in [drops, beside] { try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true) }
        let inside = ["一张 a.png", "b.log"].map { drops.appending(path: $0) }
        let outside = beside.appending(path: "secret")
        for file in inside + [outside] { try Data("x".utf8).write(to: file) }
        let link = drops.appending(path: "link")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: outside)

        func put(_ files: [URL]) -> [String] {
            HostClipboard.put(Clipboard(text: "as text", png: nil, files: files.map(\.path)), on: pasteboard, drops: drops.path)
            let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
            return (urls ?? []).map(\.lastPathComponent)
        }
        #expect(put(inside + [outside, link]) == ["一张 a.png", "b.log"])
        let paths = try #require(pasteboard.pasteboardItems).compactMap { $0.string(forType: .string) }
        #expect(paths.count == 2 && paths.allSatisfy { $0.contains("/drops/") })

        for refused in [outside, link, drops, drops.appending(path: "../drops-of-another/secret"), drops.appending(path: "gone")] {
            #expect(put([refused]).isEmpty)
            #expect(pasteboard.string(forType: .string) == "as text")
        }
    }
}
