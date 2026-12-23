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
    /// The page is all in view and has controls of its own where something floats over it,
    /// such as the buttons that turn the slides of a talk. It is moved clear of that, and
    /// stays so.
    private(set) var isBusyBelow = false
    /// How high what floats over the bottom reaches.
    @ObservationIgnored var floating: CGFloat = 0
    /// Whether the page is dark at its upper edge and at the bottom, as it is drawn and
    /// whatever the system is. What floats over it goes by these.
    private(set) var isDarkAbove: Bool?
    private(set) var isDarkBelow: Bool?
    /// How often the person has turned to the page itself.
    private(set) var uses = 0

    @ObservationIgnored private var system: NSKeyValueObservation?
    @ObservationIgnored let view = PointableWebView()
    /// Whether the page goes on above what the window shows of it.
    private(set) var isScrolled = false
    /// What is behind the toolbar, and what the page passes into there when it is scrolled.
    @ObservationIgnored let edge = PageEdgeView()
    @ObservationIgnored let fade = PageEdgeView(fades: true)
    /// What is below the page where it is moved clear of what floats there.
    @ObservationIgnored let foot = PageEdgeView()
    @ObservationIgnored private var moving = Date.distantPast
    @ObservationIgnored private var following: Task<Void, Never>?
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
        await lookAtEdge()
        if isBusyBelow {
            guard let found = await row(CGRect(x: view.open.minX, y: view.open.maxY - 1, width: view.open.width, height: 1), reach: 3) else { return }
            foot.edge = found
            if isDarkBelow != found.isDark { isDarkBelow = found.isDark }
            return
        }
        let small = WKSnapshotConfiguration()
        small.rect = view.open.divided(atDistance: view.open.height / 4, from: .maxYEdge).slice
        small.snapshotWidth = 48
        guard view.web.url != nil, !small.rect.isEmpty, let drawn = try? await view.web.takeSnapshot(configuration: small),
            let light = drawn.light
        else { return }
        if isDarkBelow != (light < 0.5) { isDarkBelow = light < 0.5 }
    }

    private func lookAtEdge() async {
        // The page's own narrow borders are to go on too, but not text that passes.
        let part = CGRect(x: view.open.minX, y: view.open.minY, width: view.open.width, height: isScrolled ? 32 : 1)
        guard let found = await row(part, reach: isScrolled ? 45 : 3) else { return }
        edge.edge = found
        fade.edge = found
        if isDarkAbove != found.isDark { isDarkAbove = found.isDark }
    }

    private func row(_ part: CGRect, reach: Double) async -> PageEdge? {
        let configuration = WKSnapshotConfiguration()
        configuration.rect = part
        guard view.web.url != nil, view.open.width > 1, view.open.height > 1,
            let drawn = try? await view.web.takeSnapshot(configuration: configuration),
            let picture = drawn.cgImage(forProposedRect: nil, context: nil, hints: nil)
        else { return nil }
        let scale = Double(picture.width) / part.width
        // Wider than a button or a small picture, and no wider than what stands beside a page.
        return PageEdge(of: picture, reach: Int(reach * scale), ground: Int(max(130, part.width / 10) * scale))
    }

    /// The page moves: its edge is followed until it has been still for a while.
    fileprivate func stirred(scrolled: Bool) {
        if isScrolled != scrolled { isScrolled = scrolled }
        moving = .now
        guard following == nil else { return }
        following = Task { [weak self] in
            while let self, -self.moving.timeIntervalSinceNow < 0.5 {
                await self.lookAtEdge()
                try? await Task.sleep(for: .milliseconds(16))
            }
            self?.following = nil
        }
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
        // Whatever is down there now, the person scrolls it clear of what floats.
        guard !scrolls else {
            if isBusyBelow { isBusyBelow = false }
            return
        }
        if !isBusyBelow, floating > 0, view.covered.bottom == 0, (await ask("return yonda.busy(height)", ["height": floating])?["busy"] as? Bool) == true {
            isBusyBelow = true
        }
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

extension NSImage {
    /// How light it is on the whole, from 0 to 1.
    fileprivate var light: Double? {
        guard
            let pixel = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 8, pixelsHigh: 8, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
            let context = NSGraphicsContext(bitmapImageRep: pixel)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        draw(in: CGRect(x: 0, y: 0, width: 8, height: 8), from: .zero, operation: .copy, fraction: 1)
        NSGraphicsContext.restoreGraphicsState()
        let colours = (0..<64).compactMap { pixel.colorAt(x: $0 % 8, y: $0 / 8) }
        guard !colours.isEmpty else { return nil }
        return colours.reduce(0) { $0 + 0.299 * $1.redComponent + 0.587 * $1.greenComponent + 0.114 * $1.blueComponent } / Double(colours.count)
    }
}

/// The content controller keeps its handlers, so this one holds the page weakly.
private final class MovedHandler: NSObject, WKScriptMessageHandler {
    weak var page: LivePage?

    init(page: LivePage) {
        self.page = page
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        if let scrolled = (message.body as? [String: Any])?["scrolled"] as? Bool {
            page?.stirred(scrolled: scrolled)
        } else {
            page?.chosenMoved(to: LivePage.box(message.body))
        }
    }
}

extension LivePage: WKNavigationDelegate {
    func webView(_ web: WKWebView, didCommit navigation: WKNavigation!) {
        problem = nil
        isScrolled = false
        isBusyBelow = false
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
