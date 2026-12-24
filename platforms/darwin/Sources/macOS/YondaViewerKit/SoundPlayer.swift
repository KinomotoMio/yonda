import AVFAudio
import Foundation
import YondaAudio
import YondaCore
import YondaSupport

/// What a session plays the other Mac's sound with.
protocol SoundPlaying: AnyObject {
    /// There is something to play. Asks `next` for it, on a queue of its own, until there has
    /// been nothing for a while or it is stopped.
    func play(_ next: @escaping () -> SoundTurn)
    func stop()
}

/// Where the sound is let out.
protocol SoundOutput: AnyObject {
    /// Reads `ring` from now on. `changed`: it has stopped and has to be started again.
    func start(reading ring: SoundRing, changed: @escaping () -> Void) throws
    func stop()
}

/// Plays sound from the connection. The output device is open only while there is some, and
/// for five seconds after.
final class SoundPlayer: SoundPlaying, @unchecked Sendable {
    private static let lingers: UInt64 = 5_000_000_000
    /// A device that has not asked for anything for so long will not begin to.
    private static let deaf: UInt64 = 2_000_000_000

    /// Where all its state lives.
    private let queue = DispatchQueue(label: "yonda.viewer.sound", qos: .userInteractive)
    private let output: SoundOutput
    private var next: (() -> SoundTurn)?
    private var feed: SoundFeed?
    private var timer: DispatchSourceTimer?
    private var retry: DispatchWorkItem?
    private var activity: NSObjectProtocol?
    private var opened: UInt64 = 0
    /// When there was sound last, or was to be.
    private var sounded: UInt64 = 0

    init(output: SoundOutput = DeviceOutput()) { self.output = output }

    func play(_ next: @escaping () -> SoundTurn) {
        queue.async { [self] in
            self.next = next
            guard timer == nil, retry == nil else { return }
            sounded = DispatchTime.now().uptimeNanoseconds
            open()
        }
    }

    func stop() { queue.async { [self] in close() } }

    private func open() {
        retry?.cancel()
        retry = nil
        guard let feed = feed ?? SoundFeed() else { return debugLog("no decoder for sound") }
        self.feed = feed
        do {
            try output.start(reading: feed.ring) { [weak self] in
                self?.queue.async { self?.reopen() }
            }
        } catch {
            // This Mac may have nothing to play it with now, and may a little later.
            debugLog("sound cannot be played: \(error.localizedDescription)")
            output.stop()
            let retry = DispatchWorkItem { [weak self] in
                self?.sounded = DispatchTime.now().uptimeNanoseconds
                self?.open()
            }
            self.retry = retry
            queue.asyncAfter(deadline: .now() + 5, execute: retry)
            return
        }
        // Otherwise the system may hold up timers while the window is out of sight.
        activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical], reason: "Playing sound from another device")
        opened = DispatchTime.now().uptimeNanoseconds
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        timer.setEventHandler { [weak self] in self?.fill() }
        timer.schedule(deadline: .now(), repeating: .milliseconds(5), leeway: .milliseconds(1))
        self.timer = timer
        timer.resume()
    }

    private func fill() {
        guard let feed, let next else { return }
        let now = DispatchTime.now().uptimeNanoseconds
        if feed.fill(at: now, next: next) == true { sounded = now }
        // The device may have asked since `now`, on its own thread.
        if now > max(feed.ring.lastAsked, opened) + Self.deaf { return reopen() }
        if now > sounded + Self.lingers { close() }
    }

    private func pause() {
        timer?.cancel()
        timer = nil
        output.stop()
        if let activity { ProcessInfo.processInfo.endActivity(activity) }
        activity = nil
    }

    private func reopen() {
        guard timer != nil else { return }
        debugLog("the sound output changed")
        pause()
        open()
    }

    private func close() {
        retry?.cancel()
        retry = nil
        pause()
        next = nil
        feed = nil
    }
}

/// The device this Mac plays everything else on.
final class DeviceOutput: SoundOutput {
    private var engine: AVAudioEngine?
    private var watch: NSObjectProtocol?

    /// An engine that plays the ring, whatever it plays it on.
    static func engine(
        _ engine: AVAudioEngine = AVAudioEngine(), reading ring: SoundRing,
        clock: @escaping () -> UInt64 = { DispatchTime.now().uptimeNanoseconds }
    ) throws -> AVAudioEngine {
        guard
            let format = AVAudioFormat(
                standardFormatWithSampleRate: SoundFormat.sampleRate, channels: AVAudioChannelCount(SoundFormat.channels)),
            // Connecting to a device that is not there is an exception, not an error.
            engine.outputNode.outputFormat(forBus: 0).channelCount > 0, engine.outputNode.outputFormat(forBus: 0).sampleRate > 0
        else { throw YondaError.Failed(message: "there is no sound output") }
        let source = AVAudioSourceNode(format: format) { _, _, frames, list in
            let sides = UnsafeMutableAudioBufferListPointer(list)
            guard sides.count == 2, let left = sides[0].mData, let right = sides[1].mData else { return kAudioUnitErr_FormatNotSupported }
            ring.read(
                left.assumingMemoryBound(to: Float.self), right.assumingMemoryBound(to: Float.self), frames: Int(frames),
                at: clock())
            return noErr
        }
        engine.attach(source)
        engine.connect(source, to: engine.mainMixerNode, format: format)
        return engine
    }

    func start(reading ring: SoundRing, changed: @escaping () -> Void) throws {
        // A new one each time: the last may have been made for another device.
        let engine = try Self.engine(reading: ring)
        watch = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { _ in changed() }
        self.engine = engine
        try engine.start()
    }

    func stop() {
        if let watch { NotificationCenter.default.removeObserver(watch) }
        watch = nil
        engine?.stop()
        engine = nil
    }
}
