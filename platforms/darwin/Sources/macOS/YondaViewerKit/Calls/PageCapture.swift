import WebKit

/// Whether a page may ask the person for this Mac's microphone.
enum PageCapture {
    /// Only the page they have before them, in the window they are in: there may be several,
    /// and a question that comes from one they are not looking at would be answered for the
    /// wrong page. And the microphone alone: for a page that wants the camera there is their
    /// browser. WebKit asks for the page and macOS for the app, each in its own words. Without
    /// an answer from here WebKit would ask for any page.
    ///
    /// Once it may, a page goes on recording also while its window is covered or another one is
    /// used: somebody who speaks a note may look something up meanwhile. It ends when the
    /// person leaves the page or closes its window.
    static func decision(for type: WKMediaCaptureType, inFront: Bool) -> WKPermissionDecision {
        type == .microphone && inFront ? .prompt : .deny
    }
}
