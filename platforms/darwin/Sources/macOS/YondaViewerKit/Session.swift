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

    /// The host's dev servers, reached beside its windows and without them.
    public let servers: HostServers

    /// Connected as soon as either the servers or the windows are: a host that is not sharing
    /// its screen still has pages to show.
    public var phase: Phase {
        if first.phase == .connected || servers.state == .connected { return .connected }
        return first.phase == .connecting || servers.state == .connecting ? .connecting : .idle
    }
    /// What the host calls itself, once connected.
    public var hostname: String? { windowsHostname ?? servers.hostname }
    private var windowsHostname: String?
    /// Why there are no windows to choose from, on a host that is otherwise connected.
    public var windowsProblem: String? {
        first.phase == .idle ? first.connectionFailure?.message ?? String(localized: "Its windows are not connected.") : nil
    }
    /// The dev server whose page is shown, in the place of a window.
    public private(set) var shownServer: UInt16?
    /// The window that was shown when the connection was lost.
    @ObservationIgnored private var interrupted: UInt32?
    /// The window to show as soon as the host says which there are.
    @ObservationIgnored private var sought: SoughtWindow?
    /// Called when a window there is to be shown in place of whatever is.
    @ObservationIgnored var turnsThere: () -> Void = {}
    /// Told which Mac the person has turned to, or nil when they have left it.
    @ObservationIgnored var turnsTo: (String?) -> Void = { _ in }
    /// Told what is running there each time it says so, or nil once that is not known.
    @ObservationIgnored var serving: ([DevServer]?) -> Void = { _ in }
    public internal(set) var problem: String? {
        get {
            if case .failed(let reason) = servers.state { return first.problem ?? reason }
            return first.problem
        }
        set { first.problem = newValue }
    }
    public internal(set) var windows: [WindowInfo] = []
    /// Whether the other Mac's screen is locked, as far as it says.
    private(set) var isLocked = false
    /// The notice that says so, while there may be one: the name in it may change.
    @ObservationIgnored private var lockNotice: String?
    var lockedNote: String { String(localized: "\(hostLabel) is locked. Its windows can be used once it is unlocked.") }
    /// What the person chose, here and for every other Mac.
    private(set) var playsSound: Bool
    private static let playsSoundKey = "playsSound"
    public private(set) var recentHosts: [String] = []

    /// What is done to the servers and windows there.
    let managing = Deeds()

    @ObservationIgnored let clipboard: SharedClipboard
    @ObservationIgnored private let soundDefaults: UserDefaults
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
        soundDefaults: UserDefaults = .standard
    ) {
        self.servers = servers
        self.clipboard = clipboard
        self.soundDefaults = soundDefaults
        playsSound = soundDefaults.object(forKey: Self.playsSoundKey) as? Bool ?? true
        sshArgs = arguments.values("--ssh-arg")
        remoteYonda = arguments.value("--remote-yonda")
        remembersHosts = arguments.value("--host") == nil
        let recent = remembersHosts ? UserDefaults.standard.stringArray(forKey: "recentHosts") ?? [] : []
        recentHosts = recent
        host = arguments.value("--host") ?? recent.first ?? ""
        first = RemoteWindow(of: self, player: player)
        servers.onConnected = { [weak self] in self?.serversConnected() }
        servers.onServing = { [weak self] in
            self?.managing.serving($0)
            self?.serving($0)
        }
        managing.name = { [weak self] in self?.hostLabel ?? "" }
        managing.stop = { [servers] in try await servers.stop($0, forced: $1) }
        managing.isReached = { [servers] in servers.state == .connected }
        managing.isCarrying = { [weak self] in self?.first.silentSeconds == nil }
        managing.act = { [weak self] window, act, sure in
            guard let self else { throw Deeds.NotReached() }
            try first.act(window, act, sure: sure)
        }
        managing.shown = { [weak self] in self?.first.selection }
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
        managing.forget()
        guard let listener = first.beginConnection() else { return }
        turnsTo(host)
        servers.connect(host: host, sshArgs: sshArgs, remoteYonda: remoteYonda)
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
        if first.connectionFailure?.kind != .refused { retryWindows() }
    }

    /// `andWait` when the app is about to quit.
    public func disconnect(andWait: Bool = false) {
        if remembersHosts, !andWait { UserDefaults.standard.removeObject(forKey: Self.connectedKey) }
        interrupted = nil
        sought = nil
        shownServer = nil
        managing.forget()
        servers.disconnect(andWait: andWait)
        first.disconnect()
        turnsTo(nil)
    }

    func listed(_ windows: [WindowInfo]) {
        self.windows = windows
        managing.listed(windows)
        if let sought {
            self.sought = nil
            interrupted = nil
            if let found = sought.among(windows) {
                open(found.id)
                noteLocked()
            } else {
                problem = String(localized: "\(sought.name) has no window on \(hostLabel) that can be shown.")
            }
            return
        }
        guard let interrupted else { return }
        self.interrupted = nil
        if windows.contains(where: { $0.id == interrupted }) {
            open(interrupted)
            noteLocked()
        }
    }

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
    func windowsLost(showing window: UInt32?, failed: Bool) {
        interrupted = failed ? window ?? interrupted : nil
        sought = nil
    }

    /// There was no connection to be had for the first window.
    func windowsRefused() { sought = nil }

    /// Nothing is known of its windows without the connection of the first.
    func forgetWindows() {
        windowsHostname = nil
        clipboard.forget()
        isLocked = false
        takeBackLocked()
        windows = []
        managing.forgetWindows()
    }

    public func refresh() { first.list() }

    /// Shows a window of the host in the main window.
    public func open(_ window: UInt32) {
        if first.open(window) { shownServer = nil }
    }

    /// Shows a window of an application there. The windows known here may be those of a while
    /// ago: nobody asks for them while Yonda is in the background.
    func seek(_ window: SoughtWindow) {
        guard phase == .connected else { return }
        shownServer = nil
        turnsThere()
        sought = window
        if first.phase == .idle { retryWindows() } else { refresh() }
    }

    /// Shows a window that something was said about, in place of whatever is shown.
    private func follow(_ window: WindowInfo) {
        turnsThere()
        open(window.id)
    }

    /// What came of closing a window there or quitting its application. The picture of one that
    /// is gone has nothing more to show.
    func acted(window: UInt32, what: String, came: ActCame, message: String?) {
        let isQuit = first.openWindowInfo.map { managing.act(on: $0) == .quit } ?? false
        let isShown = managing.answered(window: window, what: what, came: came, message: message)
        guard isShown || (isQuit && came == .done) else { return }
        first.closedThere = first.openWindow
        // Another window of the application ends by itself, unless it is of a second copy of it,
        // which runs on. The two cannot be told apart here.
        if isShown { first.closeWindow() }
    }

    /// The application whose window there the person is working in.
    var applicationInHand: String? {
        first.video.window?.isKeyWindow == true ? first.openWindowInfo?.bundle : nil
    }

    /// Shows the page of a server. What is on the screen there is not needed meanwhile.
    public func show(server port: UInt16) {
        if first.selection != nil { first.closeWindow() }
        shownServer = port
    }

    /// The person has a page of this Mac before them. A window that is still to be shown, again
    /// or for the first time, would open behind it, where it could only be heard.
    func turnedToPageHere() {
        interrupted = nil
        sought = nil
    }

    /// Shows neither a page nor a window, and stays connected.
    func leave() {
        if first.selection != nil { first.closeWindow() }
        shownServer = nil
    }

    /// Remembered. Without it the other Mac does not send any, so it costs nothing.
    func play(sound: Bool) {
        playsSound = sound
        soundDefaults.set(sound, forKey: Self.playsSoundKey)
        first.hear(sound)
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

    func among(_ windows: [WindowInfo]) -> WindowInfo? {
        let own = windows.filter { window in
            guard window.kind == .window else { return false }
            if let bundle, let of = window.bundle { return of == bundle }
            return window.app.caseInsensitiveCompare(name) == .orderedSame || window.bundle == name
        }
        return own.first { window in project.map { window.title.localizedCaseInsensitiveContains($0) } ?? false } ?? own.first
    }
}
