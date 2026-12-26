import AppKit
import Observation
import YondaCore
import YondaSupport

/// One host: what runs there, which windows it has, and what the person does to them. What is
/// shown of a window is in its `RemoteWindow`. Lives on the main thread.
@Observable
public final class Session {
    public typealias Phase = ConnectionPhase

    /// The host as typed: whatever `ssh <host>` takes.
    public var host = ""
    /// The window that is shown in the main window. Its connection is also the one that says
    /// which windows there are, and that closes them.
    @ObservationIgnored private(set) var first: RemoteWindow!

    /// Windows of the host that have a window of their own here, each over a connection of its own.
    private(set) var others: [RemoteWindow] = []
    var all: [RemoteWindow] { [first] + others }

    /// The host's dev servers, reached beside its windows and without them.
    public let servers: HostServers

    /// Connected as soon as either the servers or the windows are: a host that is not sharing
    /// its screen still has pages to show.
    public var phase: Phase {
        if first.phase == .connected || servers.state == .connected { return .connected }
        return first.phase == .connecting || servers.state == .connecting ? .connecting : .idle
    }
    /// Whether something is known of the host that stands: it is connected, or was and is to be
    /// again without anybody doing something.
    var isKnown: Bool { phase == .connected || servers.outage.isOn }
    /// Lasts from the loss of the connection to the windows until they are listed again, or until
    /// it is known that nothing brings it back by itself.
    let windowsOutage = Outage()
    /// What the host calls itself, once connected.
    public var hostname: String? { windowsHostname ?? servers.hostname }
    private var windowsHostname: String?
    /// Why there are no windows to choose from, on a host that is otherwise connected.
    public var windowsProblem: String? {
        guard first.phase == .idle, !windowsOutage.isOn else { return nil }
        // The host is there, so that it cannot be reached would not be true.
        guard windowsObstacle?.cause != .other else { return String(localized: "Its windows are not connected.") }
        return windowsObstacle?.words ?? first.connectionFailure?.message ?? String(localized: "Its windows are not connected.")
    }
    /// What more there is to say of that.
    var windowsObstacle: Obstacle? { first.connectionFailure.flatMap(obstacle(_:)) }
    /// The dev server whose page is shown, in the place of a window.
    public private(set) var shownServer: UInt16?
    /// The window that was shown in the main one when the connection was lost.
    @ObservationIgnored private var interrupted: WindowInfo?
    /// The window to show as soon as the host says which there are.
    @ObservationIgnored private var sought: SoughtWindow?
    /// Goes up with each list of the windows there, which says who has been tried again with it.
    @ObservationIgnored private var listing = 0
    @ObservationIgnored private var hasList = false
    /// Goes up whenever the person types or clicks in a window there, whichever it is.
    @ObservationIgnored var touches = 0 {
        didSet { if touches > oldValue { servers.interacted() } }
    }
    @ObservationIgnored private var uses: UInt64 = 0
    @ObservationIgnored private var placed = 0
    /// Those who have the list kept up to date. The first of them does it.
    @ObservationIgnored private var listers: [UUID] = []
    /// Brings the window of this Mac forward that a window there is shown in.
    @ObservationIgnored var bringsForward: (RemoteWindow) -> Void = { $0.comeForward() }
    /// Connects to a host's windows. Takes its time.
    @ObservationIgnored var reach: @Sendable (String, [String], String?, any WindowObserver) throws -> any WindowConnectionProtocol = {
        try WindowConnection.connect(host: $0, sshArgs: $1, remoteYonda: $2, observer: $3)
    }
    /// Called when a window there is to be shown in place of whatever is.
    @ObservationIgnored var turnsThere: () -> Void = {}
    /// Told which Mac the person has turned to, or nil when they have left it.
    @ObservationIgnored var turnsTo: (String?) -> Void = { _ in }
    /// Told what is running there each time it says so, or nil once that is not known.
    @ObservationIgnored var serving: ([DevServer]?) -> Void = { _ in }
    public internal(set) var problem: String? {
        get {
            if case .failed = servers.state { return first.notice ?? obstacle?.words }
            return first.problem
        }
        set { first.problem = newValue }
    }
    /// During an outage those there were before it.
    public internal(set) var windows: [WindowInfo] = []
    /// Whether the other Mac's screen is locked, as far as it says.
    private(set) var isLocked = false
    /// The notice that says so, while there may be one: the name in it may change.
    @ObservationIgnored private var lockNotice: String?
    /// The same for the one that no more windows can be open.
    @ObservationIgnored private var fullNotice: String?
    var lockedNote: String { String(localized: "\(hostLabel) is locked. Its windows can be used once it is unlocked.") }
    /// What the person chose, here and for every other Mac.
    private(set) var playsSound: Bool
    private static let playsSoundKey = "playsSound"
    public private(set) var recentHosts: [String] = []

    /// What is done to the servers and windows there.
    let managing = Deeds()

    @ObservationIgnored let clipboard: SharedClipboard
    @ObservationIgnored private let soundDefaults: UserDefaults
    /// What a window of its own plays its sound with.
    @ObservationIgnored private let anotherPlayer: () -> SoundPlaying
    @ObservationIgnored let sshArgs: [String]
    @ObservationIgnored let remoteYonda: String?
    @ObservationIgnored private let remembersHosts: Bool

    /// `--ssh-arg <arg>` (repeatable) and `--remote-yonda <path>` change how the host is
    /// reached; `--host <host>` names one to use without remembering it.
    public convenience init(arguments: Arguments = Arguments()) {
        self.init(arguments: arguments, servers: HostServers(), clipboard: SharedClipboard(), player: SoundPlayer())
    }

    init(
        arguments: Arguments, servers: HostServers, clipboard: SharedClipboard, player: SoundPlaying,
        soundDefaults: UserDefaults = .standard, anotherPlayer: @escaping () -> SoundPlaying = { SoundPlayer() }
    ) {
        self.servers = servers
        self.clipboard = clipboard
        self.soundDefaults = soundDefaults
        self.anotherPlayer = anotherPlayer
        playsSound = soundDefaults.object(forKey: Self.playsSoundKey) as? Bool ?? true
        sshArgs = arguments.values("--ssh-arg")
        remoteYonda = arguments.value("--remote-yonda")
        remembersHosts = arguments.value("--host") == nil
        let recent = remembersHosts ? UserDefaults.standard.stringArray(forKey: "recentHosts") ?? [] : []
        recentHosts = recent
        host = arguments.value("--host") ?? recent.first ?? ""
        first = RemoteWindow(of: self, player: player)
        servers.onConnected = { [weak self] in self?.serversConnected() }
        servers.onEnded = { [weak self] in self?.windowsStayAway() }
        windowsOutage.missed = { [weak self] in self?.windowsStayAway() }
        servers.onServing = { [weak self] in
            self?.managing.serving($0)
            self?.serving($0)
        }
        managing.name = { [weak self] in self?.hostLabel ?? "" }
        managing.stop = { [servers] in try await servers.stop($0, forced: $1) }
        managing.isReached = { [servers] in servers.state == .connected && !servers.outage.isOn }
        managing.isCarrying = { [weak self] in self.map { $0.first.silentSeconds == nil && !$0.windowsOutage.isOn } ?? false }
        managing.act = { [weak self] window, act, sure in
            guard let self else { throw Deeds.NotReached() }
            try first.act(window, act, sure: sure)
        }
        managing.shown = { [weak self] in Set(self?.all.compactMap(\.selection) ?? []) }
        managing.before = { [weak self] in self?.first.selection }
        managing.open = { [weak self] in self?.follow($0) }
        managing.list = { [weak self] in self?.refresh() }
    }

    /// The host's own name if it gave one, otherwise what was typed. That it is on the local
    /// network is not part of its name.
    public var hostLabel: String {
        let name = hostname ?? host
        return name.hasSuffix(".local") ? String(name.dropLast(6)) : name
    }

    public func connect(to host: String) {
        self.host = host
        connect()
    }

    public func connect() {
        interrupted = nil
        windowsOutage.end()
        first.letGoOfLost()
        managing.forget()
        guard let listener = first.beginConnection() else { return }
        for other in others where other.host != host { end(other) }
        turnsTo(host)
        servers.connect(host: host, sshArgs: sshArgs, remoteYonda: remoteYonda, isKnown: recentHosts.contains(host))
        first.connect(listener)
    }

    /// Tries the windows again, on a host that is connected without them.
    public func retryWindows() {
        guard first.phase == .idle, let listener = first.beginConnection() else { return }
        first.connect(listener)
    }

    /// Connects again to the host this was connected to when the app last quit.
    public func restore() {
        guard remembersHosts, let host = UserDefaults.standard.string(forKey: Self.connectedKey) else { return }
        connect(to: host)
    }

    private static let connectedKey = "connectedHost"

    /// The servers answered. After a lost connection that means the windows can be had again
    /// too, and the one that was shown is asked for once they are listed.
    private func serversConnected() {
        remember(host)
        // Its ssh can take minutes to notice what the servers' has already recovered from.
        if first.silentSeconds != nil { first.disconnected(failure: ConnectionFailure(kind: .transport, message: String(localized: "The connection was lost."))) }
        for other in others where other.silentSeconds != nil {
            other.disconnected(failure: ConnectionFailure(kind: .transport, message: String(localized: "The connection was lost.")))
        }
        if first.connectionFailure?.kind != .refused { retryWindows() } else { windowsStayAway() }
    }

    /// `andWait` when the app is about to quit.
    public func disconnect(andWait: Bool = false) {
        if remembersHosts, !andWait { UserDefaults.standard.removeObject(forKey: Self.connectedKey) }
        interrupted = nil
        sought = nil
        shownServer = nil
        windowsOutage.end()
        first.letGoOfLost()
        managing.forget()
        servers.disconnect(andWait: andWait)
        others.forEach(end)
        first.disconnect()
        turnsTo(nil)
    }

    func listed(_ windows: [WindowInfo]) {
        windowsOutage.end()
        self.windows = windows
        (listing, hasList) = (listing + 1, true)
        managing.listed(windows)
        for window in all { window.isStillThere(among: windows) }
        for other in others { other.see(windows) }
        if let sought {
            self.sought = nil
            interrupted = nil
            if let found = sought.among(windows, open: others.compactMap(\.subject)) {
                open(found.id)
                noteLocked()
            } else {
                problem = String(localized: "\(sought.name) has no window on \(hostLabel) that can be shown.")
            }
            first.dropUnlessAsked()
        }
        bringBack()
    }

    /// Opens again what was shown when the connection was lost, one after the other. The one used
    /// last comes last, since each comes to the front on the other Mac.
    func bringBack() {
        guard hasList, !others.contains(where: \.isComingBack) else { return }
        let next = others.filter { $0.isLost && $0.triedWith != listing }.min { $0.lastUsed < $1.lastUsed }
        if let interrupted, next.map({ first.lastUsed < $0.lastUsed }) ?? true {
            self.interrupted = nil
            if let id = sameWindow(before: interrupted, now: windows), let now = windows.first(where: { $0.id == id }) {
                first.find(now)
                open(id)
                noteLocked()
                first.dropUnlessAsked()
            } else {
                first.isNotThere()
            }
        }
        next?.comeBack(among: windows, listed: listing)
    }

    /// Whether a window whose connection was lost comes back without anybody doing something.
    var canReturn: Bool { phase != .idle && (servers.state != .connected || first.phase != .idle || windowsOutage.isOn) }

    /// Said each time the windows are listed. Over a window that is shown it is noted once, and
    /// that is taken back when it is no longer so.
    func locked(_ isLocked: Bool) {
        guard isLocked != self.isLocked else { return }
        self.isLocked = isLocked
        if isLocked { noteLocked() } else { takeBackLocked() }
    }

    private func takeBackLocked() {
        if lockNotice != nil, first.notice == lockNotice { first.notice = nil }
        lockNotice = nil
    }

    /// For somebody who does not have the list of windows before them, where it says so.
    private func noteLocked() {
        guard isLocked, first.selection != nil else { return }
        lockNotice = lockedNote
        problem = lockNotice
    }

    /// Its first window is connected.
    func windowsConnected(hostname: String?) {
        windowsHostname = hostname
        remember(host)
    }

    /// The connection of the first window has ended. The servers have their own, and stay.
    func windowsLost(showing window: WindowInfo?, failed: Bool, wasConnected: Bool) {
        interrupted = failed ? window ?? interrupted : nil
        sought = nil
        // The servers may be about to hear that the host is out of reach, and connect again.
        if failed, wasConnected, [.connecting, .connected].contains(servers.state) { windowsOutage.begin() }
    }

    /// There was no connection to be had for the first window.
    func windowsRefused() { sought = nil }

    /// The connection of the first window has ended, or a new one takes its place. What was known
    /// of the windows goes with it, unless that is to be made again by itself.
    func forgetWindows() {
        clipboard.forget()
        takeBackLocked()
        hasList = false
        managing.forgetWindows()
        if !windowsOutage.isOn { dropWindows() }
    }

    private func dropWindows() {
        windowsHostname = nil
        isLocked = false
        windows = []
    }

    /// Looks whether the connection to the windows is still to come back by itself. It is made
    /// once each time the servers have theirs, which end with it if it was the network.
    func windowsStayAway() {
        guard windowsOutage.isOn, first.phase == .idle, servers.state != .connecting else { return }
        if servers.state == .connected, !windowsOutage.isMissed { return }
        windowsOutage.end()
        dropWindows()
        first.letGoOfLost()
    }

    public func refresh() { first.list() }

    /// Keeps the list current for as long as somebody has a window there before them. Several that
    /// do share one.
    @MainActor func keepListed() async {
        let me = UUID()
        listers.append(me)
        defer { listers.removeAll { $0 == me } }
        while phase == .connected, !Task.isCancelled {
            try? await Task.sleep(for: .seconds(5))
            if listers.first == me { refresh() }
        }
    }

    /// Shows a window of the host in the main window, or brings its own forward if it has one.
    public func open(_ window: UInt32) {
        guard !windowsOutage.isOn else { return }
        if let other = apart(window) { return bringsForward(other) }
        // One that is shown gives way to it.
        if first.selection == nil, !first.isLost, isFull() { return problem = fullNote }
        if first.open(window) { shownServer = nil }
    }

    // MARK: Windows of their own

    /// The window of its own that a window there has, if it has one.
    func apart(_ window: UInt32) -> RemoteWindow? { others.first { $0.subject?.id == window && !$0.isGone } }
    func other(at place: WindowPlace) -> RemoteWindow? { others.first { $0.place == .window(place) } }

    /// Whether no more can be open beside those that are. One that the main window is leaving may
    /// still be shown there for a moment.
    private func isFull(without left: UInt32? = nil) -> Bool {
        let inMain = first.isLost || first.selection.map { $0 != left } ?? false
        return others.count(where: \.isWanted) + (inMain ? 1 : 0) >= Int(mostWindows())
    }
    /// Pages in windows of their own do not count, so it says whose windows it means.
    private var fullNote: String {
        let note = String(localized: "Two windows of \(hostLabel) are open. Close one to open another.")
        fullNotice = note
        return note
    }

    /// It is true until one is closed.
    private func takeBackFull() {
        guard let fullNotice, !isFull() else { return }
        for window in all where window.notice == fullNotice { window.isFullNoLonger() }
        self.fullNotice = nil
    }

    /// Gives a window there one of its own, for which one is to be opened here, or finds the one
    /// it has. Nil if there are too many already, which is said.
    func turnOut(_ window: WindowInfo) -> WindowPlace? {
        guard !windowsOutage.isOn else { return nil }
        if let other = apart(window.id), case .window(let place) = other.place { return place }
        guard !isFull(without: window.id) else {
            problem = fullNote
            return nil
        }
        // The main window lets go of it first.
        if first.selection == window.id { leave() }
        placed += 1
        let place = WindowPlace(host: host, number: placed)
        let other = RemoteWindow(of: self, player: anotherPlayer(), place: .window(place), subject: window)
        uses += 1
        other.lastUsed = uses
        others.append(other)
        other.start()
        tune()
        return place
    }

    /// After it could not be opened, or its connection could not be made again.
    func tryAgain(_ other: RemoteWindow) {
        if other.isLost {
            if phase == .idle { connect() } else { retryWindows() }
        } else if !isFull() {
            other.start()
            tune()
        } else {
            other.isFull(fullNote)
        }
    }

    /// Its window here is closed, or is to be. The window there stays.
    func end(_ other: RemoteWindow) {
        others.removeAll { $0 === other }
        other.disconnect()
        tune()
    }

    /// Closes a window of its own, and leads home in the main one.
    func stopViewing(_ window: RemoteWindow) {
        if window === first { first.closeWindow() } else { end(window) }
    }

    /// The person has turned to this window.
    func used(_ place: ViewerPlace) {
        guard let window = all.first(where: { $0.place == place }) else { return }
        uses += 1
        window.lastUsed = uses
        tune()
    }

    /// Only visible streams on this viewer's connection to this host compete. A lost
    /// or covered window keeps its place in the focus order until it comes back.
    func shareBandwidth(opening: RemoteWindow? = nil) {
        let visible = all.filter { $0.hasVisibleStream || ($0 === opening && !$0.unseen.isResting) }
        let front = visible.max { $0.lastUsed < $1.lastUsed }
        let stats = front?.stats
        for window in all {
            if window !== front, visible.contains(where: { $0 === window }) {
                window.limitBackground(to: backgroundBitrate(
                    target: UInt32(clamping: stats?.bitsPerSecond ?? 0),
                    sent: UInt32(clamping: stats?.sentBitsPerSecond ?? 0),
                    delayMs: UInt32(clamping: stats?.delayMilliseconds ?? 0)))
            } else {
                window.limitBackground(to: nil)
            }
        }
    }

    /// Has each window heard that is to be, now that another is open or was used last.
    func tune() {
        shareBandwidth()
        let open = all.filter(\.isWanted).compactMap { window in
            window.shownWindowInfo.map { (window, OpenWindow(window: $0, lastUsed: window.lastUsed)) }
        }
        let heard = Set(heardFrom(open: open.map(\.1)))
        for window in all {
            window.isHeard = open.first { $0.0 === window }.map { heard.contains($0.1.window.id) } ?? true
        }
        takeBackFull()
    }

    // MARK: What is asked for elsewhere

    /// Shows a window of an application there. The windows known here may be those of a while
    /// ago: nobody asks for them while Yonda is in the background. Returns whether it is to be in
    /// the main window.
    @discardableResult
    func seek(_ window: SoughtWindow) -> Bool {
        guard phase == .connected else { return true }
        let here = others.filter { $0.standing == .shown }.sorted { $0.lastUsed > $1.lastUsed }
        if let other = here.first(where: { $0.subject.map(window.isSurely) ?? false }) {
            bringsForward(other)
            return false
        }
        shownServer = nil
        turnsThere()
        sought = window
        if first.phase == .idle { retryWindows() } else { refresh() }
        return true
    }

    /// Shows a window that something was said about, in place of whatever is shown.
    private func follow(_ window: WindowInfo) {
        if let other = apart(window.id) { return bringsForward(other) }
        turnsThere()
        open(window.id)
    }

    /// What came of closing a window there or quitting its application. The picture of one that
    /// is gone has nothing more to show.
    func acted(window: UInt32, what: String, came: ActCame, message: String?) {
        let quitting = all.filter { $0.openWindowInfo.map { managing.act(on: $0) == .quit } ?? false }
        let isGone = managing.answered(window: window, what: what, came: came, message: message)
        for shown in all where isGone && shown.selection == window || came == .done && quitting.contains(where: { $0 === shown }) {
            shown.closedThere = shown.openWindow
            // Another window of the application ends by itself, unless it is of a second copy of
            // it, which runs on. The two cannot be told apart here.
            guard isGone, shown.selection == window else { continue }
            if shown === first { first.closeWindow() } else { end(shown) }
        }
    }

    /// The application whose window there the person is working in.
    var applicationInHand: String? {
        all.first { $0.video.window?.isKeyWindow == true }?.openWindowInfo?.bundle
    }

    /// Shows the page of a server. What is on the screen there is not needed meanwhile.
    public func show(server port: UInt16) {
        if first.isInUse { first.closeWindow() }
        interrupted = nil
        shownServer = port
    }

    /// The person has a page of this Mac before them. A window that is still to be shown, again
    /// or for the first time, would open behind it, where it could only be heard.
    func turnedToPageHere() {
        sought = nil
        forgetInterrupted()
    }

    /// The main window was closed. A window that is still to be shown would be sent to nobody.
    func mainClosed() {
        turnedToPageHere()
        first.closeWindow()
    }

    /// The person has gone on to something else, and what was lost is not to come back.
    func forgetInterrupted() {
        interrupted = nil
        first.letGoOfLost()
    }

    /// Shows neither a page nor a window, and stays connected.
    func leave() {
        if first.isInUse { first.closeWindow() }
        shownServer = nil
    }

    /// Remembered. Without it the other Mac does not send any, so it costs nothing.
    func play(sound: Bool) {
        playsSound = sound
        soundDefaults.set(sound, forKey: Self.playsSoundKey)
        all.forEach { $0.hear() }
    }

    public func dismissProblem() {
        problem = nil
    }

    public func forget(_ host: String) {
        recentHosts.removeAll { $0 == host }
        UserDefaults.standard.set(recentHosts, forKey: "recentHosts")
    }

    private func remember(_ host: String) {
        guard remembersHosts else { return }
        recentHosts.removeAll { $0 == host }
        recentHosts.insert(host, at: 0)
        recentHosts = Array(recentHosts.prefix(6))
        UserDefaults.standard.set(recentHosts, forKey: "recentHosts")
        UserDefaults.standard.set(host, forKey: Self.connectedKey)
    }
}

/// A window that is known only by its application.
struct SoughtWindow: Equatable {
    var name: String
    var bundle: String?
    /// The project that is worked on in it, which many a title begins with.
    var project: String?

    /// One of those that are `open` in a window of their own is as good as any, where nothing tells
    /// them apart.
    func among(_ windows: [WindowInfo], open: [WindowInfo] = []) -> WindowInfo? {
        let own = windows.filter(isOfIt)
        return own.first(where: isOfTheProject) ?? own.first { window in open.contains { $0.id == window.id } } ?? own.first
    }

    /// Whether it is this one, without a look at the others.
    func isSurely(_ window: WindowInfo) -> Bool { isOfIt(window) && (project == nil || isOfTheProject(window)) }

    private func isOfIt(_ window: WindowInfo) -> Bool {
        guard window.kind == .window else { return false }
        if let bundle, let of = window.bundle { return of == bundle }
        return window.app.caseInsensitiveCompare(name) == .orderedSame || window.bundle == name
    }

    private func isOfTheProject(_ window: WindowInfo) -> Bool {
        project.map { window.title.localizedCaseInsensitiveContains($0) } ?? false
    }
}
