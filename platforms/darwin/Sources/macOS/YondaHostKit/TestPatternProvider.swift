import CoreMedia
import Foundation
import YondaAudio
import YondaCore
import YondaVideo

func hostClockMicroseconds() -> UInt64 {
    UInt64(Date().timeIntervalSince1970 * 1_000_000)
}

/// The frames a capture handed over lately, by the timestamp each was handed over with: the
/// core says which of them the client decoded by that, and the encoder knows them by its own.
final class HandedOver: @unchecked Sendable {
    private let lock = NSLock()
    private var frames: [(us: UInt64, encoded: CMTime)] = []

    func add(us: UInt64, encoded: CMTime) {
        lock.withLock {
            frames.append((us, encoded))
            if frames.count > 600 { frames.removeFirst(frames.count - 600) }
        }
    }

    /// The encoder's timestamp of the frame handed over with `us`. Frames before it are
    /// forgotten: the client says what it decoded in order.
    func encoded(us: UInt64) -> CMTime? {
        lock.withLock {
            guard let index = frames.firstIndex(where: { $0.us == us }) else { return nil }
            let encoded = frames[index].encoded
            frames.removeFirst(index + 1)
            return encoded
        }
    }
}

/// What an encoder's output does with a frame for a capture: hands it to the core, and
/// remembers it for when the core says the client decoded it.
func handOver(to sink: FrameSink, remembering handedOver: HandedOver) -> H264Encoder.Output {
    { data, keyframe, mends, encoded in
        let us = hostClockMicroseconds()
        handedOver.add(us: us, encoded: encoded)
        sink.frame(keyframe: keyframe, mends: mends, timestampUs: us, data: data)
    }
}

/// A made-up window showing the test pattern, encoded exactly as a real window would be.
/// A click lights up the quarter it lands in and Escape clears it, so a test can tell from the
/// picture alone that input made the round trip. It sounds too, a single tone, which is only
/// ever sent. Needs no permissions.
///
/// Beside it are windows with the same picture that say what they do when they are to be closed.
///
/// When `busy`, part of the picture is static that changes every frame, so the stream uses
/// all the bits it is allowed: for testing a connection that cannot carry them.
public final class TestPatternProvider: WindowProvider, @unchecked Sendable {
    private static let width = 1280, height = 960

    private let busy: Bool

    public init(busy: Bool = false) {
        self.busy = busy
    }

    private final class Capture {
        let window: UInt32
        let encoder: H264Encoder
        let handedOver: HandedOver
        let timer: DispatchSourceTimer
        let sink: FrameSink
        var sound: Sound?
        var lit: Int?
        var number: UInt64 = 0
        var forceKeyframe = true
        var mend = false
        init(window: UInt32, encoder: H264Encoder, handedOver: HandedOver, timer: DispatchSourceTimer, sink: FrameSink) {
            self.window = window
            self.encoder = encoder
            self.handedOver = handedOver
            self.timer = timer
            self.sink = sink
        }
    }

    /// The tone of one capture, in as many packets as time has passed for.
    private final class Sound {
        let encoder: OpusEncoder
        let timer: DispatchSourceTimer
        private var tone = Tone()
        private var number: UInt32 = 0
        private let began = DispatchTime.now()

        init?(bitRate: Int, sink: FrameSink, queue: DispatchQueue) {
            guard let encoder = OpusEncoder(bitRate: bitRate) else { return nil }
            self.encoder = encoder
            timer = DispatchSource.makeTimerSource(queue: queue)
            timer.setEventHandler { [weak self] in self?.send(to: sink) }
            timer.schedule(deadline: began + .milliseconds(20), repeating: .milliseconds(20), leeway: .milliseconds(1))
            timer.resume()
        }

        deinit { timer.cancel() }

        private func send(to sink: FrameSink) {
            let passed = (DispatchTime.now().uptimeNanoseconds - began.uptimeNanoseconds) / 20_000_000
            while number < passed {
                let samples = tone.next()
                if let data = encoder.encode(samples) {
                    sink.sound(
                        number: number, timestampUs: hostClockMicroseconds(), data: data, peak: Tone.peak(of: samples))
                }
                number += 1
            }
        }
    }

    private let queue = DispatchQueue(label: "yonda.host.test-pattern")
    private var captures: [UInt64: Capture] = [:]

    /// What each of the windows beside the first does when it is to be closed.
    private static let others: [(id: UInt32, title: String, came: ActCame)] = [
        (2, "Closes", .done), (3, "Asks first", .asks), (4, "Stays", .stays), (5, "On another desktop", .elsewhere),
        (6, "With an agent", .agent),
    ]
    private var closed: Set<UInt32> = []

    public func listWindows() throws -> [WindowInfo] {
        let closed = queue.sync { self.closed }
        let others = Self.others.filter { !closed.contains($0.id) }.map {
            WindowInfo(
                id: $0.id, title: $0.title, app: $0.title, width: 640, height: 480, kind: .window,
                deeds: ["close", "quit"])
        }
        return [WindowInfo(id: 1, title: "Test pattern", app: "Yonda", width: 640, height: 480, kind: .window)] + others
    }

    /// Quitting is closing here: each is an application of its own.
    public func act(window: UInt32, app: String, what: String, sure: Bool) throws -> Acted {
        guard let listed = try listWindows().first(where: { $0.id == window }), listed.app == app else {
            return Acted(came: .gone)
        }
        guard listed.deeds.contains(what), let other = Self.others.first(where: { $0.id == window }) else {
            throw YondaError.Failed(message: "this window has nothing to \(what)")
        }
        if other.came == .agent, !sure { return Acted(came: .agent, message: "Codex") }
        guard other.came == .done || other.came == .agent else { return Acted(came: other.came) }
        let shown = queue.sync {
            closed.insert(window)
            return captures.values.filter { $0.window == window }.map(\.sink)
        }
        for sink in shown { sink.ended(reason: "the window was closed") }
        return Acted(came: .done)
    }

    public func start(capture: UInt64, window: UInt32, options: CaptureOptions, sink: FrameSink) throws -> PictureFormat {
        guard try listWindows().contains(where: { $0.id == window }) else { throw YondaError.Failed(message: "there is no window \(window)") }
        let framesPerSecond = Int(min(max(options.framesPerSecond ?? 30, 1), 60))
        let handedOver = HandedOver()
        guard
            let encoder = H264Encoder(
                width: Self.width, height: Self.height, framesPerSecond: framesPerSecond, bitRate: 4_000_000,
                output: handOver(to: sink, remembering: handedOver))
        else { throw YondaError.Failed(message: "could not start the video encoder") }

        let timer = DispatchSource.makeTimerSource(queue: queue)
        let state = Capture(window: window, encoder: encoder, handedOver: handedOver, timer: timer, sink: sink)
        let busy = busy
        timer.setEventHandler {
            state.number += 1
            guard
                let picture = TestPattern.make(
                    width: Self.width, height: Self.height, lit: state.lit, noise: busy ? state.number : nil)
            else { return }
            state.encoder.encode(
                picture, timestamp: CMClockGetTime(CMClockGetHostTimeClock()), forceKeyframe: state.forceKeyframe,
                mend: state.mend)
            state.forceKeyframe = false
            state.mend = false
        }
        timer.schedule(deadline: .now(), repeating: 1.0 / Double(framesPerSecond))
        queue.sync { captures[capture] = state }
        timer.resume()
        return PictureFormat(width: UInt32(Self.width), height: UInt32(Self.height), codec: "h264")
    }

    public func comeForward(capture: UInt64) {}

    public func stop(capture: UInt64) {
        queue.sync {
            guard let state = captures.removeValue(forKey: capture) else { return }
            state.timer.cancel()
            state.sound = nil
            state.encoder.finish()
        }
    }

    public func input(capture: UInt64, event: InputEvent) throws {
        queue.sync {
            guard let state = captures[capture] else { return }
            switch event {
            case .pointerDown(let x, let y, _, _):
                state.lit = TestPattern.quarter(atX: x, y: y)
                // Said out loud so a test driving the viewer's window can check where a click landed.
                print("test pattern: click in quarter \(state.lit ?? -1)")
                fflush(stdout)
            case .key(let usage, let down, _) where down && usage == 0x29:  // Escape
                state.lit = nil
            default:
                break
            }
        }
    }

    public func hear(capture: UInt64, bitrate: UInt32?) throws {
        try queue.sync {
            guard let state = captures[capture] else { return }
            guard let bitrate else {
                state.sound = nil
                return
            }
            if let sound = state.sound {
                sound.encoder.setBitRate(Int(bitrate))
            } else {
                state.sound = Sound(bitRate: Int(bitrate), sink: state.sink, queue: queue)
                if state.sound == nil { throw YondaError.Failed(message: "could not start the sound encoder") }
            }
        }
    }

    public func clipboardChanges() -> UInt64? { nil }
    public func clipboard() -> Clipboard { Clipboard(text: nil, png: nil) }

    public func requestKeyframe(capture: UInt64) {
        queue.async { self.captures[capture]?.forceKeyframe = true }
    }

    public func willMend(capture: UInt64) {
        queue.async { self.captures[capture]?.encoder.keepForMending() }
    }

    public func decoded(capture: UInt64, timestampUs: UInt64) {
        queue.async {
            guard let state = self.captures[capture], let encoded = state.handedOver.encoded(us: timestampUs)
            else { return }
            state.encoder.decoded(timestamp: encoded)
        }
    }

    public func requestMend(capture: UInt64) {
        queue.async { self.captures[capture]?.mend = true }
    }

    public func setRate(capture: UInt64, bitrate: UInt32, framesPerSecond: UInt32) {
        queue.async {
            guard let state = self.captures[capture] else { return }
            state.encoder.setRate(bitRate: Int(bitrate), framesPerSecond: Int(framesPerSecond))
            state.timer.schedule(deadline: .now(), repeating: 1.0 / Double(max(framesPerSecond, 1)))
        }
    }
}
