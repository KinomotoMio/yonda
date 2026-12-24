import AVFAudio
import Foundation
import Synchronization
import Testing
import YondaAudio
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// Plays nothing, and remembers what it was to play.
final class TestPlayer: SoundPlaying {
    private(set) var next: (() -> SoundTurn)?
    func play(_ next: @escaping () -> SoundTurn) { self.next = next }
    func stop() { next = nil }
}

/// The player's engine without a device: nothing can be heard, and time passes only here. It
/// asks for 512 frames at once, as a device does, and the feed is looked after every 5 ms.
private final class Listening {
    let feed: SoundFeed
    private let engine = AVAudioEngine()
    private let clock = Mutex<UInt64>(1_000_000_000)
    private let buffer: AVAudioPCMBuffer
    private var rendered = 0
    private var filled = 0
    private(set) var heard: [Float] = []

    init() throws {
        feed = try #require(SoundFeed())
        let format = try #require(AVAudioFormat(standardFormatWithSampleRate: 48_000, channels: 2))
        try engine.enableManualRenderingMode(.offline, format: format, maximumFrameCount: 512)
        buffer = try #require(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 512))
        _ = try DeviceOutput.engine(engine, reading: feed.ring) { [unowned self] in clock.withLock { $0 } }
        try engine.start()
    }

    /// Lets so much time pass. `isHeldUp`: nobody looks after the feed meanwhile.
    func pass(milliseconds: Int, isHeldUp: Bool = false, next: () -> SoundTurn = { .rest }) throws {
        for _ in 0..<milliseconds {
            let now = clock.withLock { $0 += 1_000_000; return $0 }
            filled += 1
            if filled % 5 == 0, !isHeldUp { _ = feed.fill(at: now, next: next) }
            while Double(rendered) / 48 < Double(filled) {
                #expect(try engine.renderOffline(512, to: buffer) == .success)
                rendered += 512
                let sides = try #require(buffer.floatChannelData)
                heard += (0..<512).flatMap { [sides[0][$0], sides[1][$0]] }
            }
        }
    }

    func take() -> [Float] {
        defer { heard = [] }
        return heard
    }
}

private struct Tones {
    private let encoder = OpusEncoder(bitRate: 96_000)
    private var tone = Tone()
    mutating func next(speed: Double = 1) throws -> SoundTurn {
        let data = encoder?.encode(tone.next())
        return .packet(data: try #require(data), speed: speed)
    }
}

private func level(_ samples: some Collection<Float>) -> Float {
    (samples.reduce(0) { $0 + $1 * $1 } / Float(max(samples.count, 1))).squareRoot()
}

/// The quietest and the loudest of the stretches of 2 ms, each two whole waves of the tone.
private func levels(_ samples: [Float]) -> (least: Float, most: Float) {
    let all = stride(from: 0, to: samples.count - 191, by: 192).map { level(samples[$0..<$0 + 192]) }
    return (all.min() ?? 0, all.max() ?? 0)
}

/// How far one frame is from the next at most. In the tone itself it is 0.033.
private func step(_ samples: [Float]) -> Float {
    zip(samples, samples.dropFirst(2)).map { abs($0 - $1) }.max() ?? 0
}

@Suite struct SoundPlayerTests {
    private let whole = Tone.level / Float(2).squareRoot()

    @Test(arguments: [1, 1.005, 0.995]) func aToneIsPlayedWithoutAGap(speed: Double) throws {
        let listening = try Listening()
        var tones = Tones(), asked = 0
        let packets = try (0..<120).map { _ in try tones.next(speed: speed) }
        try listening.pass(milliseconds: 200) {
            defer { asked += 1 }
            return packets[asked]
        }
        _ = listening.take()
        let before = asked
        try listening.pass(milliseconds: 1000) {
            defer { asked += 1 }
            return packets[asked]
        }
        #expect(abs(asked - before - 50) <= 1, "it asks as fast as it plays")
        let heard = listening.take(), (least, most) = levels(heard)
        #expect(abs(least - whole) < 0.01 && abs(most - whole) < 0.01, "\(least) to \(most)")
        #expect(step(heard) < 0.036, "\(step(heard))")
        let frequency = try #require(Tone.frequency(of: heard))
        #expect(abs(frequency - 1000 * speed) < 0.5, "\(frequency)")
    }

    /// Asked too early the core has nothing yet, and too late it passes over something.
    @Test func itAsksAtAnEvenPace() throws {
        let listening = try Listening()
        var tones = Tones(), time = 0, asked: [Int] = []
        let packets = try (0..<60).map { _ in try tones.next() }
        for _ in 0..<1000 {
            time += 1
            try listening.pass(milliseconds: 1) {
                asked.append(time)
                return packets[asked.count - 1]
            }
        }
        let late = asked.enumerated().map { $1 - $0 * 20 }.dropFirst(3)
        let spread = try #require(late.max()) - #require(late.min())
        #expect(spread <= 6, "\(asked)")
    }

    @Test func whatIsMissingIsMadeUpFor() throws {
        let listening = try Listening()
        var tones = Tones(), asked = 0
        let packets = try (0..<60).map { try $0 == 30 ? .conceal : tones.next() }
        try listening.pass(milliseconds: 1000) {
            defer { asked += 1 }
            return packets[asked]
        }
        let heard = listening.take()
        let (least, _) = levels(Array(heard[(heard.count / 4)...]))
        #expect(least > 0.05, "there is no hole: \(least)")
    }

    @Test func itEndsAndBeginsWithoutAClickAndIsSilentBetween() throws {
        let listening = try Listening()
        var tones = Tones()
        for _ in 0..<3 {
            var asked = 0
            let packets = try (0..<50).map { _ in try tones.next() }
            try listening.pass(milliseconds: 500) {
                defer { asked += 1 }
                return packets[asked]
            }
            try listening.pass(milliseconds: 150)
            let heard = listening.take()
            #expect(levels(heard).most > whole - 0.01)
            #expect(heard.suffix(4800).allSatisfy { $0 == 0 })
            #expect(step(heard) < 0.04, "\(step(heard))")
        }
    }

    @Test func heldUpItFadesAndGoesOnWithoutABurst() throws {
        let listening = try Listening()
        var tones = Tones(), asked = 0
        let packets = try (0..<80).map { _ in try tones.next() }
        func next() -> SoundTurn {
            defer { asked += 1 }
            return packets[asked]
        }
        try listening.pass(milliseconds: 300, next: next)
        try listening.pass(milliseconds: 200, isHeldUp: true, next: next)
        let before = asked
        try listening.pass(milliseconds: 5, next: next)
        #expect(asked == before + 1)
        try listening.pass(milliseconds: 295, next: next)
        #expect(asked - before <= 17, "\(asked - before)")
        let heard = listening.take()
        #expect(step(heard) < 0.04, "\(step(heard))")
        #expect(levels(heard).least == 0)
        #expect(level(heard.suffix(9600)) > whole - 0.01)
    }

    @Test func theRingKeepsWhatFitsAndGivesItInOrder() {
        let ring = SoundRing()
        var (left, right) = ([Float](repeating: 9, count: 1000), [Float](repeating: 9, count: 1000))
        for round in 0..<40 {
            ring.write((0..<1000).flatMap { [Float(round * 1000 + $0), -Float(round * 1000 + $0)] })
            #expect(ring.count == 1000)
            ring.read(&left, &right, frames: 1000, at: 1)
            #expect(left == (0..<1000).map { Float(round * 1000 + $0) })
            #expect(right == left.map { -$0 })
        }
        ring.write([Float](repeating: 1, count: 2 * (SoundRing.capacity + 500)))
        #expect(ring.count == SoundRing.capacity)
        // 480 frames are 10 ms, of which half have been played after 5.
        ring.read(&left, &right, frames: 480, at: 1_000_000_000)
        #expect(ring.remaining(at: 1_000_000_000) == ring.count)
        #expect(ring.remaining(at: 1_005_000_000) == ring.count - 240)
        #expect(ring.remaining(at: 1_900_000_000) == ring.count - 480)
    }
}

/// Counts instead of opening a device. It asks once, a little later than the player looks, as
/// a device does that has a thread of its own.
private final class TestOutput: SoundOutput, @unchecked Sendable {
    struct Calls {
        var starts = 0, stops = 0, failures = 0
        var changed: (() -> Void)?
    }
    let calls = Mutex(Calls())
    func start(reading ring: SoundRing, changed: @escaping () -> Void) throws {
        var (left, right) = ([Float](repeating: 0, count: 8), [Float](repeating: 0, count: 8))
        ring.read(&left, &right, frames: 8, at: DispatchTime.now().uptimeNanoseconds + 1_000_000_000)
        try calls.withLock {
            $0.starts += 1
            $0.changed = changed
            if $0.failures > 0 {
                $0.failures -= 1
                throw YondaError.Failed(message: "no device")
            }
        }
    }
    func stop() { calls.withLock { $0.stops += 1 } }
}

@Suite struct SoundOutputTests {
    private func eventually(_ what: () -> Bool) async throws {
        for _ in 0..<400 where !what() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(what())
    }

    @Test func theDeviceIsOpenOnlyWhileThereIsSomethingToPlay() async throws {
        let output = TestOutput(), asked = Mutex(0)
        let player = SoundPlayer(output: output)
        try await Task.sleep(for: .milliseconds(20))
        #expect(output.calls.withLock { $0.starts } == 0)
        let next: () -> SoundTurn = {
            asked.withLock { $0 += 1 }
            return .rest
        }
        player.play(next)
        player.play(next)
        try await eventually { asked.withLock { $0 } > 0 }
        #expect(output.calls.withLock { $0.starts } == 1)

        // Another device, or the same one at another rate.
        output.calls.withLock { $0.changed }?()
        try await eventually { output.calls.withLock { $0.starts } == 2 }
        #expect(output.calls.withLock { $0.stops } == 1)

        player.stop()
        try await eventually { output.calls.withLock { $0.stops } == 2 }
        let before = asked.withLock { $0 }
        output.calls.withLock { $0.changed }?()
        try await Task.sleep(for: .milliseconds(50))
        #expect(output.calls.withLock { $0.starts } == 2, "it is not wanted any more")
        #expect(asked.withLock { $0 } == before)
        player.play(next)
        try await eventually { output.calls.withLock { $0.starts } == 3 }
        player.stop()
    }

    @Test func withoutADeviceItTriesAgainOnlyWhileItIsWanted() async throws {
        let output = TestOutput()
        output.calls.withLock { $0.failures = 1 }
        let player = SoundPlayer(output: output)
        player.play { .rest }
        player.play { .rest }
        try await eventually { output.calls.withLock { $0.starts } == 1 }
        try await Task.sleep(for: .milliseconds(50))
        #expect(output.calls.withLock { $0.starts } == 1)
        player.stop()
        player.play { .rest }
        try await eventually { output.calls.withLock { $0.starts } == 2 }
        player.stop()
    }

    /// This device asks for nothing more either, which is no reason to keep at it.
    @Test func afterFiveSecondsOfNothingItClosesUntilThereIsSomethingAgain() async throws {
        let output = TestOutput()
        let player = SoundPlayer(output: output)
        player.play { .rest }
        try await Task.sleep(for: .seconds(4))
        #expect(output.calls.withLock { $0.starts - $0.stops } == 1)
        try await eventually { output.calls.withLock { $0.starts == $0.stops } }
        try await Task.sleep(for: .milliseconds(2500))
        let calls = output.calls.withLock { ($0.starts, $0.stops) }
        #expect(calls.0 == calls.1)
        player.play { .rest }
        try await eventually { output.calls.withLock { $0.starts } == calls.0 + 1 }
        player.stop()
    }
}
