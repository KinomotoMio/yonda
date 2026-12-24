import WebKit

/// Whether a page may ask the person for this Mac's microphone.
enum PageCapture {
    /// Only the page they have before them, and the microphone alone: for a page that wants the
    /// camera there is their browser. WebKit asks for the page and macOS for the app, each in
    /// its own words. Without an answer from here WebKit would ask for any page.
    static func decision(for type: WKMediaCaptureType, inFront: Bool) -> WKPermissionDecision {
        type == .microphone && inFront ? .prompt : .deny
    }
}
