import AppKit
import CoreMedia
import Foundation
import OSLog
import ScreenCaptureKit
import YondaCore
import YondaSupport
import YondaVideo

/// This Mac's real windows and displays: listed and captured with ScreenCaptureKit, encoded with
/// VideoToolbox, heard through `SoundCapture`, acted on through `InputInjector`. Needs the Screen Recording permission to
/// show anything and Accessibility to control anything.
public final class ScreenWindowProvider: WindowProvider, @unchecked Sendable {
    private let lock = NSLock()
    private let listing = NSLock()
    private var catalog = WindowCatalog()
    private var captures: [UInt64: Capture] = [:]
    /// One for all captures: there is one window in front and one pointer here, and nothing for
    /// another window may come between raising one and the key for it.
    private let inputQueue = DispatchQueue(label: "yonda.host.input")
    private let front = FrontWindow()
    private var displayEntries: [UInt32: CGDirectDisplayID] = [:]
    private var nextDisplayEntry: UInt32 = 0x8000_0000

    public init() {}

    public static var canSeeTheScreen: Bool { CGPreflightScreenCaptureAccess() }

    /// Keep concurrent viewers' snapshots in order without blocking capture or input.
    public func listWindows() throws -> [WindowInfo] {
        let (displays, windows) = try listed()
        // Looked up once for each application.
        var offered: [pid_t: [String]] = [:]
        return displays
            + windows.map { window in
                let deeds = offered[window.id.process] ?? Self.offered(to: window).map(\.rawValue)
                offered[window.id.process] = deeds
                return WindowInfo(
                    id: window.id.window, title: window.title, app: window.app, bundle: window.bundle,
                    width: UInt32(window.frame.width), height: UInt32(window.frame.height), kind: .window, deeds: deeds)
            }
    }

    private static func offered(to window: WindowCatalog.Candidate) -> [WindowDeeds.Deed] {
        WindowDeeds.offered(
            to: .init(process: window.id.process, bundle: window.bundle), canControl: InputInjector.isAllowed)
    }

    private func listed() throws -> (displays: [WindowInfo], windows: [WindowCatalog.Candidate]) {
        listing.lock()
        defer { listing.unlock() }
        let content = try shareableContent()
        let ownProcess = ProcessInfo.processInfo.processIdentifier

        let main = CGMainDisplayID()
        let displays = content.displays.sorted { ($0.displayID == main ? 0 : 1, $0.frame.minX) < ($1.displayID == main ? 0 : 1, $1.frame.minX) }
        let displayEntries = displays.enumerated().map { index, display in
            WindowInfo(
                id: entry(for: display.displayID), title: Self.name(of: display.displayID) ?? "Display \(index + 1)",
                app: "Desktop", width: UInt32(display.width), height: UInt32(display.height), kind: .display)
        }

        let candidates = content.windows.compactMap { window -> WindowCatalog.Candidate? in
            guard window.windowLayer == 0, window.frame.width >= 100, window.frame.height >= 60,
                let title = window.title, !title.isEmpty, let owner = window.owningApplication, owner.processID != ownProcess
            else { return nil }
            return WindowCatalog.Candidate(
                id: .init(process: owner.processID, window: window.windowID),
                title: title, app: owner.applicationName,
                // Empty for a program that is not in a bundle.
                bundle: owner.bundleIdentifier.isEmpty ? nil : owner.bundleIdentifier,
                frame: window.frame, isOnScreen: window.isOnScreen)
        }
        let windows = catalog.update(candidates, canControl: InputInjector.isAllowed, known: AccessibilityWindows.known)
        return (displayEntries, windows)
    }

    /// The id a display is listed under. Displays and windows are numbered by the system
    /// separately, so displays are given ids of their own, from a range windows never reach.
    private func entry(for display: CGDirectDisplayID) -> UInt32 {
        lock.withLock {
            if let known = displayEntries.first(where: { $0.value == display }) { return known.key }
            let id = nextDisplayEntry
            nextDisplayEntry += 1
            displayEntries[id] = display
            return id
        }
    }

    private static func name(of display: CGDirectDisplayID) -> String? {
        NSScreen.screens.first { ($0.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID) == display }?
            .localizedName
    }

    public func start(capture: UInt64, window: UInt32, options: CaptureOptions, sink: FrameSink) throws -> PictureFormat {
        // Before anything is looked up: a display that is off has nothing on it.
        let awake = Awake(.display, because: "Yonda is showing a window to another device")
        let content = try shareableContent()
        let filter: SCContentFilter
        let size: CGSize
        let target: InputInjector.Target
        var shown: WindowCatalog.Identity?
        let sounding: ScreenSound.What?
        if let displayID = lock.withLock({ displayEntries[window] }) {
            guard let display = content.displays.first(where: { $0.displayID == displayID }) else {
                throw YondaError.Failed(message: "that display is no longer connected")
            }
            // Whatever desktop the display is showing, and whatever it shows next.
            filter = SCContentFilter(display: display, excludingWindows: [])
            size = CGSize(width: display.width, height: display.height)
            target = .display(displayID)
            sounding = .display(displayID)
        } else {
            guard let found = content.windows.first(where: { $0.windowID == window }) else {
                throw YondaError.Failed(message: "that window is no longer open")
            }
            filter = SCContentFilter(desktopIndependentWindow: found)
            size = found.frame.size
            target = .window(found.windowID, process: found.owningApplication?.processID ?? 0)
            let isOwn = found.owningApplication.map { ScreenSound.isYonda(process: $0.processID, bundle: $0.bundleIdentifier) }
            shown = found.owningApplication.map { .init(process: $0.processID, window: found.windowID) }
            sounding = isOwn == true ? nil : .window(filter)
        }

        // The picture is at the display's own resolution, shrunk only if the client cannot
        // use that much. The encoder wants even dimensions.
        var width = Double(size.width) * Double(filter.pointPixelScale)
        var height = Double(size.height) * Double(filter.pointPixelScale)
        let shrink = min(
            1, options.maxWidth.map { Double($0) / width } ?? 1, options.maxHeight.map { Double($0) / height } ?? 1)
        width = max(2, (width * shrink / 2).rounded(.down) * 2)
        height = max(2, (height * shrink / 2).rounded(.down) * 2)
        let framesPerSecond = Int(min(max(options.framesPerSecond ?? 30, 1), 60))

        let configuration = SCStreamConfiguration()
        configuration.width = Int(width)
        configuration.height = Int(height)
        configuration.minimumFrameInterval = CMTime(value: 1, timescale: CMTimeScale(framesPerSecond))
        configuration.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        configuration.queueDepth = 4
        // The viewer has its own pointer, drawn where the hand is and not a round trip later.
        configuration.showsCursor = false

        // How many bits and frames a second is not decided here: the core says, as soon as
        // the capture has started and again whenever the connection calls for it.
        let handedOver = HandedOver()
        guard
            let encoder = H264Encoder(
                width: Int(width), height: Int(height), framesPerSecond: framesPerSecond, bitRate: 4_000_000,
                output: handOver(to: sink, remembering: handedOver))
        else { throw YondaError.Failed(message: "could not start the video encoder") }

        let state = Capture(
            window: shown, encoder: encoder, handedOver: handedOver, sink: sink,
            injector: InputInjector(target: target, front: front), sounding: sounding, awake: awake)
        let stream = SCStream(filter: filter, configuration: configuration, delegate: state)
        state.stream = stream
        state.configuration = configuration
        do {
            try stream.addStreamOutput(state, type: .screen, sampleHandlerQueue: state.queue)
            try waitFor { stream.startCapture(completionHandler: $0) }
        } catch {
            throw Self.refusal(for: error)
        }
        lock.withLock { captures[capture] = state }
        return PictureFormat(width: UInt32(width), height: UInt32(height), codec: "h264")
    }

    /// Showing a window to a client is choosing to work in it: put it in front before the first
    /// click does, so that moving the pointer over it reaches it.
    public func comeForward(capture: UInt64) {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        inputQueue.async { state.injector.bringToFront() }
    }

    public func stop(capture: UInt64) {
        guard let state = lock.withLock({ captures.removeValue(forKey: capture) }) else { return }
        state.sound?.stop()
        state.queue.sync { state.stopped = true }
        state.stream?.stopCapture { _ in }
        inputQueue.async { state.injector.finish() }
    }

    public func input(capture: UInt64, event: InputEvent) throws {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        try inputQueue.sync { try state.injector.handle(event) }
    }

    private static let log = Logger(subsystem: "yonda", category: "deeds")

    public func act(window: UInt32, app: String, what: String, sure: Bool) throws -> Acted {
        do {
            let acted = try carryOut(what, on: window, of: app, sure: sure)
            Self.log.notice("\(what, privacy: .public) \(app, privacy: .public): \("\(acted.came)", privacy: .public)")
            return acted
        } catch {
            Self.log.notice("\(what, privacy: .public) \(app, privacy: .public): not done, \(message(of: error), privacy: .public)")
            throw error
        }
    }

    private func carryOut(_ what: String, on window: UInt32, of app: String, sure: Bool) throws -> Acted {
        // As the client was shown it, looked at now.
        guard let listed = try listed().windows.first(where: { $0.id.window == window }), (listed.bundle ?? listed.app) == app
        else { return Acted(came: .gone) }
        guard InputInjector.isAllowed else { throw InputInjector.notAllowed }
        guard let deed = WindowDeeds.Deed(rawValue: what), Self.offered(to: listed).contains(deed) else {
            throw YondaError.Failed(message: "Yonda does not \(what) this one.")
        }
        let process = listed.id.process
        // Looked for now, so one that is busy and has left no notice counts too. In which window
        // of the application it works cannot be told.
        let agents = sure ? [] : agentsBelow(pid: process)
        if !agents.isEmpty { return Acted(came: .agent, message: agents.joined(separator: ", ")) }
        let came = try deed == .close ? WindowDeeds.close(window, of: process) : WindowDeeds.quit(process)
        if came == .done {
            // As long as it is on screen, fading out, it would be listed again.
            let deadline = ContinuousClock.now + .milliseconds(500)
            while AccessibilityWindows.isOnScreen(window), ContinuousClock.now < deadline { usleep(20_000) }
            isOver { deed == .quit ? $0.process == process : $0 == listed.id }
        }
        return Acted(came: came)
    }

    /// These windows closed, whether or not their application keeps them somewhere.
    private func isOver(_ isOver: @escaping (WindowCatalog.Identity) -> Bool) {
        let shown = lock.withLock { captures.values.filter { $0.window.map(isOver) == true } }
        for state in shown {
            state.end(because: "the window was closed")
        }
        listing.withLock { catalog.forget(where: isOver) }
    }

    public func setRate(capture: UInt64, bitrate: UInt32, framesPerSecond: UInt32) {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        state.queue.async {
            guard !state.stopped else { return }
            state.encoder.setRate(bitRate: Int(bitrate), framesPerSecond: Int(framesPerSecond))
            // Fewer frames are asked of the capture itself, so each one is the latest picture
            // rather than one that happened not to be skipped.
            let interval = CMTime(value: 1, timescale: CMTimeScale(max(framesPerSecond, 1)))
            if let configuration = state.configuration, configuration.minimumFrameInterval != interval {
                configuration.minimumFrameInterval = interval
                state.stream?.updateConfiguration(configuration) { _ in }
            }
        }
    }

    public func hear(capture: UInt64, bitrate: UInt32?) throws {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        guard let bitrate = bitrate.map(Int.init) else {
            state.sound?.stop()
            state.sound = nil
            return
        }
        if state.sound?.setBitRate(bitrate) == true { return }
        guard let sounding = state.sounding else {
            throw YondaError.Failed(message: "The sound of Yonda itself is not sent.")
        }
        state.sound = SoundCapture(bitRate: bitrate, source: ScreenSound(sounding), sink: state.sink)
        if state.sound == nil { throw YondaError.Failed(message: "could not start the sound encoder") }
    }

    public func clipboardChanges() -> UInt64? { HostClipboard.changes }
    public func clipboard() -> Clipboard { HostClipboard.read() }

    public func requestKeyframe(capture: UInt64) {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        state.queue.async {
            state.forceKeyframe = true
            // A window that is not changing produces no frames, so answer with the last one.
            if let picture = state.lastPicture { state.encode(picture) }
        }
    }

    public func willMend(capture: UInt64) {
        lock.withLock { captures[capture] }?.encoder.keepForMending()
    }

    public func decoded(capture: UInt64, timestampUs: UInt64) {
        guard let state = lock.withLock({ captures[capture] }),
            let encoded = state.handedOver.encoded(us: timestampUs)
        else { return }
        state.encoder.decoded(timestamp: encoded)
    }

    public func requestMend(capture: UInt64) {
        guard let state = lock.withLock({ captures[capture] }) else { return }
        state.queue.async {
            state.mend = true
            // As with a keyframe: a window that is not changing would not send it by itself.
            if let picture = state.lastPicture { state.encode(picture) }
        }
    }

    private func shareableContent() throws -> SCShareableContent {
        var result: Result<SCShareableContent, Error> = .failure(CocoaError(.featureUnsupported))
        let done = DispatchSemaphore(value: 0)
        SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: false) { content, error in
            if let content { result = .success(content) } else if let error { result = .failure(error) }
            done.signal()
        }
        done.wait()
        do {
            return try result.get()
        } catch {
            throw Self.refusal(for: error)
        }
    }

    private func waitFor(_ operation: (@escaping (Error?) -> Void) -> Void) throws {
        var failure: Error?
        let done = DispatchSemaphore(value: 0)
        operation { error in
            failure = error
            done.signal()
        }
        done.wait()
        if let failure { throw failure }
    }

    /// The same for a request of a client, which finds its own words for a permission that is
    /// missing here.
    static func refusal(for error: Error, canSee: Bool = canSeeTheScreen) -> YondaError {
        let words = explain(error, canSee: canSee)
        return canSee ? .Failed(message: words) : .Refused(message: words, code: "noScreen")
    }

    static func explain(_ error: Error) -> String { explain(error, canSee: canSeeTheScreen) }

    private static func explain(_ error: Error, canSee: Bool) -> String {
        if !canSee {
            return "Yonda is not allowed to see this Mac's screen yet. "
                + "Allow it in System Settings → Privacy & Security → Screen & System Audio Recording, then restart it."
        }
        return error.localizedDescription
    }
}

/// One window being captured. Frames arrive on `queue`, where all its state lives.
private final class Capture: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    let queue = DispatchQueue(label: "yonda.host.capture")
    /// Nil for a display.
    let window: WindowCatalog.Identity?
    let encoder: H264Encoder
    let handedOver: HandedOver
    let sink: FrameSink
    let injector: InputInjector
    /// Nil where the sound would be Yonda's own.
    let sounding: ScreenSound.What?
    private let awake: Awake?
    /// The core asks for sound and stops a capture one after the other, never at once.
    var sound: SoundCapture?
    var stream: SCStream?
    var configuration: SCStreamConfiguration?
    var lastPicture: CVPixelBuffer?
    var forceKeyframe = true
    var mend = false
    var stopped = false

    init(
        window: WindowCatalog.Identity?, encoder: H264Encoder, handedOver: HandedOver, sink: FrameSink, injector: InputInjector,
        sounding: ScreenSound.What?, awake: Awake?
    ) {
        self.window = window
        self.encoder = encoder
        self.handedOver = handedOver
        self.sink = sink
        self.injector = injector
        self.sounding = sounding
        self.awake = awake
    }

    func encode(_ picture: CVPixelBuffer) {
        guard !stopped else { return }
        encoder.encode(
            picture, timestamp: CMClockGetTime(CMClockGetHostTimeClock()), forceKeyframe: forceKeyframe, mend: mend)
        forceKeyframe = false
        mend = false
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        // Only frames that carry a new picture; "idle" ones say nothing changed.
        guard type == .screen, sampleBuffer.isValid,
            let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
            let rawStatus = attachments.first?[.status] as? Int, SCFrameStatus(rawValue: rawStatus) == .complete,
            let picture = sampleBuffer.imageBuffer
        else { return }
        lastPicture = picture
        encode(picture)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        end(because: "the window can no longer be captured (\(error.localizedDescription))")
    }

    func end(because reason: String) {
        queue.async {
            guard !self.stopped else { return }
            self.stopped = true
            self.sink.ended(reason: reason)
        }
    }
}
