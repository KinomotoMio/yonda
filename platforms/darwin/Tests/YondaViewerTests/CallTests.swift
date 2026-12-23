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

    func call(_ number: UInt32, port: UInt16 = 5173, path: String = "/", caller: String = "null") throws {
        let text = """
            {"number":\(number),"at":1800000000,"question":"Quick enough?","page":{"port":\(port),"connectHost":"127.0.0.1","path":"\(path)"},"project":"shop","caller":\(caller)}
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

    @Test func aCallSaysWhoAsksAndWhatForAsFarAsThatIsKnown() async throws {
        let calls = calls
        try state.call(1, port: 1)
        try state.call(2, port: 2, caller: #"{"agent":"Codex","session":"a-1"}"#)
        try state.call(3, port: 3, caller: #"{"agent":"Codex","task":"Make Buy stand out"}"#)
        await calls.look()
        #expect(calls.waiting.map(\.caller) == [nil, "Codex", "Codex · Make Buy stand out"])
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

    @Test func whatFloatsOverThePageMovesNothingThatIsPointedAt() async throws {
        let page = try await page()
        page.view.covered = NSEdgeInsets(top: 50, left: 0, bottom: 100, right: 0)
        try await until { await page.seen()?.height == 450 }
        // The button is where the page says it is, and 50 further down in the window.
        page.startPointing()
        page.view.catcher.clicked(CGPoint(x: 60, y: 100))
        try await until { page.pointed != nil }
        #expect(page.pointed?.selector == "#fold")
        #expect(page.pointed?.y == 30)

        // The picture is of the page alone, without what is under the glass.
        let picture = try #require(await page.picture().flatMap(NSBitmapImageRep.init(data:)))
        #expect(picture.pixelsWide * 450 == picture.pixelsHigh * 800)
        let scale = CGFloat(picture.pixelsWide) / 800
        let edge = try #require(picture.colorAt(x: Int(100 * scale), y: Int(28 * scale))?.usingColorSpace(.deviceRGB))
        #expect(edge.redComponent > edge.blueComponent + 0.3, "the outline is around the button in the picture too")
    }

    @Test func aPageThatScrollsIsToldFromOneThatIsAllInView() async throws {
        let page = try await page()
        await page.measure()
        #expect(page.scrolls)
        #expect(page.isDarkAbove == false && page.isDarkBelow == false)
        _ = try await page.view.web.evaluateJavaScript("document.body.style.height = '100vh'; document.body.style.background = 'linear-gradient(#111, #111 50%, #eee 51%)'; 0")
        try await until {
            await page.measure()
            return !page.scrolls && page.isDarkAbove == true && page.isDarkBelow == false
        }
        // Room taken by what floats there does not make it one that scrolls.
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: 150, right: 0)
        await page.measure()
        #expect(!page.scrolls)
    }

    @Test func aPageALittleTallerThanItsWindowDoesNotGoBackAndForth() async throws {
        let page = try await page()
        let style = "document.body.style.cssText = 'margin: 0; padding-top: 90px; height: 100vh; box-sizing: content-box'; 0"
        _ = try await page.view.web.evaluateJavaScript(style)
        var said: [Bool] = []
        for _ in 0..<6 {
            await page.measure()
            said.append(page.scrolls)
            // What the window does with the answer.
            page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: page.scrolls ? 150 : 0, right: 0)
            try await Task.sleep(for: .milliseconds(80))
        }
        #expect(said == Array(repeating: true, count: 6))

        // One that forbids scrolling has no end to keep clear.
        _ = try await page.view.web.evaluateJavaScript("document.body.style.overflow = 'hidden'; 0")
        await page.measure()
        #expect(!page.scrolls)
    }

    @Test func aPageWithControlsAtTheBottomIsMovedClearOfTheGlass() async throws {
        let page = try await page()
        page.floating = 120
        let body = "document.body.style.cssText = 'margin: 0; height: 100vh; overflow: hidden'; document.body.innerHTML = '<div onclick=\"0\" style=\"height: 100vh; cursor: pointer\"></div>'; 0"
        _ = try await page.view.web.evaluateJavaScript(body)
        await page.measure()
        // A page that can be clicked anywhere has no controls down there.
        #expect(!page.isBusyBelow)
        let next = "document.body.insertAdjacentHTML('beforeend', '<button style=\"position: fixed; left: 20px; bottom: 12px\">Next</button>'); 0"
        _ = try await page.view.web.evaluateJavaScript(next)
        await page.measure()
        #expect(page.isBusyBelow)
        // Moved up, it is out of the way, and the page does not go back under for that.
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: 120, right: 0)
        await page.measure()
        #expect(page.isBusyBelow)
    }

    @Test func aPageThatScrollsIsNotCutShortForAButtonThatPassesThere() async throws {
        let page = try await page()
        page.floating = 120
        let buttons = "document.body.style.cssText = 'margin: 0'; document.body.innerHTML = '<button style=\"display: block; width: 300px; height: 90px\">Buy</button>'.repeat(20); 0"
        _ = try await page.view.web.evaluateJavaScript(buttons)
        await page.measure()
        #expect(page.scrolls && !page.isBusyBelow)
        // What the window does with that.
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: 120, right: 0)
        await page.measure()
        #expect(page.scrolls && !page.isBusyBelow)

        // One that was all in view, and grows.
        page.view.covered = NSEdgeInsets()
        _ = try await page.view.web.evaluateJavaScript("document.body.innerHTML = '<button style=\"position: fixed; left: 20px; bottom: 12px\">Next</button>'; 0")
        try await until {
            await page.measure()
            return page.isBusyBelow
        }
        _ = try await page.view.web.evaluateJavaScript("document.body.style.height = '2000px'; 0")
        await page.measure()
        #expect(page.scrolls && !page.isBusyBelow)
    }

    /// The colours along a row, one for each place.
    private func colours(_ edge: PageEdge, at places: [Int]) throws -> [String] {
        let row = NSBitmapImageRep(cgImage: edge.row)
        return try places.map { x in
            let colour = try #require(row.colorAt(x: x, y: 0))
            return [colour.redComponent, colour.greenComponent, colour.blueComponent].map { $0 > 0.5 ? "1" : "0" }.joined()
        }
    }

    @Test func textAtTheEdgeOfAPageIsLeftOutAndABorderStaysWhereItIs() throws {
        // Dark for 300, then light, with strokes of text over both: many down, and in a
        // headline a long one across.
        let tall = 60
        let context = try #require(
            CGContext(
                data: nil, width: 1000, height: tall, bitsPerComponent: 8, bytesPerRow: 4000, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        let (black, white) = (CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1), CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1))
        context.setFillColor(white)
        context.fill(CGRect(x: 0, y: 0, width: 1000, height: tall))
        context.setFillColor(black)
        context.fill(CGRect(x: 0, y: 0, width: 300, height: tall))
        for x in stride(from: 500, to: 700, by: 9) { context.fill(CGRect(x: x, y: 0, width: 4, height: tall)) }
        context.fill(CGRect(x: 720, y: 40, width: 200, height: 20))
        context.setFillColor(white)
        for x in stride(from: 100, to: 200, by: 9) { context.fill(CGRect(x: x, y: 0, width: 4, height: tall)) }
        let drawn = try #require(context.makeImage())
        let edge = try #require(PageEdge(of: drawn, reach: 40))
        #expect(try colours(edge, at: [0, 101, 150, 299]) == Array(repeating: "000", count: 4))
        #expect(try colours(edge, at: [300, 502, 600, 800, 999]) == Array(repeating: "111", count: 5))
        #expect(!edge.isDark)
    }

    @Test func aPhotographIsNotDrawnOutIntoStripes() throws {
        // White, with a photograph in it: every point of that has another colour.
        func drawn(from: Int, to: Int) throws -> CGImage {
            let (width, height) = (1000, 60)
            var points = [UInt8](repeating: 255, count: width * height * 4)
            for y in 0..<height {
                for x in from..<to {
                    for channel in 0..<3 { points[(y * width + x) * 4 + channel] = UInt8((x * 7 + y * 31 + channel * 50) % 200) }
                }
            }
            return try points.withUnsafeMutableBytes { points in
                let context = try #require(
                    CGContext(
                        data: points.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
                return try #require(context.makeImage())
            }
        }
        let beside = try #require(PageEdge(of: try drawn(from: 200, to: 700), reach: 3, ground: 130))
        #expect(try colours(beside, at: [0, 199, 200, 350, 450, 699, 999]) == Array(repeating: "111", count: 7))
        // One that is as wide as the page leaves nothing to go by but itself.
        let all = NSBitmapImageRep(cgImage: try #require(PageEdge(of: try drawn(from: 0, to: 1000), reach: 3, ground: 130)).row)
        #expect(Set((0..<1000).map { all.colorAt(x: $0, y: 0) }).count == 1)
    }

    @Test func onlyTheGroundOfAPageGoesOnAboveIt() throws {
        // Dark for 60 at the side, a colour that turns into another, a button, and white.
        let context = try #require(
            CGContext(
                data: nil, width: 1000, height: 1, bitsPerComponent: 8, bytesPerRow: 4000, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        func fill(_ from: Int, _ to: Int, _ red: Double, _ green: Double, _ blue: Double) {
            context.setFillColor(CGColor(srgbRed: red, green: green, blue: blue, alpha: 1))
            context.fill(CGRect(x: from, y: 0, width: to - from, height: 1))
        }
        fill(0, 60, 0, 0, 0)
        for x in 60..<560 { fill(x, x + 1, 1, 0, Double(x - 60) / 500) }
        fill(560, 1000, 1, 1, 1)
        fill(700, 800, 0, 1, 0)
        let drawn = try #require(context.makeImage())
        let edge = try #require(PageEdge(of: drawn, reach: 3, ground: 130))
        #expect(try colours(edge, at: [0, 55, 70, 550, 600, 750, 990]) == ["000", "000", "100", "101", "111", "111", "111"])
    }

    @Test func behindTheToolbarIsTheVeryEdgeOfThePage() async throws {
        let page = try await page()
        // A narrow band, as of a slide that does not fill its page.
        let band = "document.body.innerHTML = ''; document.body.style.cssText = 'margin: 0; height: 100vh; background: linear-gradient(#000 20px, #fff 20px)'; 0"
        _ = try await page.view.web.evaluateJavaScript(band)
        try await until {
            await page.measure()
            return page.isDarkAbove == true
        }
        let edge = try #require(page.edge.edge)
        #expect(try colours(edge, at: [10, 400]) == ["000", "000"])
        // So does a narrow one down its side.
        _ = try await page.view.web.evaluateJavaScript("document.body.style.background = 'linear-gradient(90deg, #000 6px, #fff 6px)'; 0")
        try await until {
            await page.measure()
            return page.isDarkAbove == false
        }
        let side = try #require(page.edge.edge)
        let scale = side.row.width / 800
        #expect(try colours(side, at: [2 * scale, 5 * scale, 7 * scale, 400 * scale]) == ["000", "000", "111", "111"])
        #expect(page.isDarkBelow == false)

        // It follows the page by itself while the page changes.
        _ = try await page.view.web.evaluateJavaScript("document.body.style.background = '#000'; document.body.click(); 0")
        try await until { page.isDarkAbove == true }

        #expect(!page.isScrolled)
        _ = try await page.view.web.evaluateJavaScript("document.body.style.height = '300vh'; scrollTo(0, 200); 0")
        try await until { page.isScrolled }
        _ = try await page.view.web.evaluateJavaScript("scrollTo(0, 0)")
        try await until { !page.isScrolled }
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
