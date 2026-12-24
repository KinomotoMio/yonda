import Foundation

/// A sound whose content can be checked by a program, as `TestPattern` is for pictures: one
/// tone at a quarter of full scale. Used to test the whole path without anything to hear.
public struct Tone {
    public static let frequency = 1000.0
    public static let level: Float = 0.25

    private var frame = 0

    public init() {}

    /// The next 20 ms, the same in both channels.
    public mutating func next() -> [Float] {
        let from = frame
        // A whole second is a whole number of waves, so it can begin again there.
        frame = (frame + SoundFormat.framesPerPacket) % Int(SoundFormat.sampleRate)
        return (from..<from + SoundFormat.framesPerPacket).flatMap { frame in
            let sample = Self.level * Float(sin(2 * .pi * Self.frequency * Double(frame) / SoundFormat.sampleRate))
            return [sample, sample]
        }
    }

    /// The loudest there is in `samples`.
    public static func peak(of samples: [Float]) -> Float {
        samples.reduce(0) { max($0, abs($1)) }
    }

    /// How many waves a second there are in the first channel of `samples`, by the middle one
    /// of the times it takes to go up through zero again: what was made up for a few missing
    /// packets does not count. Nil if it does so less than twice.
    public static func frequency(of samples: [Float]) -> Double? {
        let channel = stride(from: 0, to: samples.count, by: SoundFormat.channels).map { samples[$0] }
        var crossings: [Double] = []
        for (index, (before, after)) in zip(channel, channel.dropFirst()).enumerated() where before < 0 && after >= 0 {
            crossings.append(Double(index) + Double(before / (before - after)))
        }
        let waves = zip(crossings, crossings.dropFirst()).map { $1 - $0 }.sorted()
        return waves.isEmpty ? nil : SoundFormat.sampleRate / waves[waves.count / 2]
    }
}
