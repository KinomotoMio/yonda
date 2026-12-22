import AppKit
import Foundation
import Testing
import WebKit
import YondaCore
@testable import YondaViewerKit

@MainActor
private final class Notices: CallNotices {
    var announced: [String] = []
    var takenBack: [String] = []
    func announce(_ asked: Asked) { announced.append(asked.id) }
    func takeBack(_ calls: [Asked.ID]) { takenBack += calls.sorted() }
}

/// Calls as an agent's command leaves them, in a directory of their own.
private final class State {
    let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-call-tests-\(UUID().uuidString)")

    func call(_ number: UInt32, port: UInt16 = 5173, path: String = "/") throws {
        let text = """
            {"number":\(number),"at":1800000000,"question":"Quick enough?","page":{"port":\(port),"connectHost":"127.0.0.1","path":"\(path)"},"project":"shop"}
            """
        try write(text, as: "call.json", of: number)
    }

    func write(_ text: String, as name: String, of number: UInt32) throws {
        let place = directory.appending(path: "calls/\(number)")
        try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true)
        try Data(text.utf8).write(to: place.appending(path: name), options: .atomic)
    }

    func read(_ name: String, of number: UInt32) throws -> Data {
        try Data(contentsOf: directory.appending(path: "calls/\(number)/\(name)"))
    }

    deinit { try? FileManager.default.removeItem(at: directory) }
}

@MainActor
struct CallTests {
    private let state = State()
    private let notices = Notices()
    private var calls: Calls { Calls(desk: CallDesk.open(directory: state.directory.path), notices: notices) }

    @Test func eachCallIsAnnouncedOnceAndTakenBackWhenItNoLongerWaits() async throws {
        let calls = calls
        try state.call(1)
        await calls.look()
        await calls.look()
        #expect(notices.announced == ["/1"])

        try state.call(2, port: 3000)
        try state.write(#"{"reason":"withdrawn"}"#, as: "closed.json", of: 1)
        await calls.look()
        #expect(notices.announced == ["/1", "/2"])
        #expect(notices.takenBack == ["/1"])
        #expect(calls.waiting.map(\.call.number) == [2])
    }

    @Test func aCallAboutThePageInFrontOfThePersonIsNotAnnounced() async throws {
        let calls = calls
        calls.attended = CallPlace(port: 5173)
        try state.call(1)
        try state.call(2, port: 3000)
        await calls.look()
        #expect(notices.announced == ["/2"])
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 1)
    }

    @Test func aWindowShowsWhatWaitsLongestAndThenWhatBecameOfTheLatest() async throws {
        let calls = calls
        try state.call(1, path: "/a")
        try state.call(2, path: "/b")
        await calls.look()
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 1)

        for number: UInt32 in [1, 2] {
            let call = try #require(calls.current(at: CallPlace(port: 5173)))
            #expect(call.call.number == number)
            let answer = Answer(at: 1, verdict: .good, words: nil, seen: nil, pointed: nil, picture: nil)
            try await calls.answer(call, with: answer, picture: nil)
        }
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 2)
        #expect(calls.current(at: CallPlace(port: 5173))?.state == .answered)
        #expect(calls.current(at: CallPlace(port: 3000)) == nil)
    }

    @Test func theAnswerIsLeftForTheAgentWithItsPicture() async throws {
        let calls = calls
        try state.call(1)
        await calls.look()
        let call = try #require(calls.waiting.first)
        let pointed = Pointed(selector: "#fold", element: "button", text: "收起", x: 40, y: 30, width: 120, height: 40)
        let answer = Answer(at: 1, verdict: .said, words: "再快一点", seen: nil, pointed: pointed, picture: nil)
        try await calls.answer(call, with: answer, picture: Data("picture".utf8))

        let left = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 1)) as? [String: Any])
        #expect(left["words"] as? String == "再快一点")
        #expect((left["pointed"] as? [String: Any])?["selector"] as? String == "#fold")
        #expect(try state.read("picture.png", of: 1) == Data("picture".utf8))
        await #expect(throws: (any Error).self) { try await calls.answer(call, with: answer, picture: nil) }
    }
}

@MainActor
struct LivePageTests {
    /// A page that forbids scripts, as a strict site does, with parts that are hard to point at.
    private static let html = """
        <!doctype html><meta charset="utf-8">
        <meta http-equiv="Content-Security-Policy" content="script-src 'none'">
        <body style="margin:0;height:3000px;background:white">
        <button id="fold" style="position:absolute;left:40px;top:30px;width:120px;height:40px">收起</button>
        <button disabled style="position:absolute;left:40px;top:100px;width:120px;height:40px">Off</button>
        <ul style="position:absolute;left:300px;top:0;margin:0;padding:0;width:200px">
          <li style="height:50px">one</li><li style="height:50px">two</li></ul>
        </body>
        """

    private func page() async throws -> LivePage {
        let page = LivePage()
        page.view.frame = CGRect(x: 0, y: 0, width: 800, height: 600)
        page.view.layoutSubtreeIfNeeded()
        page.view.web.loadHTMLString(Self.html, baseURL: URL(string: "http://localhost:5173/settings?tab=2#top"))
        try await until { !page.view.web.isLoading && page.view.web.url != nil }
        return page
    }

    private func until(_ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        Issue.record("waited five seconds")
    }

    private func pointed(at point: CGPoint, on page: LivePage) async throws -> Pointed {
        page.startPointing()
        page.choose(at: point)
        try await until { page.pointed != nil }
        return try #require(page.pointed)
    }

    @Test func pointingNamesThePartOfThePage() async throws {
        let page = try await page()
        let fold = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        #expect(fold == Pointed(selector: "#fold", element: "button", text: "收起", x: 40, y: 30, width: 120, height: 40))
        #expect(!page.pointing)

        let off = try await pointed(at: CGPoint(x: 60, y: 120), on: page)
        #expect(off.text == "Off", "a disabled button can be pointed at too")
        let two = try await pointed(at: CGPoint(x: 310, y: 60), on: page)
        #expect(two.selector == "html > body > ul > li:nth-of-type(2)")
    }

    @Test func whilePointingThePageGetsNoClicks() async throws {
        let page = try await page()
        let point = CGPoint(x: 60, y: 50)
        #expect(page.view.hitTest(point) !== page.view.catcher)
        page.startPointing()
        #expect(page.view.hitTest(point) === page.view.catcher)
        page.view.catcher.cancelled()
        #expect(!page.pointing)
        #expect(page.view.hitTest(point) !== page.view.catcher)
    }

    @Test func theOutlineFollowsThePageAsItScrolls() async throws {
        let page = try await page()
        _ = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        #expect(page.view.outline?.minY == 30)
        _ = try await page.view.web.evaluateJavaScript("scrollTo(0, 20)")
        try await until { page.view.outline?.minY == 10 }
    }

    @Test func aPictureShowsThePageWithWhatWasPointedAtOutlined() async throws {
        let page = try await page()
        let seen = await page.seen()
        #expect(seen == Seen(path: "/settings?tab=2#top", width: 800, height: 600))

        func colour(_ data: Data?, at point: CGPoint) throws -> NSColor {
            let image = try #require(data.flatMap(NSBitmapImageRep.init(data:)))
            let scale = CGFloat(image.pixelsWide) / 800
            return try #require(image.colorAt(x: Int(point.x * scale), y: Int(point.y * scale))?.usingColorSpace(.deviceRGB))
        }
        // Just above the button, where the outline runs.
        let edge = CGPoint(x: 100, y: 28)
        let plain = try colour(await page.picture(), at: edge)
        #expect(plain.redComponent > 0.95 && plain.blueComponent > 0.95)
        _ = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        let outlined = try colour(await page.picture(), at: edge)
        #expect(outlined != plain)
    }

    @Test func aPageIsOpenedByTheNameAPersonWouldUse() {
        func address(_ host: String) -> String? {
            LivePage.address(of: Page(port: 5173, connectHost: host, path: "/a?b=1"))?.absoluteString
        }
        #expect(address("127.0.0.1") == "http://localhost:5173/a?b=1")
        #expect(address("::1") == "http://localhost:5173/a?b=1")
        #expect(address("192.0.2.7") == "http://192.0.2.7:5173/a?b=1")
        #expect(address("fe80::1") == "http://[fe80::1]:5173/a?b=1")
    }
}
