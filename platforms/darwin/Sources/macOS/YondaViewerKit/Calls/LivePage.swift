import AppKit
import Observation
import UniformTypeIdentifiers
import WebKit
import YondaCore

/// The page a call is about, running, and the part of it the person points at.
@MainActor
@Observable
class LivePage: NSObject {
    /// Whether the next click picks a part of the page instead of using it.
    private(set) var pointing = false
    private(set) var pointed: Pointed?
    private(set) var problem: String?
    /// What is at the address is a file and no page, so there is nothing of it to see.
    private(set) var isFile = false
    /// Whether there is more of the page than its window shows. One that has it all in view,
    /// as an application does, is laid out to the window's edges, under what floats there.
    /// One that scrolls keeps its end clear of that.
    private(set) var scrolls = false
    /// A place at the bottom of the window.
    enum Place: Int { case middle, left, right }
    /// The page is all in view and has something to use where the reply opens over it, such as
    /// the buttons that turn the slides of a talk.
    private(set) var isBusyBelow = false
    /// Where the reply is out of the way when it is small.
    private(set) var room = Place.middle
    /// It is so nowhere, and the page has to keep clear of it. Then it stays so: in what is
    /// left, the page has its controls somewhere else, and they would come back.
    private(set) var isCramped = false
    /// How large the reply is, open and small, with the space around it.
    @ObservationIgnored var reply: CGSize?
    static let smallReply = CGSize(width: 370, height: 76)
    /// Whether the page is dark at the top and at the bottom, as it is drawn and whatever the
    /// system is. The glass over it goes by these.
    private(set) var isDarkAbove: Bool?
    private(set) var isDarkBelow: Bool?
    /// How often a page was opened here, once it could be seen.
    private(set) var arrivals = 0
    /// How often the person has turned to the page itself.
    private(set) var uses = 0

    @ObservationIgnored private var system: NSKeyValueObservation?
    @ObservationIgnored private var microphone: NSKeyValueObservation?
    @ObservationIgnored let view = PointableWebView()
    /// The places in it an agent marked.
    let marking = Marking()
    /// The files it has given the person.
    let downloads: PageDownloads
    /// How far to scroll it once it is here.
    @ObservationIgnored private var restored: [[String: Any]]?
    @ObservationIgnored private var isArriving = false
    @ObservationIgnored private var site: URL?
    /// Nothing of `site` has come yet. What is in the view is what was there before.
    @ObservationIgnored private var isAwaited = false
    /// The page was closed, and an empty one is in its place.
    @ObservationIgnored private var isLetGo = false
    /// The person has asked for the file that is at `site`.
    @ObservationIgnored private var isWanted = false
    @ObservationIgnored private let world = WKContentWorld.world(name: PageScript.world)
    /// Opens what is not of this site.
    @ObservationIgnored private let openOutside: (URL) -> Void

    init(downloads: PageDownloads? = nil, openOutside: @escaping (URL) -> Void = { NSWorkspace.shared.open($0) }) {
        self.downloads = downloads ?? PageDownloads()
        self.openOutside = openOutside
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
        microphone = view.web.observe(\.microphoneCaptureState) { [weak self] web, _ in
            MainActor.assumeIsolated { self?.records(web.microphoneCaptureState != .none) }
        }
        view.web.used = { [weak self] in
            self?.uses += 1
            self?.restored = nil
            self?.marking.used()
        }
        view.marks = marking.view
        marking.ask = { [weak self] in await self?.ask($0, $1) }
        let covered = { [weak self] in self?.underReply }
        marking.covered = covered
        marking.view.covered = covered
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
        (isFile, isWanted) = (false, false)
        forget()
        load(url)
    }

    private func load(_ url: URL) {
        problem = nil
        (isArriving, isAwaited, isLetGo) = (true, true, false)
        // What an agent has just changed must not come from a cache.
        view.web.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
    }

    /// Saves the file that is there in place of a page.
    func saveFile() {
        guard isFile, let site else { return }
        isWanted = true
        load(site)
    }

    /// Opens it, unless it is what is here already, however far the person has gone in it.
    func show(_ url: URL) {
        if site != url || problem != nil { open(url) }
    }

    /// The Mac it is of was out of reach, and is there again. What was here goes on as it is, also
    /// if the person or the page has tried to go somewhere meanwhile.
    func reached(_ url: URL) {
        if site == url, hasPage { problem = nil } else { show(url) }
    }

    /// What served it is gone. When it is back, it may be with something else.
    func left() { site = nil }

    /// Closes the page, so that it holds no connection to what serves it, and returns when that
    /// is done. It is opened anew when it is shown the next time.
    func letGo() async {
        stopRecording()
        forget()
        (site, restored, isArriving) = (nil, nil, false)
        guard let nothing = URL(string: "about:blank"), view.web.url != nil else { return }
        (isAwaited, isLetGo) = (true, true)
        view.web.load(URLRequest(url: nothing))
        // A page that is busy may be slow to go. The server is not to wait for that for long.
        for _ in 0..<40 where isAwaited { try? await Task.sleep(for: .milliseconds(25)) }
    }

    func reload() {
        forget()
        if !hasPage, let site { open(site) } else { view.web.reloadFromOrigin() }
    }

    /// Whether there is anything in the view, and it is what was asked for.
    var hasPage: Bool { view.web.url != nil && !isAwaited && !isLetGo }

    /// Looks at the page as it is drawn. What it says its colour is can be anything: a page
    /// whose background is a picture or a gradient says it is white.
    func look() async {
        let above = await isDark(in: view.open.divided(atDistance: 56, from: .minYEdge).slice)
        if let above, isDarkAbove != above { isDarkAbove = above }
        let below = await isDark(in: view.open.divided(atDistance: view.open.height / 4, from: .maxYEdge).slice)
        if let below, isDarkBelow != below { isDarkBelow = below }
    }

    private func isDark(in part: CGRect) async -> Bool? {
        let small = WKSnapshotConfiguration()
        small.rect = part
        small.snapshotWidth = 48
        guard hasPage, !part.isEmpty, let drawn = try? await view.web.takeSnapshot(configuration: small) else { return nil }
        return drawn.light.map { $0 < 0.5 }
    }

    /// What the person sees of it now, small.
    func still() async -> NSImage? {
        let small = WKSnapshotConfiguration()
        small.rect = view.open
        small.snapshotWidth = 960
        guard hasPage, problem == nil, !view.open.isEmpty else { return nil }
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
        await findRoom()
    }

    /// The page stays as it is, and what floats over it gives way.
    private func findRoom() async {
        guard let reply, !isCramped else { return }
        var (isBusy, room) = (false, Place.middle)
        // Whatever is down there now, the person scrolls it clear of the reply.
        if !scrolls, view.covered.bottom < reply.height {
            let (whole, small) = (view.open.size, Self.smallReply)
            func part(_ size: CGSize, _ place: Place) -> [String: Double] {
                let spare = max(0, whole.width - size.width)
                let x = switch place { case .left: 0.0; case .middle: spare / 2; case .right: spare }
                return ["x": x, "y": whole.height - size.height, "width": min(size.width, whole.width), "height": size.height]
            }
            // Where it is comes first, so that it does not move about for nothing.
            let places = [self.room] + [Place.middle, .left, .right].filter { $0 != self.room }
            let parts = [part(reply, .middle)] + places.map { part(small, $0) }
            guard let busy = await ask("return yonda.busy(parts)", ["parts": parts])?["busy"] as? [Bool], busy.count == parts.count else { return }
            isBusy = busy[0]
            let free = zip(places, busy.dropFirst()).first { !$0.1 }?.0
            if free == nil { isCramped = true }
            room = free ?? .middle
        }
        if isBusyBelow != isBusy { isBusyBelow = isBusy }
        if self.room != room { self.room = room }
    }

    /// The part of the page the reply floats over, open as it is with a question to read; nil
    /// where the page keeps clear of it.
    private var underReply: CGRect? {
        guard let reply else { return nil }
        let (open, height) = (view.open, reply.height - view.covered.bottom)
        guard height > 0 else { return nil }
        return CGRect(x: (open.width - reply.width) / 2, y: open.height - height, width: reply.width, height: height)
    }

    // MARK: Beside another version of it

    /// How far it is scrolled, and what is in it.
    func scrolled() async -> [[String: Any]] { await ask("return yonda.scrolled()")?["places"] as? [[String: Any]] ?? [] }

    /// Scrolls it as far, where it has the same to scroll.
    func scroll(to places: [[String: Any]]) async {
        guard !places.isEmpty else { return }
        if isArriving { restored = places }
        _ = await ask("yonda.scroll(places)", ["places": places])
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

    /// What the page says on its own: where what was pointed at is now, and the marks.
    fileprivate func heard(_ message: [String: Any]) {
        if let chosen = message["chosen"], pointed != nil { view.outline = Self.box(chosen) }
        guard let marks = message["marks"] as? [Any] else { return }
        marking.heard(
            marks.map { mark in
                Self.box(mark).map { Marking.Spot(box: $0, opening: Self.box((mark as? [String: Any])?["open"])) }
            })
    }

    // MARK: The microphone

    /// The person has turned away from it, and it runs on. It is not to hear them any more.
    func stopRecording() { view.web.setMicrophoneCaptureState(.none, completionHandler: nil) }

    /// Whether what it plays is held back. A page that is in no window would be heard with nothing
    /// there to stop it. What it played waits where it was, and does not go on by itself.
    @ObservationIgnored var isSilent = false {
        didSet {
            guard isSilent != oldValue else { return }
            if isSilent { view.web.pauseAllMediaPlayback(completionHandler: nil) }
            view.web.setAllMediaPlaybackSuspended(isSilent, completionHandler: nil)
        }
    }

    /// A page that was allowed to once may begin again without asking.
    func records(_ now: Bool) {
        if now, !view.isInFront { stopRecording() }
    }

    // MARK: What the person saw

    func seen() async -> Seen? {
        guard hasPage, let found = await ask("return yonda.seen()"), let path = found["path"] as? String else { return nil }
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
        guard hasPage, let page = try? await view.web.takeSnapshot(configuration: part) else { return nil }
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
        if let said = message.body as? [String: Any] { page?.heard(said) }
    }
}

extension LivePage: WKNavigationDelegate {
    func webView(_ web: WKWebView, didCommit navigation: WKNavigation!) {
        (problem, isFile, isAwaited) = (nil, false, false)
        (isBusyBelow, isCramped, room) = (false, false, .middle)
        // What was pointed at went with the page it was on.
        view.outline = nil
        marking.began()
    }

    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
        if isArriving {
            isArriving = false
            arrivals += 1
        }
        marking.arrived()
        Task {
            if let restored {
                self.restored = nil
                await scroll(to: restored)
            }
            await measure()
        }
    }

    func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        // Nothing went wrong: what was asked for is a file. The page stays, or `isFile` says so.
        if (error as NSError).domain == Self.webKitErrors, (error as NSError).code == Self.becameADownload {
            isArriving = false
        } else if (error as? URLError)?.code != .cancelled {
            isFile = false
            problem = error.localizedDescription
        }
    }

    /// WebKit's own names for these (WebKitErrorDomain, WebKitErrorFrameLoadInterruptedByPolicyChange)
    /// belong to its older interface.
    private static let (webKitErrors, becameADownload) = ("WebKitErrorDomain", 102)

    /// Links that lead away from the site open in the person's browser; this window is for
    /// the page the call is about.
    func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        if action.shouldPerformDownload { return view.isInFront ? .download : .cancel }
        guard let url = action.request.url, action.targetFrame?.isMainFrame ?? true else { return .allow }
        guard ["http", "https", "mailto"].contains(url.scheme ?? "") else { return .allow }
        if url.host() == site?.host(), url.port == site?.port, action.targetFrame != nil { return .allow }
        if action.navigationType != .linkActivated, action.targetFrame != nil { return .allow }
        openOutside(url)
        return .cancel
    }

    /// Only a page the person has before them saves anything: one out of sight is not to fill
    /// their Downloads folder.
    func webView(_ web: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        let disposition = (response.response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Disposition") ?? ""
        let isFile = disposition.trimmingCharacters(in: .whitespaces).lowercased().hasPrefix("attachment")
        guard isFile || !response.canShowMIMEType else { return .allow }
        // An address that an agent gave, and not something the person pressed in a page: they
        // see that it is a file, and say whether they want it.
        if isAwaited, response.isForMainFrame {
            self.isFile = true
            defer { isWanted = false }
            return isWanted ? .download : .cancel
        }
        return view.isInFront ? .download : .cancel
    }

    func webView(_ web: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) { downloads.take(download) }
    func webView(_ web: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) { downloads.take(download) }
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

    func webView(
        _ web: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin, initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType
    ) async -> WKPermissionDecision {
        PageCapture.decision(for: type, inFront: view.isInFront && view.window?.isKeyWindow == true)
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
