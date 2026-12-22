import CoreMedia
import Foundation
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

/// One made-up window showing the test pattern, encoded exactly as a real window would be.
/// A click lights up the quarter it lands in and Escape clears it, so a test can tell from the
/// picture alone that input made the round trip. Needs no permissions.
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
        let encoder: H264Encoder
        let handedOver: HandedOver
        let timer: DispatchSourceTimer
        var lit: Int?
        var number: UInt64 = 0
        var forceKeyframe = true
        var mend = false
        init(encoder: H264Encoder, handedOver: HandedOver, timer: DispatchSourceTimer) {
            self.encoder = encoder
            self.handedOver = handedOver
            self.timer = timer
        }
    }

    private let queue = DispatchQueue(label: "yonda.host.test-pattern")
    private var captures: [UInt64: Capture] = [:]

    public func listWindows() throws -> [WindowInfo] {
        [WindowInfo(id: 1, title: "Test pattern", app: "Yonda", width: 640, height: 480, kind: .window)]
    }

    public func start(capture: UInt64, window: UInt32, options: CaptureOptions, sink: FrameSink) throws -> PictureFormat {
        guard window == 1 else { throw YondaError.Failed(message: "there is no window \(window)") }
        let framesPerSecond = Int(min(max(options.framesPerSecond ?? 30, 1), 60))
        let handedOver = HandedOver()
        guard
            let encoder = H264Encoder(
                width: Self.width, height: Self.height, framesPerSecond: framesPerSecond, bitRate: 4_000_000,
                output: handOver(to: sink, remembering: handedOver))
        else { throw YondaError.Failed(message: "could not start the video encoder") }

        let timer = DispatchSource.makeTimerSource(queue: queue)
        let state = Capture(encoder: encoder, handedOver: handedOver, timer: timer)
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

    public func stop(capture: UInt64) {
        queue.sync {
            guard let state = captures.removeValue(forKey: capture) else { return }
            state.timer.cancel()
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
