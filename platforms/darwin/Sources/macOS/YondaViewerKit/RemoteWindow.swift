import AppKit
import Observation
import YondaCore
import YondaSupport

/// One window or display of the host as it is shown here: its connection, its picture and
/// sound, and what the person gives to it. What is known of the host itself is in the `Session`.
/// Lives on the main thread.
@Observable
final class RemoteWindow {
    private var viewer = initialViewerState()

    /// Text waiting to be sent as text rather than as keys.
    var typed = ""
    /// Keep the cause of a lost connection separate from its display text.
    private(set) var connectionFailure: ConnectionFailure?
    /// Something that went wrong while the connection stays usable.
    var notice: String?
    /// Why nothing comes, or what went wrong with what does.
    var problem: String? {
        get { connectionFailure?.message ?? notice }
        set {
            connectionFailure = nil
            notice = newValue
        }
    }
    var phase: ConnectionPhase { viewer.phase }
    /// The window being shown, and the one asked for but not yet shown.
    var openWindow: UInt32? { viewer.openWindow }
    var opening: UInt32? { viewer.opening }
    var selection: UInt32? { viewerSelection(state: viewer) }
    private(set) var pictureSize: CGSize?
    /// The picture's upper edge, to go on behind what is above it.
    private(set) var pictureEdge: PictureEdge?
    /// How the stream is doing, as the host last reported it.
    var stats: StreamStats?
    /// What there is to hear of the other Mac: unknown from one that does not say.
    enum Sound: Equatable {
        case unknown, on, off
        case impossible(String)
    }
    var sound: Sound {
        guard hasSoundAnswer else { return .unknown }
        if let soundProblem { return .impossible(soundProblem) }
        return session.playsSound ? .on : .off
    }
    private var hasSoundAnswer = false
    private var soundProblem: String?
    /// For how many seconds nothing at all has come from a host that would have sent
    /// something: the connection is not carrying. Nil while it is.
    private(set) var silentSeconds: Int?
    /// Files on their way there, one lot at a time, or there and not pasted yet.
    private(set) var bringing: Bringing?

    /// The window that was closed there from here, whose picture ends with it.
    @ObservationIgnored var closedThere: UInt32?

    @ObservationIgnored let video = VideoView()
    @ObservationIgnored let unseen: Unseen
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
    /// The host it is of, which has it.
    @ObservationIgnored private unowned let session: Session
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

    init(of session: Session, player: SoundPlaying) {
        self.session = session
        self.player = player
        unseen = Unseen(video)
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
            guard let self, let (files, state) = self.session.clipboard.filesToPaste() else { return false }
            bring(files: files, pasting: state)
            return true
        }
        video.takesFiles = { [weak self] in self?.canBring ?? false }
        video.filesDropped = { [weak self] in self?.bring(files: $0) }
        video.edgeChanged = { [weak self] edge in
            if let self, pictureSize != nil { pictureEdge = edge }
        }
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

    /// The one whose connection also tells of the host.
    private var isFirst: Bool { session.first === self }

    var openWindowInfo: WindowInfo? {
        session.windows.first { $0.id == openWindow }
    }

    /// The one being shown, or about to be.
    var shownWindowInfo: WindowInfo? {
        session.windows.first { $0.id == openWindow ?? opening }
    }

    func connect(_ listener: Listener) {
        let (session, host, sshArgs, remoteYonda) = (session, session.host, session.sshArgs, session.remoteYonda)
        // Reaching the host can take a while. Keep the window usable meanwhile.
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result<any WindowConnectionProtocol, Error> {
                try WindowConnection.connect(host: host, sshArgs: sshArgs, remoteYonda: remoteYonda, observer: listener)
            }
            DispatchQueue.main.async {
                // Which has to be there for as long as this is.
                withExtendedLifetime(session) { self.finishConnection(result, for: listener) }
            }
        }
    }

    /// Prepare the observer before starting the transport. Its first callback
    /// can arrive before the transport returns a handle.
    func beginConnection() -> Listener? {
        let host = session.host.trimmingCharacters(in: .whitespaces)
        guard !host.isEmpty else { return nil }
        releaseConnection()
        if session.host != host { session.host = host }
        problem = nil
        viewer = nextViewerState(state: viewer, event: .connect)
        let listener = Listener(window: self, attempt: viewer.attempt)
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
            if isFirst { session.windowsRefused() }
            disconnect()
            problem = message(of: error)
        }
    }

    func connected(attempt: UInt64, hostname: String?) {
        guard viewerAccepts(state: viewer, attempt: attempt) else { return }
        viewer = nextViewerState(state: viewer, event: .connected(attempt: attempt))
        if isFirst { session.windowsConnected(hostname: hostname) }
        // It was said to the connection before this one, and holds for that one only.
        if unseen.isResting { try? connection?.rest(resting: true) }
        try? connection?.hear(on: session.playsSound)
        if isFirst { list() }
    }

    func disconnect() {
        viewer = nextViewerState(state: viewer, event: .disconnect)
        releaseConnection()
    }

    /// The connection has ended. The servers have their own, and stay.
    func disconnected(failure: ConnectionFailure?) {
        if isFirst { session.windowsLost(showing: selection, failed: failure != nil) }
        disconnect()
        notice = nil
        connectionFailure = failure
    }

    private func releaseConnection() {
        listener?.window = nil
        connection?.disconnect()
        connection = nil
        listener = nil
        player.stop()
        hasSoundAnswer = false
        soundProblem = nil
        if isFirst { session.forgetWindows() }
        lot += 1
        bringing = nil
        undelivered = nil
        closedThere = nil
        clearPicture()
    }

    func list() { try? connection?.list() }

    /// Has the host close a window or quit its application, whichever window it is.
    func act(_ window: WindowInfo, _ act: Deeds.Act, sure: Bool) throws {
        guard let connection else { throw Deeds.NotReached() }
        try connection.act(window: window.id, app: Deeds.application(of: window), what: act.rawValue, sure: sure)
    }

    // MARK: What the host tells of itself. Each connection does, and one is enough.

    func listed(_ windows: [WindowInfo]) { if isFirst { session.listed(windows) } }
    func locked(_ isLocked: Bool) { if isFirst { session.locked(isLocked) } }
    func acted(window: UInt32, what: String, came: ActCame, message: String?) {
        if isFirst { session.acted(window: window, what: what, came: came, message: message) }
    }

    // MARK: The window

    /// Whether it was asked for.
    func open(_ window: UInt32) -> Bool {
        let next = nextViewerState(state: viewer, event: .open(window: window))
        guard next != viewer, ask(for: window) else { return false }
        viewer = next
        problem = nil
        return true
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
        let isWanted = openWindow != nil && openWindow == closedThere || openWindowInfo.map { session.managing.act(on: $0) != nil } ?? false
        closedThere = nil
        viewer = nextViewerState(state: viewer, event: .closed)
        clearPicture()
        if reason != "closed", !isWanted { problem = String(localized: "The window’s stream ended: \(reason)") }
        session.refresh()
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
    func pictureArea(is area: CGSize) {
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
    func closeWindow() {
        viewer = nextViewerState(state: viewer, event: .stopOpening)
        try? connection?.closeWindow()
    }

    /// Sends what was typed in the text bar as text, composed here. This is how Chinese gets
    /// to the host: its input method never sees it.
    func sendTyped() {
        guard !typed.isEmpty else { return }
        deeds += 1
        try? connection?.input(event: .text(text: typed))
        typed = ""
    }

    /// Goes ahead of the keys that paste it.
    private func bringClipboard() {
        if bringing?.isThere == true { bringing = nil }
        switch session.clipboard.toPaste() {
        case .nothingNew: break
        case .clipboard(let clipboard): try? connection?.input(event: .clipboard(clipboard: clipboard))
        case .tooLarge: problem = String(localized: "What you copied is too large to paste on \(session.hostLabel). Copy a smaller part of it.")
        }
    }

    private var busyNote: String { String(localized: "Something is still being copied to \(session.hostLabel). Paste again once it is there.") }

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
        let (host, sshArgs, copyFiles) = (session.host, session.sshArgs, copyFiles)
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
                        session.clipboard.gave(filesOf: state)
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
        session.clipboard.leaveToHost(filesOf: state)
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
        session.clipboard.takeBack()
    }

    func copiedThere(_ clipboard: Clipboard) { session.clipboard.copiedThere(clipboard) }

    func hear(_ sound: Bool) {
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
        guard session.playsSound, let connection else { return }
        player.play { connection.nextSound() }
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

public struct StreamStats: Equatable, Sendable {
    /// How long a frame takes from the host sending it to hearing that it was shown here:
    /// there and back, so about what a click takes to show its effect.
    var delayMilliseconds: Int
    /// What the host is aiming for, given how the connection is doing, and what it has
    /// actually been sending: less while little changes on screen.
    var bitsPerSecond: Int
    var sentBitsPerSecond: Int
    var framesPerSecond: Int
}
