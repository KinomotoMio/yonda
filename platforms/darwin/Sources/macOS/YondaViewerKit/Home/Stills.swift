import AppKit
import Observation
import WebKit
import YondaCore

/// Small pictures of the pages that are running, for the person to choose from.
///
/// A page is loaded to be photographed, one at a time and out of sight, signed in to nothing
/// and with no sound: when it is new here, and when the person comes back to the window after
/// a while. A page the person has been in is kept as they left it instead.
@MainActor
@Observable
final class Stills {
    enum Still: Equatable {
        case picture(NSImage)
        /// Something answers there, and it is not a page: an API, or an error.
        case notAPage
    }

    /// A page and where it was found: another way to it may show something else.
    struct Place: Hashable {
        let page: PageKey
        let address: URL
    }

    private(set) var stills: [Place: Still] = [:]
    /// The pages the person has been in.
    @ObservationIgnored private var visited: Set<Place> = []
    @ObservationIgnored private let photograph: @MainActor (URL) async -> Still?
    @ObservationIgnored private var taken: [Place: Date] = [:]
    @ObservationIgnored private var wanted: [Place] = []
    @ObservationIgnored private var work: Task<Void, Never>?

    static let size = CGSize(width: 1280, height: 800)
    /// Nil when nothing answered in time or the page stayed empty.
    static func photograph(_ page: URL) async -> Still? { await Photographer().still(of: page) }

    init(photograph: @escaping @MainActor (URL) async -> Still? = Stills.photograph) {
        self.photograph = photograph
    }

    /// Sees to it that there is a picture of each, no older than `age`.
    func want(_ pages: [Place], age: TimeInterval = 60) {
        wanted = pages.filter { page in
            !visited.contains(page) && taken[page].map { -$0.timeIntervalSinceNow > age } ?? true
        }
        guard work == nil, !wanted.isEmpty else { return }
        work = Task { [weak self] in
            while let self, let page = self.wanted.first, !Task.isCancelled {
                self.wanted.removeFirst()
                self.taken[page] = .now
                // It may be gone by then, and something else be served there.
                if let still = await self.photograph(page.address), !self.visited.contains(page), self.taken[page] != nil {
                    self.stills[page] = still
                }
            }
            self?.work = nil
        }
    }

    func rest() { wanted = [] }

    /// The person leaves `page`, and `picture` is how it looks then.
    func keep(_ page: Place, picture: () async -> NSImage?) async {
        visited.insert(page)
        if let picture = await picture(), visited.contains(page) { stills[page] = .picture(picture) }
    }

    /// How a page looked last, wherever it was found then.
    func last(of page: PageKey) -> Still? { stills.first { $0.key.page == page }?.value }

    /// What was known of these pages is over.
    func drop(where isGone: (PageKey) -> Bool) {
        if stills.contains(where: { isGone($0.key.page) }) { stills = stills.filter { !isGone($0.key.page) } }
        visited = visited.filter { !isGone($0.page) }
        taken = taken.filter { !isGone($0.key.page) }
        wanted.removeAll { isGone($0.page) }
    }

    /// What a picture of a page has on it.
    enum Content {
        case something
        /// One colour, which somebody chose: that may be all there is to it.
        case aColour
        /// White, black or a grey: how a page looks before it draws itself.
        case nothing
    }

    /// It is made small first, in which even a line of text leaves a trace.
    nonisolated static func content(of picture: NSImage) -> Content {
        let (width, height) = (96, 60)
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        let isDrawn = pixels.withUnsafeMutableBytes { bytes in
            guard let whole = picture.cgImage(forProposedRect: nil, context: nil, hints: nil),
                let context = CGContext(
                    data: bytes.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                    space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            context.interpolationQuality = .high
            context.draw(whole, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        guard isDrawn else { return .nothing }
        for channel in 0..<3 {
            let values = stride(from: channel, to: pixels.count, by: 4).lazy.map { pixels[$0] }
            if (values.max() ?? 0) - (values.min() ?? 0) > 3 { return .something }
        }
        let first = pixels[0..<3]
        return (first.max() ?? 0) - (first.min() ?? 0) > 40 ? .aColour : .nothing
    }
}

/// Loads one page and takes its picture.
@MainActor
final class Photographer: NSObject, WKNavigationDelegate, WKUIDelegate {
    let web: WKWebView
    private var ended: CheckedContinuation<Bool, Never>?
    private var isAPage = true

    override init() {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        configuration.mediaTypesRequiringUserActionForPlayback = .all
        web = WKWebView(frame: CGRect(origin: .zero, size: Stills.size), configuration: configuration)
        super.init()
        web.navigationDelegate = self
        web.uiDelegate = self
        web.appearance = NSApp?.effectiveAppearance
    }

    /// Nil when nothing answered in time or the page stayed empty, which may be different the
    /// next time.
    func still(of page: URL) async -> Stills.Still? {
        let limit = Task { [weak self] in
            try? await Task.sleep(for: .seconds(8))
            self?.end(false)
        }
        defer {
            limit.cancel()
            web.stopLoading()
        }
        let loaded = await withCheckedContinuation { ended in
            self.ended = ended
            web.load(URLRequest(url: page, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 8))
        }
        guard isAPage else { return .notAPage }
        guard loaded else { return nil }
        return await drawn().map { .picture($0) }
    }

    /// The page's picture once there is something on it. Most pages draw themselves only
    /// after they have loaded, and from the other Mac that takes as long as the way there
    /// does: a page photographed too early is an empty one. Nil if nothing comes.
    private func drawn() async -> NSImage? {
        let small = WKSnapshotConfiguration()
        small.snapshotWidth = 960
        var last: NSImage?
        for wait in Self.waits {
            try? await Task.sleep(for: wait)
            guard let picture = try? await web.takeSnapshot(configuration: small) else { continue }
            switch Stills.content(of: picture) {
            case .something: return picture
            case .aColour: last = picture
            case .nothing: last = nil
            }
        }
        return last
    }

    private static let waits: [Duration] = [.milliseconds(700), .milliseconds(800), .milliseconds(1500), .seconds(3)]

    private func end(_ loaded: Bool) {
        ended?.resume(returning: loaded)
        ended = nil
    }

    func webView(_ web: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        guard response.isForMainFrame else { return .allow }
        let status = (response.response as? HTTPURLResponse)?.statusCode ?? 200
        isAPage = response.response.mimeType == "text/html" && status < 400
        return isAPage ? .allow : .cancel
    }

    /// Nobody opened this page, so nobody is asked for anything on its behalf.
    func webView(
        _ web: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin, initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType
    ) async -> WKPermissionDecision { .deny }

    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) { end(true) }
    func webView(_ web: WKWebView, didFail navigation: WKNavigation!, withError error: any Error) { end(false) }
    func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: any Error) { end(false) }
}

/// What is running on this Mac, looked at while the person has it before them.
@MainActor
@Observable
final class ServersHere {
    /// Nil until it has been looked at, which may find nothing.
    private(set) var running: [DevServer]?
    @ObservationIgnored private var looked: ContinuousClock.Instant?
    @ObservationIgnored private let list: @Sendable () -> [DevServer]
    /// What is done to them.
    let managing = Deeds()
    /// Told what is running each time it was looked at.
    @ObservationIgnored var serving: ([DevServer]) -> Void = { _ in }

    typealias Stop = @Sendable (DevServer, _ forced: Bool) throws -> Stopped

    init(
        list: @escaping @Sendable () -> [DevServer] = { serversHere() },
        stop: @escaping Stop = { try stopServerHere(port: $0.port, pid: $0.pid, started: $0.started ?? 0, forced: $1) }
    ) {
        self.list = list
        managing.name = { String(localized: "this Mac") }
        managing.stop = { server, forced in try await HostServers.waiting { try stop(server, forced) } }
        managing.look = { [weak self] in await self?.look() }
    }

    /// Looks again and again until it is cancelled. Several windows that do share what is found,
    /// so that this Mac is not looked through once for each.
    func watch(every pause: Duration) async {
        while !Task.isCancelled {
            if looked.map({ $0.duration(to: .now) > pause * 0.9 }) ?? true { await look() }
            try? await Task.sleep(for: pause)
        }
    }

    func look() async {
        looked = .now
        let list = list
        let found = await Task.detached { list() }.value
        if found != running { running = found }
        managing.serving(found)
        serving(found)
    }
}
