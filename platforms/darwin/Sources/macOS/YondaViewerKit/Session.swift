import AppKit
import Observation
import YondaCore
import YondaSupport

/// The connection to one host and everything the viewer shows of it. Lives on the main thread.
@Observable
public final class Session {
    public typealias Phase = ConnectionPhase
    private var viewer = initialViewerState()

    /// The host as typed: whatever `ssh <host>` takes.
    public var host = ""
    /// Text waiting to be sent as text rather than as keys.
    public var typed = ""

    /// The host's dev servers, reached beside its windows and without them.
    public let servers: HostServers

    /// Connected as soon as either the servers or the windows are: a host that is not sharing
    /// its screen still has pages to show.
    public var phase: Phase {
        if viewer.phase == .connected || servers.state == .connected { return .connected }
        return viewer.phase == .connecting || servers.state == .connecting ? .connecting : .idle
    }
    /// What the host calls itself, once connected.
    public var hostname: String? { windowsHostname ?? servers.hostname }
    private var windowsHostname: String?
    /// Why there are no windows to choose from, on a host that is otherwise connected.
    public var windowsProblem: String? {
        viewer.phase == .idle ? connectionFailure?.message ?? String(localized: "Its windows are not connected.") : nil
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
    /// Keep the cause of a lost connection separate from its display text.
    public private(set) var connectionFailure: ConnectionFailure?
    /// Something that went wrong while the connection stays usable.
    private(set) var notice: String?
    public internal(set) var problem: String? {
        get {
            if case .failed(let reason) = servers.state { return connectionFailure?.message ?? notice ?? reason }
            return connectionFailure?.message ?? notice
        }
        set {
            connectionFailure = nil
            notice = newValue
        }
    }
    public internal(set) var windows: [WindowInfo] = []
    /// Whether the other Mac's screen is locked, as far as it says.
    private(set) var isLocked = false
    /// The notice that says so, while there may be one: the name in it may change.
    @ObservationIgnored private var lockNotice: String?
    var lockedNote: String { String(localized: "\(hostLabel) is locked. Its windows can be used once it is unlocked.") }
    /// The window being shown, and the one asked for but not yet shown.
    public var openWindow: UInt32? { viewer.openWindow }
    public var opening: UInt32? { viewer.opening }
    var selection: UInt32? { viewerSelection(state: viewer) }
    public private(set) var pictureSize: CGSize?
    /// The picture's upper edge, to go on behind what is above it.
    private(set) var pictureEdge: PictureEdge?
    /// How the stream is doing, as the host last reported it.
    public internal(set) var stats: StreamStats?
    /// What there is to hear of the other Mac: unknown from one that does not say.
    enum Sound: Equatable {
        case unknown, on, off
        case impossible(String)
    }
    var sound: Sound {
        guard hasSoundAnswer else { return .unknown }
        if let soundProblem { return .impossible(soundProblem) }
        return playsSound ? .on : .off
    }
    /// What the person chose, here and for every other Mac.
    private(set) var playsSound: Bool
    private var hasSoundAnswer = false
    private var soundProblem: String?
    private static let playsSoundKey = "playsSound"
    /// For how many seconds nothing at all has come from a host that would have sent
    /// something: the connection is not carrying. Nil while it is.
    public private(set) var silentSeconds: Int?
    public private(set) var recentHosts: [String] = []
    /// Files on their way there, one lot at a time, or there and not pasted yet.
    private(set) var bringing: Bringing?

    /// What is done to the servers and windows there.
    let managing = Deeds()
    /// The window that was closed there from here, whose picture ends with it.
    @ObservationIgnored private var closedThere: UInt32?

    @ObservationIgnored let video = VideoView()
    @ObservationIgnored let unseen: Unseen
    @ObservationIgnored let clipboard: SharedClipboard
    /// Copies files to a host reached with these arguments. Takes its time.
    @ObservationIgnored var copyFiles: @Sendable (String, [String], [String]) throws -> [String] = {
        try sendFiles(host: $0, sshArgs: $1, files: $2)
    }
    /// Which lot of files is the present one.
    @ObservationIgnored private var lot = 0
    /// The state of the pasteboard those are from, if they were not dropped.
    @ObservationIgnored private var lotState: Int?
    /// Goes up whenever the person types or clicks in the window.
    @ObservationIgnored private var deeds = 0
    /// Files that arrived while no window was there to give them to.
    @ObservationIgnored private var undelivered: (Clipboard, Bringing, state: Int?)?
    /// For how long it is said that files are there to be pasted, in seconds.
    @ObservationIgnored var saysThere = 10.0
    @ObservationIgnored private let player: SoundPlaying
    @ObservationIgnored private let soundDefaults: UserDefaults
    @ObservationIgnored private let sshArgs: [String]
    @ObservationIgnored private let remoteYonda: String?
    @ObservationIgnored private let remembersHosts: Bool
    @ObservationIgnored private var connection: (any WindowConnectionProtocol)?
    @ObservationIgnored private var listener: Listener?
    /// The room there is for the picture, in points, and the largest picture last asked for,
    /// in pixels.
    @ObservationIgnored private var pictureArea = CGSize.zero
    @ObservationIgnored private var askedFor = CGSize.zero
    @ObservationIgnored private var resizing: DispatchWorkItem?
    /// What settings said about the picture when it was last asked for.
    @ObservationIgnored private var choice = PictureChoice(defaults: .standard)
    @ObservationIgnored private var choosing: DispatchWorkItem?
    @ObservationIgnored private var settingsWatch: NSObjectProtocol?
    @ObservationIgnored private var silenceWatch: Timer?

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
        self.player = player
        self.soundDefaults = soundDefaults
        playsSound = soundDefaults.object(forKey: Self.playsSoundKey) as? Bool ?? true
        unseen = Unseen(video)
        sshArgs = arguments.values("--ssh-arg")
        remoteYonda = arguments.value("--remote-yonda")
        remembersHosts = arguments.value("--host") == nil
        let recent = remembersHosts ? UserDefaults.standard.stringArray(forKey: "recentHosts") ?? [] : []
        recentHosts = recent
        host = arguments.value("--host") ?? recent.first ?? ""
        video.send = { [weak self] event in
            debugLog("input \(event)")
            if event.isDeed { self?.deeds += 1 }
            try? self?.connection?.input(event: event)
        }
        unseen.changed = { [weak self] resting in
            debugLog(resting ? "nobody sees the picture: resting" : "the picture is seen again")
            try? self?.connection?.rest(resting: resting)
        }
        video.willPaste = { [weak self] in self?.bringClipboard() }
        video.willPasteFiles = { [weak self] in
            guard let self, let (files, state) = clipboard.filesToPaste() else { return false }
            bring(files: files, pasting: state)
            return true
        }
        video.takesFiles = { [weak self] in self?.canBring ?? false }
        video.filesDropped = { [weak self] in self?.bring(files: $0) }
        video.edgeChanged = { [weak self] edge in
            if let self, pictureSize != nil { pictureEdge = edge }
        }
        servers.onConnected = { [weak self] in self?.serversConnected() }
        servers.onServing = { [weak self] in
            self?.managing.serving($0)
            self?.serving($0)
        }
        managing.name = { [weak self] in self?.hostLabel ?? "" }
        managing.stop = { [servers] in try await servers.stop($0, forced: $1) }
        managing.isReached = { [servers] in servers.state == .connected }
        managing.isCarrying = { [weak self] in self?.silentSeconds == nil }
        managing.act = { [weak self] window, act, sure in
            guard let connection = self?.connection else { throw Deeds.NotReached() }
            try connection.act(window: window.id, app: Deeds.application(of: window), what: act.rawValue, sure: sure)
        }
        managing.shown = { [weak self] in self?.selection }
        managing.open = { [weak self] in self?.follow($0) }
        managing.list = { [weak self] in self?.refresh() }
        silenceWatch = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.listenForSilence() }
        settingsWatch = NotificationCenter.default.addObserver(
            forName: UserDefaults.didChangeNotification, object: UserDefaults.standard, queue: .main
        ) { [weak self] _ in self?.settingsChanged() }
    }

    deinit {
        silenceWatch?.invalidate()
        if let settingsWatch { NotificationCenter.default.removeObserver(settingsWatch) }
    }

    /// A host that says how the stream is doing every second has gone quiet only if the
    /// connection has. (An older host is quiet whenever its picture is not changing.)
    private func listenForSilence() {
        let sample = listener?.activity()
        updateSilence(steady: sample?.steady ?? false, elapsed: sample?.elapsed ?? 0)
    }

    func updateSilence(steady: Bool, elapsed: TimeInterval) {
        let seconds = viewerSilentSeconds(state: viewer, steady: steady, elapsed: elapsed).map(Int.init)
        if seconds != silentSeconds { silentSeconds = seconds }
    }

    public var openWindowInfo: WindowInfo? {
        windows.first { $0.id == openWindow }
    }

    /// The one being shown, or about to be.
    var shownWindowInfo: WindowInfo? {
        windows.first { $0.id == openWindow ?? opening }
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
        guard let listener = beginConnection() else { return }
        turnsTo(host)
        servers.connect(host: host, sshArgs: sshArgs, remoteYonda: remoteYonda)
        connectWindows(listener)
    }

    /// Tries the windows again, on a host that is connected without them.
    public func retryWindows() {
        guard viewer.phase == .idle, let listener = beginConnection() else { return }
        connectWindows(listener)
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
        if silentSeconds != nil { disconnected(failure: ConnectionFailure(kind: .transport, message: String(localized: "The connection was lost."))) }
        if connectionFailure?.kind != .refused { retryWindows() }
    }

    private func connectWindows(_ listener: Listener) {
        let host = host
        let sshArgs = sshArgs
        let remoteYonda = remoteYonda
        // Reaching the host can take a while. Keep the window usable meanwhile.
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result<any WindowConnectionProtocol, Error> {
                try WindowConnection.connect(host: host, sshArgs: sshArgs, remoteYonda: remoteYonda, observer: listener)
            }
            DispatchQueue.main.async { self.finishConnection(result, for: listener) }
        }
    }

    /// Prepare the observer before starting the transport. Its first callback
    /// can arrive before the transport returns a handle.
    func beginConnection() -> Listener? {
        let host = host.trimmingCharacters(in: .whitespaces)
        guard !host.isEmpty else { return nil }
        releaseConnection()
        if self.host != host { self.host = host }
        problem = nil
        viewer = nextViewerState(state: viewer, event: .connect)
        let listener = Listener(session: self, attempt: viewer.attempt)
        self.listener = listener
        return listener
    }

    func finishConnection(_ result: Result<any WindowConnectionProtocol, Error>, for listener: Listener) {
        defer { listener.events.resume() }
        guard viewerAccepts(state: viewer, attempt: listener.attempt) else {
            // Given up on, or replaced by another attempt, while this one was under way.
            (try? result.get())?.disconnect()
            return
        }
        switch result {
        case .success(let connection):
            listener.connection = connection
            self.connection = connection
        case .failure(let error):
            sought = nil
            disconnectWindows()
            problem = message(of: error)
        }
    }

    func connected(attempt: UInt64, hostname: String?) {
        guard viewerAccepts(state: viewer, attempt: attempt) else { return }
        viewer = nextViewerState(state: viewer, event: .connected(attempt: attempt))
        windowsHostname = hostname
        remember(host)
        // It was said to the connection before this one, and holds for that one only.
        if unseen.isResting { try? connection?.rest(resting: true) }
        try? connection?.hear(on: playsSound)
        refresh()
    }

    /// `andWait` when the app is about to quit.
    public func disconnect(andWait: Bool = false) {
        if remembersHosts, !andWait { UserDefaults.standard.removeObject(forKey: Self.connectedKey) }
        interrupted = nil
        sought = nil
        shownServer = nil
        managing.forget()
        servers.disconnect(andWait: andWait)
        disconnectWindows()
        turnsTo(nil)
    }

    private func disconnectWindows() {
        viewer = nextViewerState(state: viewer, event: .disconnect)
        releaseConnection()
    }

    /// The windows' connection has ended. The servers have their own, and stay.
    func disconnected(failure: ConnectionFailure?) {
        interrupted = failure == nil ? nil : selection ?? interrupted
        sought = nil
        disconnectWindows()
        notice = nil
        connectionFailure = failure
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
        if lockNotice != nil, notice == lockNotice { notice = nil }
        lockNotice = nil
    }

    /// For somebody who does not have the list of windows before them, where it says so.
    private func noteLocked() {
        guard isLocked, selection != nil else { return }
        lockNotice = lockedNote
        problem = lockNotice
    }

    private func releaseConnection() {
        listener?.session = nil
        connection?.disconnect()
        connection = nil
        listener = nil
        player.stop()
        hasSoundAnswer = false
        soundProblem = nil
        windowsHostname = nil
        clipboard.forget()
        isLocked = false
        takeBackLocked()
        lot += 1
        bringing = nil
        undelivered = nil
        windows = []
        closedThere = nil
        managing.forgetWindows()
        clearPicture()
    }

    public func refresh() {
        try? connection?.list()
    }

    public func open(_ window: UInt32) {
        let next = nextViewerState(state: viewer, event: .open(window: window))
        guard next != viewer, ask(for: window) else { return }
        viewer = next
        problem = nil
        shownServer = nil
    }

    /// Shows a window of an application there. The windows known here may be those of a while
    /// ago: nobody asks for them while Yonda is in the background.
    func seek(_ window: SoughtWindow) {
        guard phase == .connected else { return }
        shownServer = nil
        turnsThere()
        sought = window
        if viewer.phase == .idle { retryWindows() } else { refresh() }
    }

    /// Shows a window that something was said about, in place of whatever is shown.
    private func follow(_ window: WindowInfo) {
        turnsThere()
        open(window.id)
    }

    /// What came of closing a window there or quitting its application. The picture of one that
    /// is gone has nothing more to show.
    func acted(window: UInt32, what: String, came: ActCame, message: String?) {
        let isQuit = openWindowInfo.map { managing.act(on: $0) == .quit } ?? false
        let isShown = managing.answered(window: window, what: what, came: came, message: message)
        guard isShown || (isQuit && came == .done) else { return }
        closedThere = openWindow
        // Another window of the application ends by itself, unless it is of a second copy of it,
        // which runs on. The two cannot be told apart here.
        if isShown { closeWindow() }
    }

    /// The application whose window there the person is working in.
    var applicationInHand: String? {
        video.window?.isKeyWindow == true ? openWindowInfo?.bundle : nil
    }

    /// Shows the page of a server. What is on the screen there is not needed meanwhile.
    public func show(server port: UInt16) {
        if openWindow != nil || opening != nil { closeWindow() }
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
        if openWindow != nil || opening != nil { closeWindow() }
        shownServer = nil
    }

    func opened(window: UInt32, size: CGSize) {
        viewer = nextViewerState(state: viewer, event: .opened(window: window))
        closedThere = nil
        pictureSize = size
        if let window = openWindowInfo, window.width > 0 {
            // Points, as the host's system draws them: a window's corners, and those of the
            // screen itself.
            video.roundness = (window.kind == .window ? 26 : 10) / CGFloat(window.width)
        }
        // What is typed now belongs to the host's window.
        DispatchQueue.main.async { [weak self] in
            guard let video = self?.video else { return }
            video.window?.makeFirstResponder(video)
        }
        deliver()
    }

    func failed(message: String) {
        viewer = nextViewerState(state: viewer, event: .stopOpening)
        problem = message
    }

    func closed(reason: String) {
        // It may end before the other Mac says that the window is closed.
        let isWanted = openWindow != nil && openWindow == closedThere || openWindowInfo.map { managing.act(on: $0) != nil } ?? false
        closedThere = nil
        viewer = nextViewerState(state: viewer, event: .closed)
        clearPicture()
        if reason != "closed", !isWanted { problem = String(localized: "The window’s stream ended: \(reason)") }
        refresh()
    }

    private func clearPicture() {
        pictureSize = nil
        pictureEdge = nil
        stats = nil
        video.show(nil)
    }

    /// The largest picture worth having: as many pixels as the room for it has. More would be
    /// sent only to be thrown away here, and is what a slow connection can least afford.
    private var wanted: CGSize {
        let scale = video.window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
        let room = pictureArea.width >= 100 && pictureArea.height >= 100 ? pictureArea : NSScreen.main?.frame.size ?? CGSize(width: 1920, height: 1080)
        return CGSize(width: (room.width * scale).rounded(), height: (room.height * scale).rounded())
    }

    private func ask(for window: UInt32) -> Bool {
        guard let connection else { return false }
        let wanted = wanted
        let choice = PictureChoice(defaults: .standard)
        do {
            try connection.open(window: window, options: choice.options(room: wanted))
            askedFor = wanted
            self.choice = choice
            return true
        } catch {
            problem = message(of: error)
            return false
        }
    }

    /// The view says how much room the picture has. When that has stopped changing and a
    /// different picture would fill it better, the window is asked for again at the new size.
    public func pictureArea(is area: CGSize) {
        pictureArea = area
        resizing?.cancel()
        let settle = DispatchWorkItem { [weak self] in self?.fitPictureToArea() }
        resizing = settle
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4, execute: settle)
    }

    /// Something in settings changed, possibly nothing to do with the picture, and while a
    /// slider is dragged it changes many times a second. When it has settled on a different
    /// choice, the window being shown is asked for again that way.
    private func settingsChanged() {
        choosing?.cancel()
        let settle = DispatchWorkItem { [weak self] in
            guard let self, let window = self.openWindow, PictureChoice(defaults: .standard) != self.choice else { return }
            debugLog("asking again as settings now say")
            _ = self.ask(for: window)
        }
        choosing = settle
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5, execute: settle)
    }

    private func fitPictureToArea() {
        guard let window = openWindow, let picture = pictureSize, choice.followsRoom else { return }
        let wanted = wanted
        guard choice.shouldResize(askedFor: askedFor, picture: picture, wanted: wanted) else { return }
        debugLog("asking again at \(Int(wanted.width))x\(Int(wanted.height))")
        _ = ask(for: window)
    }

    /// Stops showing the window. The window itself stays open on the host.
    public func closeWindow() {
        viewer = nextViewerState(state: viewer, event: .stopOpening)
        try? connection?.closeWindow()
    }

    /// Sends what was typed in the text bar as text, composed here. This is how Chinese gets
    /// to the host: its input method never sees it.
    public func sendTyped() {
        guard !typed.isEmpty else { return }
        deeds += 1
        try? connection?.input(event: .text(text: typed))
        typed = ""
    }

    /// Goes ahead of the keys that paste it.
    private func bringClipboard() {
        if bringing?.isThere == true { bringing = nil }
        switch clipboard.toPaste() {
        case .nothingNew: break
        case .clipboard(let clipboard): try? connection?.input(event: .clipboard(clipboard: clipboard))
        case .tooLarge: problem = String(localized: "What you copied is too large to paste on \(hostLabel). Copy a smaller part of it.")
        }
    }

    private var busyNote: String { String(localized: "Something is still being copied to \(hostLabel). Paste again once it is there.") }

    private var canBring: Bool { openWindow != nil && opening == nil && bringing?.isThere != false }

    /// Copies files to the other Mac and pastes them where its cursor is. `state` is that of the
    /// pasteboard they are from, if they were not dropped. That can take a while, and the
    /// person may have gone on by then: a paste in the middle of what they are typing would
    /// only do harm, so then it is theirs to do.
    func bring(files: [URL], pasting state: Int? = nil) {
        // Pressing again for what is on its way is impatience. For something else it is lost.
        if bringing?.isThere == false, let state, state != lotState { problem = busyNote }
        guard canBring, let window = openWindow else { return }
        if let refusal = Bringing.refusal(of: files) { return problem = refusal }
        notPasted()
        lot += 1
        lotState = state
        let (lot, deeds) = (lot, deeds)
        let (host, sshArgs, copyFiles) = (host, sshArgs, copyFiles)
        bringing = Bringing(files)
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try copyFiles(host, sshArgs, files.map(\.path)) }
            DispatchQueue.main.async { [weak self] in
                guard let self, lot == self.lot, let brought = bringing else { return }
                bringing = nil
                if notice == busyNote { notice = nil }
                switch result {
                case .failure(let error): problem = message(of: error)
                case .success(let paths):
                    let clipboard = Clipboard(text: paths.joined(separator: "\n"), png: nil, files: paths)
                    if openWindow == window, opening == nil, deeds == self.deeds {
                        paste(clipboard)
                        self.clipboard.gave(filesOf: state)
                    } else {
                        undelivered = (clipboard, brought, state)
                        deliver()
                    }
                }
            }
        }
    }

    private func paste(_ clipboard: Clipboard) {
        try? connection?.input(event: .clipboard(clipboard: clipboard))
        // The key that has a V on most keyboards.
        guard let usage = usageForMacKey(keyCode: 0x09) else { return }
        for down in [true, false] { try? connection?.input(event: .key(usage: usage, down: down, modifiers: modifierBits().meta)) }
    }

    /// Leaves files that have arrived on the other Mac's clipboard, once a window is open: only
    /// with one does the other Mac take a clipboard.
    private func deliver() {
        guard let (clipboard, brought, state) = undelivered, openWindow != nil, opening == nil else { return }
        undelivered = nil
        try? connection?.input(event: .clipboard(clipboard: clipboard))
        self.clipboard.leaveToHost(filesOf: state)
        bringing = brought
        bringing?.isThere = true
        let lot = lot
        DispatchQueue.main.asyncAfter(deadline: .now() + saysThere) { [weak self] in
            if let self, lot == self.lot { notPasted() }
        }
    }

    /// Files that are there are no longer spoken of, and a paste is of what was copied last.
    private func notPasted() {
        guard bringing?.isThere == true else { return }
        bringing = nil
        clipboard.takeBack()
    }

    /// Remembered. Without it the other Mac does not send any, so it costs nothing.
    func play(sound: Bool) {
        playsSound = sound
        soundDefaults.set(sound, forKey: Self.playsSoundKey)
        if !sound { player.stop() }
        try? connection?.hear(on: sound)
    }

    /// The host says whether the sound of what is shown comes, or why it does not.
    func hears(problem: String?) {
        hasSoundAnswer = true
        soundProblem = problem
    }

    /// Sound has come after there was none.
    func audible() {
        guard playsSound, let connection else { return }
        player.play { connection.nextSound() }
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

extension InputEvent {
    /// Typing or clicking, after which the cursor may be elsewhere. A modifier key alone is
    /// neither: ⌘Tab begins with one.
    fileprivate var isDeed: Bool {
        switch self {
        case .pointerDown, .text: true
        case .key(let usage, let down, _): down && !(0xE0...0xE7).contains(usage) && usage != 0x39
        default: false
        }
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

public struct StreamStats: Equatable, Sendable {
    /// How long a frame takes from the host sending it to hearing that it was shown here:
    /// there and back, so about what a click takes to show its effect.
    public var delayMilliseconds: Int
    /// What the host is aiming for, given how the connection is doing, and what it has
    /// actually been sending: less while little changes on screen.
    public var bitsPerSecond: Int
    public var sentBitsPerSecond: Int
    public var framesPerSecond: Int
}
