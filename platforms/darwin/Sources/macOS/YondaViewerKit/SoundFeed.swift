import Foundation
import YondaAudio
import YondaCore

/// Keeps a ring filled a little ahead of what is played: asks the core what comes next, decodes
/// it or has something made up, and plays it as fast as the core says. Told the time, and used
/// from one thread at a time.
final class SoundFeed {
    /// Decoded ahead, in frames: 30 ms.
    static let ahead = 1440
    /// Played of silence before asking again whether there is something: 5 ms.
    private static let pause = SoundRing.fade

    let ring = SoundRing()
    private let decoder: OpusDecoder
    private var stretch = Stretch()
    private var last: (Float, Float) = (0, 0)
    /// Frames since sound began again after there was none.
    private var sounding = 0

    init?() {
        guard let decoder = OpusDecoder() else { return nil }
        self.decoder = decoder
    }

    /// To be called every few milliseconds. Asks once at most: whoever asks for much at once
    /// to catch up after a hold-up is told of packets that have yet to come. Returns whether
    /// there is any sound, or nil if it did not ask.
    func fill(at now: UInt64, next: () -> SoundTurn) -> Bool? {
        if ring.count == 0 {
            // At the beginning, or held up for so long that the ring ran dry and the sound has
            // faded in there.
            last = (0, 0)
            sounding = 0
            ring.write([Float](repeating: 0, count: Self.ahead * SoundFormat.channels))
        }
        guard ring.remaining(at: now) <= Self.ahead else { return nil }
        switch next() {
        case .packet(let data, let speed): play(decoder.decode(data), speed: speed)
        case .conceal: play(decoder.conceal(), speed: 1)
        case .rest:
            rest()
            return false
        }
        return true
    }

    private func play(_ samples: [Float], speed: Double) {
        var samples = stretch.apply(samples, speed: speed)
        // What begins in the middle of a wave would click.
        for index in samples.indices {
            let frame = sounding + index / SoundFormat.channels
            if frame >= SoundRing.fade { break }
            samples[index] *= Float(frame) / Float(SoundRing.fade)
        }
        sounding += samples.count / SoundFormat.channels
        if samples.count >= 2 { last = (samples[samples.count - 2], samples[samples.count - 1]) }
        ring.write(samples)
    }

    private func rest() {
        ring.write((1...Self.pause).flatMap { frame -> [Float] in
            let level = 1 - Float(frame) / Float(Self.pause)
            return [last.0 * level, last.1 * level]
        })
        last = (0, 0)
        sounding = 0
        stretch = Stretch()
    }
}

/// Plays sound a little faster or slower, by a curve through the four samples around each
/// moment. Goes on where it was from one piece to the next, so that there is no seam.
struct Stretch {
    /// The frames that are still needed, and where in them the next moment is. The first is
    /// only there to have one before the beginning.
    private var held = [Float](repeating: 0, count: SoundFormat.channels)
    private var place = 1.0

    mutating func apply(_ samples: [Float], speed: Double) -> [Float] {
        let channels = SoundFormat.channels
        held += samples
        let frames = held.count / channels
        var made: [Float] = []
        made.reserveCapacity(Int(Double(samples.count) / speed) + 2 * channels)
        while Int(place) + 2 < frames {
            let frame = Int(place), part = Float(place - Double(frame))
            for channel in 0..<channels {
                let at = frame * channels + channel
                let (a, b, c, d) = (held[at - channels], held[at], held[at + channels], held[at + 2 * channels])
                let first = (c - a) / 2
                let second = a - 2.5 * b + 2 * c - d / 2
                let third = (d - a) / 2 + 1.5 * (b - c)
                made.append(((third * part + second) * part + first) * part + b)
            }
            place += speed
        }
        let done = max(min(Int(place) - 1, frames), 0)
        held.removeFirst(done * channels)
        place -= Double(done)
        return made
    }
}
