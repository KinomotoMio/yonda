import AppKit
import Testing
import WebKit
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
}
