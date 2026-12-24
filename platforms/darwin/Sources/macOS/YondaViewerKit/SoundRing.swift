import Foundation
import Synchronization
import YondaAudio

/// Sound on its way from the queue that decodes it to the thread of the output device, which
/// must never wait: nothing here locks or allocates. One thread writes and one reads.
final class SoundRing: @unchecked Sendable {
    /// Frames, of both channels each. A third of a second, of which little is ever used.
    static let capacity = 16_384
    /// How long sound takes to fade where it breaks off: 5 ms, so that it does not click.
    static let fade = 240

    private let samples = UnsafeMutableBufferPointer<Float>.allocate(capacity: capacity * SoundFormat.channels)
    /// Frames since the beginning.
    private let written = Atomic<Int>(0)
    private let taken = Atomic<Int>(0)
    /// When the device last asked, in nanoseconds, and for how many frames.
    private let askedAt = Atomic<UInt64>(0)
    private let askedFor = Atomic<Int>(0)
    /// The reader's own: what it gave last, and for how long it has had nothing since.
    private var last: (Float, Float) = (0, 0)
    private var missing = 0

    init() { samples.initialize(repeating: 0) }
    deinit { samples.deallocate() }

    var count: Int { written.load(ordering: .acquiring) - taken.load(ordering: .acquiring) }

    /// When the device last asked. 0 if it has not yet.
    var lastAsked: UInt64 { askedAt.load(ordering: .acquiring) }

    /// What is left to play at this moment. The device takes many frames at once and plays them
    /// one after the other, so this falls evenly where `count` falls in steps.
    func remaining(at now: UInt64) -> Int {
        let since = now - min(now, askedAt.load(ordering: .acquiring))
        let played = Int(min(since, 1_000_000_000)) * Int(SoundFormat.sampleRate) / 1_000_000_000
        return count - min(played, askedFor.load(ordering: .acquiring))
    }

    /// Interleaved. What there is no room for is left out.
    func write(_ new: [Float]) {
        let from = written.load(ordering: .relaxed)
        let frames = min(new.count / SoundFormat.channels, Self.capacity - (from - taken.load(ordering: .acquiring)))
        for index in 0..<max(frames, 0) * SoundFormat.channels {
            samples[(from * SoundFormat.channels + index) % samples.count] = new[index]
        }
        written.store(from + max(frames, 0), ordering: .releasing)
    }

    /// Fills both channels, with what is left of the last sound fading if there is not enough.
    func read(_ left: UnsafeMutablePointer<Float>, _ right: UnsafeMutablePointer<Float>, frames: Int, at now: UInt64) {
        let from = taken.load(ordering: .relaxed)
        let there = min(frames, written.load(ordering: .acquiring) - from)
        for frame in 0..<there {
            let place = (from + frame) % Self.capacity * SoundFormat.channels
            left[frame] = samples[place]
            right[frame] = samples[place + 1]
        }
        if there > 0 {
            last = (left[there - 1], right[there - 1])
            missing = 0
        }
        for frame in there..<frames {
            missing = min(missing + 1, Self.fade)
            let level = 1 - Float(missing) / Float(Self.fade)
            left[frame] = last.0 * level
            right[frame] = last.1 * level
        }
        // Said before it is taken, so that in between there seems to be more left, not less.
        askedFor.store(frames, ordering: .releasing)
        askedAt.store(now, ordering: .releasing)
        taken.store(from + there, ordering: .releasing)
    }
}
