import AppKit
import Network
import Synchronization
import Testing
import WebKit
@testable import YondaViewerKit

/// Serves a page with files to take from it, on this Mac only.
final class FileServer: Sendable {
    static let page = """
        <!doctype html><meta charset="utf-8"><title>shop</title><body>
        <a id="blob" download="report.csv">Export</a>
        <a id="attachment" href="/attachment">Download</a>
        <a id="path" href="/path">Download</a>
        <a id="unknown" href="/unknown">Download</a>
        <a id="slow" href="/slow">Download</a>
        <a id="broken" href="/broken">Download</a>
        <a id="elsewhere" href="https://example.com/a">Elsewhere</a>
        <script>
        window.alive = 1
        blob.href = URL.createObjectURL(new Blob(["a,b\\n1,2\\n"], { type: "text/csv" }))
        </script>
        """
    private let listener: NWListener
    private let waiting = Mutex<[NWConnection]>([])
    var address: URL { URL(string: "http://127.0.0.1:\(listener.port!.rawValue)/")! }

    init() async throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in
            connection.start(queue: .global())
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { data, _, _, _ in
                let request = data.map { String(decoding: $0, as: UTF8.self) } ?? ""
                self?.answer(String(request.split(separator: " ").dropFirst().first ?? "/"), on: connection)
            }
        }
        let ready = Mutex(false)
        listener.stateUpdateHandler = { state in if state == .ready { ready.withLock { $0 = true } } }
        listener.start(queue: .global())
        for _ in 0..<200 where !ready.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(10)) }
        try #require(ready.withLock { $0 })
    }

    deinit { listener.cancel() }

    private func answer(_ path: String, on connection: NWConnection) {
        func send(_ headers: String, _ body: String, length: Int? = nil, ends: Bool = true) {
            let head = "HTTP/1.1 200 OK\r\nContent-Length: \(length ?? body.utf8.count)\r\nConnection: close\r\n\(headers)\r\n\r\n"
            connection.send(content: Data((head + body).utf8), completion: .contentProcessed { _ in if ends { connection.cancel() } })
        }
        switch path {
        case "/": send("Content-Type: text/html", Self.page)
        case "/attachment": send("Content-Type: text/csv\r\nContent-Disposition: Attachment; filename=\"report.csv\"", "a,b\n")
        case "/path": send("Content-Type: text/csv\r\nContent-Disposition: attachment; filename=\"../../evil.csv\"", "a,b\n")
        case "/unknown": send("Content-Type: application/x-yonda", "a,b\n")
        case "/slow":
            send("Content-Type: text/csv\r\nContent-Disposition: attachment; filename=slow.csv", "a,b\n", length: 8, ends: false)
            waiting.withLock { $0.append(connection) }
        case "/broken": send("Content-Type: text/csv\r\nContent-Disposition: attachment; filename=broken.csv", "a,b\n", length: 4000)
        default: send("Content-Type: text/plain", "nothing")
        }
    }

    /// The rest of what is slow.
    func goOn() {
        for connection in waiting.withLock({ $0 }) {
            connection.send(content: Data("1,2\n".utf8), completion: .contentProcessed { _ in connection.cancel() })
        }
    }
}

@MainActor
@Suite final class PageDownloadTests {
    /// Never put on the screen: it only says that it is there.
    final class Window: NSWindow {
        var isThere = true
        override var isVisible: Bool { isThere }
        /// The person is in it, if a test says so.
        var isInUse: Bool?
        override var isKeyWindow: Bool { isInUse ?? super.isKeyWindow }
    }

    private final class Outside { var opened: [URL] = [] }

    private let folder: URL
    private let outside = Outside()
    private let server: FileServer

    init() async throws {
        folder = FileManager.default.temporaryDirectory.appending(path: "yonda-downloads-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        server = try await FileServer()
    }

    deinit { try? FileManager.default.removeItem(at: folder) }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () async -> Bool) async throws {
        for _ in 0..<400 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        Issue.record("waited ten seconds", sourceLocation: place)
    }

    private func downloads(lingering: Duration = .seconds(60)) -> PageDownloads {
        PageDownloads(folder: folder, lingering: lingering, show: { _ in })
    }

    private func open(_ downloads: PageDownloads) async throws -> (LivePage, Window) {
        let page = LivePage(downloads: downloads, openOutside: { [outside] in outside.opened.append($0) })
        let window = Window(contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = page.view
        page.open(server.address)
        try await until { page.arrivals == 1 }
        return (page, window)
    }

    private func press(_ id: String, in page: LivePage) async throws {
        _ = try await page.view.web.evaluateJavaScript("document.getElementById('\(id)').click(); 0")
    }

    private func isAsItWas(_ page: LivePage) async -> Bool {
        let alive = try? await page.view.web.evaluateJavaScript("window.alive + document.title") as? String
        return alive == "1shop" && page.problem == nil && page.view.web.url == server.address
    }

    private var files: [String] { ((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []).sorted() }

    @Test(arguments: [("blob", "report.csv"), ("attachment", "report.csv"), ("unknown", "unknown")])
    func whatAPageGivesIsSavedAndThePageStays(id: String, name: String) async throws {
        let downloads = downloads()
        let (page, window) = try await open(downloads)
        try await press(id, in: page)
        try await until { downloads.note != nil }
        // Without an extension WebKit may add the one it knows for the kind.
        guard case .saved(let saved) = downloads.note else { return #expect(Bool(false), "\(String(describing: downloads.note))") }
        #expect(saved.hasPrefix(name) && files == [saved])
        #expect(await isAsItWas(page))
        // A second one does not take the place of the first.
        try await press(id, in: page)
        try await until { downloads.count == 2 }
        #expect(files.count == 2 && (id == "unknown" || files == ["report 2.csv", "report.csv"]))
        #expect(await isAsItWas(page))
        let marked = try folder.appending(path: files[0]).resourceValues(forKeys: [.quarantinePropertiesKey])
        #expect(marked.quarantineProperties != nil, "macOS is to know that it came from a page")
        window.close()
    }

    @Test func theNameIsNotAWayOutOfTheFolder() async throws {
        let downloads = downloads()
        let (page, window) = try await open(downloads)
        try await press("path", in: page)
        try await until { downloads.note != nil }
        #expect(files.count == 1 && files[0].hasSuffix("evil.csv"))
        window.close()
        func free(_ name: String, taken: Set<String> = []) -> String {
            let file = PageDownloads.free(name, in: folder.appending(path: "none"), taken: taken)
            #expect(file.deletingLastPathComponent().lastPathComponent == "none")
            return file.lastPathComponent
        }
        #expect(free("../../a.csv") == "a.csv")
        #expect(free("..") == "Download" && free("") == "Download" && free("/") == "Download")
        #expect(free("Makefile", taken: [PageDownloads.folded(folder.appending(path: "none/Makefile"))]) == "Makefile 2")
        #expect(free("a.tar.gz", taken: [PageDownloads.folded(folder.appending(path: "none/a.tar.gz"))]) == "a.tar 2.gz")
    }

    /// The disk takes them for one name, and before the first file is there only we know of it.
    @Test func namesThatDifferOnlyInCaseAreFilesOfTheirOwn() async throws {
        for _ in 0..<4 {
            let downloads = downloads()
            let (page, window) = try await open(downloads)
            // Of several at the same moment WebKit of macOS 26 takes the last.
            let between = if #available(macOS 27, *) { 0 } else { 100 }
            _ = try await page.view.web.evaluateJavaScript(
                """
                const names = ["Q.csv", "q.csv", "Straße.csv", "STRASSE.csv"]
                const save = name => {
                    const link = document.createElement("a")
                    link.download = name
                    link.href = URL.createObjectURL(new Blob([name]))
                    document.body.append(link)
                    link.click()
                }
                names.forEach((name, index) => \(between) ? setTimeout(save, \(between) * index, name) : save(name))
                0
                """)
            try await until { downloads.count == 4 && files.count == 4 }
            let held = try files.map { try String(contentsOf: folder.appending(path: $0), encoding: .utf8) }
            #expect(Set(held) == ["Q.csv", "q.csv", "Straße.csv", "STRASSE.csv"], "\(files)")
            for file in files { try FileManager.default.removeItem(at: folder.appending(path: file)) }
            window.close()
        }
    }

    @Test(arguments: ["a", "报", "😀"])
    func aNameTooLongForTheDiskIsShortened(letter: String) async throws {
        let downloads = downloads()
        let (page, window) = try await open(downloads)
        for count in 1...2 {
            _ = try await page.view.web.evaluateJavaScript("blob.download = '\(letter)'.repeat(400) + '.csv'; blob.click(); 0")
            try await until { downloads.count == count && files.count == count }
        }
        #expect(files.allSatisfy { $0.utf16.count > 250 && $0.hasSuffix(".csv") } && files.contains { $0.hasSuffix("\(letter) 2.csv") }, "\(files)")
        // What comes after a dot in the middle of a sentence is no kind of file.
        let sentence = PageDownloads.free("It is so. " + String(repeating: letter, count: 400), in: folder).lastPathComponent
        #expect(sentence.hasPrefix("It is so. \(letter)") && sentence.utf16.count <= 255)
        window.close()
    }

    @Test func aPageOutOfSightSavesNothing() async throws {
        let downloads = downloads()
        let (page, window) = try await open(downloads)
        window.isThere = false
        for id in ["blob", "attachment", "unknown"] { try await press(id, in: page); try await Task.sleep(for: .milliseconds(200)) }
        window.isThere = true
        // Nor does one that lies behind another version of it.
        let pile = NSView(frame: page.view.frame)
        window.contentView = pile
        pile.addSubview(page.view)
        #expect(page.view.isInFront)
        pile.addSubview(PointableWebView())
        #expect(!page.view.isInFront)
        for id in ["blob", "attachment"] { try await press(id, in: page); try await Task.sleep(for: .milliseconds(200)) }
        #expect(files.isEmpty && downloads.note == nil)
        #expect(await isAsItWas(page))
        window.close()
    }

    /// An agent may give the address of a file. Nobody has pressed anything then.
    @Test(arguments: ["attachment", "unknown"])
    func anAddressThatIsAFileIsSaidToBeOneAndSavedWhenWanted(path: String) async throws {
        let downloads = downloads()
        let (page, window) = try await open(downloads)
        let file = server.address.appending(path: path)
        // Over the page of an earlier call, which is not what this one is about.
        page.open(file)
        try await until { page.isFile }
        try await Task.sleep(for: .milliseconds(200))
        #expect(files.isEmpty && downloads.note == nil && page.problem == nil)
        #expect(await page.picture() == nil)
        #expect(await page.seen() == nil)
        page.show(file)
        page.reload()
        #expect(!page.isFile)
        try await until { page.isFile }
        #expect(files.isEmpty)

        page.saveFile()
        try await until { downloads.count == 1 && files.count == 1 }
        #expect(page.isFile && page.problem == nil)
        // Wanted once is not wanted whenever it is looked at.
        page.reload()
        try await until { page.isFile }
        try await Task.sleep(for: .milliseconds(200))
        #expect(files.count == 1)

        page.open(server.address)
        #expect(!page.isFile)
        try await until { page.arrivals == 2 }
        #expect(await isAsItWas(page))
        #expect(await page.seen() != nil)
        window.close()
    }

    @Test func aFileBehindAnotherVersionWaitsToBeWanted() async throws {
        let downloads = downloads()
        let page = LivePage(downloads: downloads)
        page.open(server.address.appending(path: "attachment"))
        // The view lets go of the address a moment later.
        try await until { page.isFile && page.view.web.url == nil }
        #expect(files.isEmpty)
        page.saveFile()
        try await until { files == ["report.csv"] && downloads.note == .saved("report.csv") }
    }

    /// The page it was opened over is still in the view, and is not the one to try again.
    @Test func whatDidNotOpenIsWhatIsTriedAgain() async throws {
        let (page, window) = try await open(downloads())
        let nowhere = Nowhere.address
        page.open(nowhere)
        try await until { page.problem != nil }
        page.reload()
        #expect(page.problem == nil)
        try await until { page.problem != nil }
        #expect(page.arrivals == 1)
        window.close()
    }

    @Test func aLinkToAnotherSiteStillOpensInTheBrowser() async throws {
        let (page, window) = try await open(downloads())
        // As a click, and not as something the page does by itself.
        _ = try await page.view.web.evaluateJavaScript("document.getElementById('elsewhere').target = '_blank'; 0")
        try await press("elsewhere", in: page)
        try await until { !outside.opened.isEmpty }
        #expect(outside.opened.map(\.absoluteString) == ["https://example.com/a"])
        #expect(await isAsItWas(page))
        window.close()
    }

    @Test func aSlowOneIsSpokenOfAndOutlivesItsWindow() async throws {
        weak var gone: PageDownloads?
        func begin() async throws {
            let downloads = downloads()
            gone = downloads
            let (page, window) = try await open(downloads)
            try await press("slow", in: page)
            try await until { downloads.note != nil }
            #expect(downloads.note == .saving("slow.csv") && downloads.count == 1)
            #expect(await isAsItWas(page))
            window.close()
        }
        try await begin()
        #expect(gone != nil)
        server.goOn()
        try await until { gone == nil }
        #expect(try String(contentsOf: folder.appending(path: "slow.csv"), encoding: .utf8) == "a,b\n1,2\n")
    }

    @Test func aFailureIsSaidUntilItIsDismissedAndLeavesNoHalfFile() async throws {
        let downloads = downloads(lingering: .milliseconds(50))
        let (page, window) = try await open(downloads)
        try await press("broken", in: page)
        try await until { downloads.note != nil }
        guard case .failed("broken.csv", let reason) = downloads.note else { return #expect(Bool(false), "\(String(describing: downloads.note))") }
        #expect(!reason.isEmpty && files.isEmpty)
        #expect(await isAsItWas(page))
        try await Task.sleep(for: .milliseconds(200))
        #expect(downloads.note != nil)
        downloads.dismiss()
        #expect(downloads.note == nil)
        window.close()
    }

    @Test func theNoteGoesByItselfAndNotFromUnderThePointer() async throws {
        let downloads = downloads(lingering: .milliseconds(100))
        let (page, window) = try await open(downloads)
        downloads.isPointedAt = true
        try await press("blob", in: page)
        try await until { downloads.note != nil }
        try await Task.sleep(for: .milliseconds(300))
        #expect(downloads.note == .saved("report.csv"))
        downloads.isPointedAt = false
        try await until { downloads.note == nil }
        #expect(downloads.count == 0 && files == ["report.csv"])
        window.close()
    }
}
