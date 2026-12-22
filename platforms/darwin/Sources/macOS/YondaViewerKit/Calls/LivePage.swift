import AppKit
import Observation
import UniformTypeIdentifiers
import WebKit
import YondaCore

/// The page a call is about, running, and the part of it the person points at.
@MainActor
@Observable
final class LivePage: NSObject {
    /// Whether the next click picks a part of the page instead of using it.
    private(set) var pointing = false
    private(set) var pointed: Pointed?
    private(set) var problem: String?
    /// Whether there is more of the page than its window shows. One that has it all in view,
    /// as an application does, is laid out to the window's edges, under what floats there.
    /// One that scrolls keeps its end clear of that.
    private(set) var scrolls = false
    /// The page's colours as it is drawn, whatever the system's are. What is around it and
    /// floats over it goes by these.
    private(set) var colours: Colours?
    /// How often the person has turned to the page itself.
    private(set) var uses = 0

    @ObservationIgnored private var system: NSKeyValueObservation?
    @ObservationIgnored let view = PointableWebView()
    @ObservationIgnored private var site: URL?
    @ObservationIgnored private let world = WKContentWorld.world(name: PageScript.world)

    override init() {
        super.init()
        let content = view.web.configuration.userContentController
        content.addUserScript(
            WKUserScript(source: PageScript.source, injectionTime: .atDocumentStart, forMainFrameOnly: true, in: world))
        content.add(MovedHandler(page: self), contentWorld: world, name: "yonda")
        view.web.navigationDelegate = self
        view.web.uiDelegate = self
        view.web.isInspectable = true
        // The window goes by the page, so the page has to go by the system and not the window.
        system = NSApp?.observe(\.effectiveAppearance, options: [.initial]) { [weak view] app, _ in
            MainActor.assumeIsolated { view?.web.appearance = app.effectiveAppearance }
        }
        view.web.used = { [weak self] in self?.uses += 1 }
        let inPage = { [unowned view] (point: CGPoint) in CGPoint(x: point.x - view.open.minX, y: point.y - view.open.minY) }
        view.catcher.moved = { [weak self] point in self?.hover(at: inPage(point)) }
        view.catcher.clicked = { [weak self] point in self?.choose(at: inPage(point)) }
        view.catcher.cancelled = { [weak self] in self?.stopPointing() }
    }

    nonisolated static func address(of page: Page) -> URL? {
        // The name rather than the number, as in the address the person would open: a page
        // may keep what it remembers, such as a sign-in, under it.
        let here = ["127.0.0.1", "::1", "0.0.0.0", "::", "localhost"].contains(page.connectHost)
        let host = here ? "localhost" : page.connectHost.contains(":") ? "[\(page.connectHost)]" : page.connectHost
        return URL(string: "http://\(host):\(page.port)\(page.path)")
    }

    func open(_ url: URL) {
        site = url
        problem = nil
        forget()
        // What an agent has just changed must not come from a cache.
        view.web.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
    }

    /// Opens it, unless it is what is here already, however far the person has gone in it.
    func show(_ url: URL) {
        if site != url || problem != nil { open(url) }
    }

    /// What served it is gone. When it is back, it may be with something else.
    func left() { site = nil }

    func reload() {
        forget()
        if view.web.url == nil, let site { open(site) } else { view.web.reloadFromOrigin() }
    }

    /// Looks at the page as it is drawn. What it says its colour is can be anything: a page
    /// whose background is a picture or a gradient says it is white.
    private func look() async {
        let small = WKSnapshotConfiguration()
        small.rect = view.open
        small.snapshotWidth = 48
        guard view.web.url != nil, !view.open.isEmpty, let drawn = try? await view.web.takeSnapshot(configuration: small),
            let colours = Colours(of: drawn)
        else { return }
        if self.colours != colours { self.colours = colours }
    }

    /// What the person sees of it now, small.
    func still() async -> NSImage? {
        let small = WKSnapshotConfiguration()
        small.rect = view.open
        small.snapshotWidth = 960
        guard view.web.url != nil, problem == nil, !view.open.isEmpty else { return nil }
        return try? await view.web.takeSnapshot(configuration: small)
    }

    /// Looks again at how tall the page is. A page may grow at any time.
    func measure() async {
        await look()
        guard let height = (await ask("return yonda.tall()")?["height"] as? NSNumber)?.doubleValue else { return }
        // A page as tall as its window gets shorter with the room it is given. Once it is taken
        // for one that scrolls it stays that until all of it fits in what is left; asked the
        // same question both ways, it would go back and forth for ever.
        let scrolls = height > view.open.height + (self.scrolls ? 0 : view.covered.bottom) + 1
        if self.scrolls != scrolls { self.scrolls = scrolls }
    }

    // MARK: Pointing

    func startPointing() {
        forget()
        pointing = true
        view.isCatching = true
    }

    func stopPointing() {
        pointing = false
        view.isCatching = false
        if pointed == nil { view.outline = nil }
    }

    func forget() {
        pointed = nil
        stopPointing()
        view.outline = nil
        ask("yonda.forget()") { _ in }
    }

    @ObservationIgnored private var hovering = false
    @ObservationIgnored private var next: CGPoint?

    /// One question to the page at a time, always about where the pointer is by then.
    private func hover(at point: CGPoint) {
        guard !hovering else {
            next = point
            return
        }
        hovering = true
        ask("return yonda.at(x, y)", ["x": point.x, "y": point.y]) { [weak self] found in
            guard let self else { return }
            hovering = false
            if pointing { view.outline = Self.box(found) }
            if let next {
                self.next = nil
                if pointing { hover(at: next) }
            }
        }
    }

    func choose(at point: CGPoint) {
        ask("return yonda.choose(x, y)", ["x": point.x, "y": point.y]) { [weak self] found in
            guard let self, let found, let box = Self.box(found) else { return }
            pointed = Pointed(
                selector: found["selector"] as? String ?? "",
                element: found["element"] as? String ?? "",
                text: (found["text"] as? String).flatMap { $0.isEmpty ? nil : $0 },
                x: Int32(clamping: Int(box.minX.rounded())), y: Int32(clamping: Int(box.minY.rounded())),
                width: UInt32(clamping: Int(box.width.rounded())), height: UInt32(clamping: Int(box.height.rounded())))
            view.outline = box
            stopPointing()
        }
    }

    fileprivate func chosenMoved(to box: CGRect?) {
        if pointed != nil { view.outline = box }
    }

    // MARK: What the person saw

    func seen() async -> Seen? {
        guard let found = await ask("return yonda.seen()"), let path = found["path"] as? String else { return nil }
        let size = view.open.size
        return Seen(
            path: path, width: (found["width"] as? NSNumber)?.uint32Value ?? UInt32(size.width),
            height: (found["height"] as? NSNumber)?.uint32Value ?? UInt32(size.height))
    }

    /// The page as it looks now, as a PNG, with what was pointed at outlined.
    func picture() async -> Data? {
        // Without what floats over it, and what is under that.
        let part = WKSnapshotConfiguration()
        part.rect = view.open
        guard view.web.url != nil, let page = try? await view.web.takeSnapshot(configuration: part) else { return nil }
        let outline = view.outline
        let marked = NSImage(size: page.size, flipped: true) { area in
            page.draw(in: area, from: .zero, operation: .copy, fraction: 1, respectFlipped: true, hints: nil)
            if let outline { Outline.draw(outline) }
            return true
        }
        let scale = view.window?.backingScaleFactor ?? 2
        guard
            let pixels = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(page.size.width * scale), pixelsHigh: Int(page.size.height * scale),
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                bytesPerRow: 0, bitsPerPixel: 0)
        else { return nil }
        pixels.size = page.size
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: pixels)
        marked.draw(in: CGRect(origin: .zero, size: page.size))
        return pixels.representation(using: .png, properties: [:])
    }

    // MARK: Asking the page

    private func ask(_ script: String, _ arguments: [String: Any] = [:], then: @escaping ([String: Any]?) -> Void) {
        Task { then(await ask(script, arguments)) }
    }

    private func ask(_ script: String, _ arguments: [String: Any] = [:]) async -> [String: Any]? {
        try? await view.web.callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: world) as? [String: Any]
    }

    static func box(_ found: Any?) -> CGRect? {
        guard let found = found as? [String: Any], let x = found["x"] as? NSNumber, let y = found["y"] as? NSNumber,
            let width = found["width"] as? NSNumber, let height = found["height"] as? NSNumber
        else { return nil }
        return CGRect(x: x.doubleValue, y: y.doubleValue, width: width.doubleValue, height: height.doubleValue)
    }
}

/// What a small picture of a page tells of its colours.
struct Colours: Equatable {
    /// The colour there is most of along the upper edge.
    let top: NSColor
    /// Whether that is a dark one, and whether the page is dark at the bottom.
    let isDarkAbove: Bool
    let isDarkBelow: Bool

    init?(of picture: NSImage) {
        let side = 24
        guard
            let pixels = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
            let context = NSGraphicsContext(bitmapImageRep: pixels)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        picture.draw(in: CGRect(x: 0, y: 0, width: side, height: side), from: .zero, operation: .copy, fraction: 1)
        NSGraphicsContext.restoreGraphicsState()

        func light(_ colour: NSColor) -> Double {
            0.299 * colour.redComponent + 0.587 * colour.greenComponent + 0.114 * colour.blueComponent
        }
        // Colours near enough alike count as one.
        var along: [Int: (count: Int, colour: NSColor)] = [:]
        for colour in (0..<side).compactMap({ pixels.colorAt(x: $0, y: 0) }) {
            let parts = [colour.redComponent, colour.greenComponent, colour.blueComponent]
            along[parts.reduce(0) { $0 * 16 + Int($1 * 12) }, default: (0, colour)].count += 1
        }
        guard let top = along.values.max(by: { $0.count < $1.count })?.colour else { return nil }
        self.top = top
        isDarkAbove = light(top) < 0.5
        let below = (side * 3 / 4..<side).flatMap { y in (0..<side).compactMap { pixels.colorAt(x: $0, y: y) } }
        isDarkBelow = below.reduce(0) { $0 + light($1) } / Double(max(1, below.count)) < 0.5
    }
}

/// The content controller keeps its handlers, so this one holds the page weakly.
private final class MovedHandler: NSObject, WKScriptMessageHandler {
    weak var page: LivePage?

    init(page: LivePage) {
        self.page = page
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        page?.chosenMoved(to: LivePage.box(message.body))
    }
}

extension LivePage: WKNavigationDelegate {
    func webView(_ web: WKWebView, didCommit navigation: WKNavigation!) {
        problem = nil
        // What was pointed at went with the page it was on.
        view.outline = nil
    }

    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
        Task { await measure() }
    }

    func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if (error as? URLError)?.code != .cancelled { problem = error.localizedDescription }
    }

    /// Links that lead away from the site open in the person's browser; this window is for
    /// the page the call is about.
    func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let url = action.request.url, action.targetFrame?.isMainFrame ?? true else { return .allow }
        guard ["http", "https", "mailto"].contains(url.scheme ?? "") else { return .allow }
        if url.host() == site?.host(), url.port == site?.port, action.targetFrame != nil { return .allow }
        if action.navigationType != .linkActivated, action.targetFrame != nil { return .allow }
        NSWorkspace.shared.open(url)
        return .cancel
    }
}

/// What a page may ask a browser to show.
extension LivePage: WKUIDelegate {
    func webView(_ web: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async {
        _ = await dialog(message, buttons: ["OK"])
    }

    func webView(_ web: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo) async
        -> Bool
    {
        await dialog(message, buttons: ["OK", "Cancel"]) == .alertFirstButtonReturn
    }

    func webView(
        _ web: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo
    ) async -> String? {
        let field = NSTextField(string: defaultText ?? "")
        field.frame = CGRect(x: 0, y: 0, width: 240, height: 24)
        return await dialog(prompt, buttons: ["OK", "Cancel"], accessory: field) == .alertFirstButtonReturn ? field.stringValue : nil
    }

    func webView(_ web: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo) async -> [URL]? {
        guard let window = web.window else { return nil }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.canChooseDirectories = parameters.allowsDirectories
        return await panel.beginSheetModal(for: window) == .OK ? panel.urls : nil
    }

    private func dialog(_ message: String, buttons: [String], accessory: NSView? = nil) async -> NSApplication.ModalResponse {
        guard let window = view.window else { return .cancel }
        let alert = NSAlert()
        alert.messageText = message
        buttons.forEach { alert.addButton(withTitle: $0) }
        alert.accessoryView = accessory
        return await alert.beginSheetModal(for: window)
    }
}
