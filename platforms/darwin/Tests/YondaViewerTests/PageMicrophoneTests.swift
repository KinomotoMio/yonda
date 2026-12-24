import AppKit
import SwiftUI
import Testing
import WebKit
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Nothing here lets a page ask for a microphone: that would put a question before whoever is
/// at this Mac.
@MainActor
@Suite struct PageMicrophoneTests {
    private final class Frames: NSObject, WKScriptMessageHandler {
        var frame: WKFrameInfo?
        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) { frame = message.frameInfo }
    }

    @Test func onlyThePageInFrontMayAskAndOnlyForTheMicrophone() {
        let all: [WKMediaCaptureType] = [.microphone, .camera, .cameraAndMicrophone]
        #expect(all.map { PageCapture.decision(for: $0, inFront: true) } == [.prompt, .deny, .deny])
        #expect(all.map { PageCapture.decision(for: $0, inFront: false) } == [.deny, .deny, .deny])
    }

    @Test func eachViewOfAPageAnswersForItself() async throws {
        let (page, frames) = (LivePage(), Frames())
        page.view.web.configuration.userContentController.add(frames, name: "frame")
        page.view.web.loadHTMLString("<script>webkit.messageHandlers.frame.postMessage(0)</script>", baseURL: URL(string: "http://localhost:5173"))
        for _ in 0..<200 where frames.frame == nil { try await Task.sleep(for: .milliseconds(25)) }
        let frame = try #require(frames.frame)
        func asked(_ page: LivePage, _ type: WKMediaCaptureType) async -> WKPermissionDecision {
            await page.webView(page.view.web, decideMediaCapturePermissionsFor: frame.securityOrigin, initiatedBy: frame, type: type)
        }
        #expect(await asked(page, .microphone) == .deny, "in no window")
        let window = PageDownloadTests.Window(contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = page.view
        #expect(await asked(page, .microphone) == .deny, "the person is in another window")
        window.isInUse = true
        #expect(await asked(page, .microphone) == .prompt)
        #expect(await asked(page, .cameraAndMicrophone) == .deny)
        window.isThere = false
        #expect(await asked(page, .microphone) == .deny)
        window.close()

        let photographer = Photographer()
        let answer = await photographer.webView(
            page.view.web, decideMediaCapturePermissionsFor: frame.securityOrigin, initiatedBy: frame, type: .microphone)
        #expect(answer == .deny)
        // By these names WebKit finds them. Where it does not, it asks by itself.
        let asks = NSSelectorFromString("webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:")
        #expect(page.responds(to: asks) && photographer.responds(to: asks))
        #expect(page.view.web.uiDelegate === page && photographer.web.uiDelegate === photographer)
    }

    /// Counts how often it was told to stop.
    private final class Told: LivePage {
        var stops = 0
        override func stopRecording() {
            stops += 1
            super.stopRecording()
        }
        convenience init() { self.init(downloads: nil) }
    }

    @Test func leavingAPageStopsItAndSoDoesGoingToAnother() async throws {
        let servers = HostServers { _, _, _, _, _ in throw YondaError.Failed(message: "not here") }
        let session = Session(arguments: Arguments(["--host", "studio"]), servers: servers, clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        let pages = ServerPages { Told() }
        func stops(_ port: UInt16) -> Int { (pages.page(of: PageKey(host: "studio", port: port)) as? Told)?.stops ?? -1 }
        func until(_ done: () -> Bool) async throws {
            for _ in 0..<200 where !done() { try await Task.sleep(for: .milliseconds(20)) }
            #expect(done())
        }
        session.show(server: 1)
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingView(
            rootView: AnyView(ViewerView(session: session, shown: Shown(session: session, here: ServersHere { [] }, pages: pages)) { EmptyView() }))
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        try await until { pages.page(of: PageKey(host: "studio", port: 1)).view.window != nil }
        #expect(stops(1) == 0)

        session.show(server: 2)
        try await until { stops(1) > 0 }
        try await until { pages.page(of: PageKey(host: "studio", port: 2)).view.window != nil }
        #expect(stops(2) == 0)

        let back = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: window.windowNumber, context: nil, characters: "[",
                charactersIgnoringModifiers: "[", isARepeat: false, keyCode: 33))
        #expect(window.performKeyEquivalent(with: back))
        #expect(stops(2) > 0 && session.shownServer == nil)

        session.show(server: 3)
        try await until { pages.page(of: PageKey(host: "studio", port: 3)).view.window != nil }
        #expect(stops(3) == 0)
        // As when the window closes: all that was in it goes.
        host.rootView = AnyView(EmptyView())
        try await until { stops(3) > 0 }
        window.close()
    }

    /// What served it is gone, and the page runs on under the words that say so.
    @Test func aPageWithSomethingSaidInItsPlaceStopsAndMayDoNothing() async throws {
        let page = Told()
        page.view.web.loadHTMLString("<p>here</p>", baseURL: nil)
        func area(_ absence: PageAbsence?) -> AnyView {
            AnyView(PageArea(page: page, title: "shop", address: nil, absence: absence) {} actions: {})
        }
        let window = PageDownloadTests.Window(
            contentRect: CGRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingView(rootView: area(nil))
        window.contentView = host
        func until(_ done: () -> Bool) async throws {
            for _ in 0..<200 where !done() { try await Task.sleep(for: .milliseconds(20)) }
            #expect(done())
        }
        try await until { page.view.isInFront }
        #expect(page.stops == 0)
        host.rootView = area(PageAbsence(title: "This Page Has Stopped", symbol: "moon.zzz", reason: ""))
        try await until { page.stops == 1 && !page.view.isInFront }
        // A page that was allowed to once may begin again without asking.
        page.records(true)
        #expect(page.stops == 2)
        host.rootView = area(nil)
        try await until { page.view.isInFront }
        #expect(page.stops == 2)
        window.close()
    }

    @Test func aCallThatIsOverOrTurnedToAnotherVersionStopsThePage() async throws {
        let pages = CallPages { Told() }
        func stops() -> [Int] { pages.all.map { ($0 as? Told)?.stops ?? -1 } }
        func page(_ port: UInt16) -> Page { Page(port: port, connectHost: "127.0.0.1", path: "/x") }
        func asked(_ number: UInt32, _ state: CallState) -> Asked {
            let versions = [5173, 5174].map { Version(name: "\($0)", page: page($0), project: nil, servedFrom: nil) }
            return Asked(
                call: Call(number: number, at: 1, question: "Which?", wants: .answer, page: page(5173), versions: versions, project: nil, servedFrom: nil, caller: nil),
                state: state)
        }
        pages.show(asked(1, .waiting), standings: [.gone, .gone])
        let begun = stops()
        pages.show(asked(1, .waiting), standings: [.gone, .gone])
        #expect(stops() == begun, "looked at again, it goes on")

        pages.turn(to: 1)
        for _ in 0..<100 where pages.front == 0 { try await Task.sleep(for: .milliseconds(20)) }
        #expect(stops() == [begun[0] + 1, begun[1]])

        pages.show(asked(1, .answered), standings: [.gone, .gone])
        #expect(stops() == [begun[0] + 2, begun[1] + 1])
        pages.show(asked(1, .answered), standings: [.gone, .gone])
        #expect(stops() == [begun[0] + 2, begun[1] + 1])
        pages.show(asked(2, .waiting), standings: [.gone, .gone])
        #expect(stops() == [begun[0] + 3, begun[1] + 2])
        pages.stopRecording()
        #expect(stops() == [begun[0] + 4, begun[1] + 3])
    }

    @Test func aPageThatWasAllowedOnceDoesNotBeginAgainOutOfSight() {
        let page = Told()
        page.records(true)
        page.records(false)
        #expect(page.stops == 1)
        let window = PageDownloadTests.Window(contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = page.view
        page.records(true)
        #expect(page.stops == 1, "it may go on also where the person is in another window")
        window.close()
    }
}
