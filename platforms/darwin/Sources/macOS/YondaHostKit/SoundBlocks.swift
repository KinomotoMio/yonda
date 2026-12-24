import CoreAudio
import Foundation
import YondaAudio

/// Cuts sound that comes in buffers of any size into the 20 ms the core wants, and numbers
/// them by when they were captured, also through what is missing in between.
struct SoundBlocks {
    struct Block: Equatable {
        let number: UInt32
        /// When its first sample was captured, on the clock the buffers came with.
        let at: Int64
        /// Interleaved.
        let samples: [Float]
    }

    /// Buffers follow each other closely. More than this between two, and some are missing.
    private static let gap: Int64 = 40_000
    private static let blockSamples = SoundFormat.framesPerPacket * SoundFormat.channels
    private static let blockMicroseconds: Int64 = 20_000

    private var number: UInt32 = 0
    private var waiting: [Float] = []
    /// When what comes next was captured, if nothing is missing.
    private var expected: Int64?

    private static func microseconds(_ samples: Int) -> Int64 {
        Int64(samples / SoundFormat.channels) * 1_000_000 / Int64(SoundFormat.sampleRate)
    }

    /// `samples` are interleaved; the first was captured at `at`, in microseconds.
    mutating func add(_ samples: [Float], at: Int64) -> [Block] {
        var blocks: [Block] = []
        if let expected, at - expected > Self.gap {
            var missing = at - expected
            if !waiting.isEmpty {
                // What there is of the block begun goes out with silence after it.
                let rest = Self.blockSamples - waiting.count
                blocks.append(next(waiting + [Float](repeating: 0, count: rest), at: expected - Self.microseconds(waiting.count)))
                waiting = []
                missing -= Self.microseconds(rest)
            }
            number &+= UInt32(clamping: (missing + Self.blockMicroseconds / 2) / Self.blockMicroseconds)
        }
        // From each buffer anew, so that a device whose clock is a little off never seems to
        // have left something out.
        var start = at - Self.microseconds(waiting.count)
        expected = at + Self.microseconds(samples.count)
        waiting += samples
        var used = 0
        while waiting.count - used >= Self.blockSamples {
            blocks.append(next(Array(waiting[used..<used + Self.blockSamples]), at: start))
            used += Self.blockSamples
            start += Self.blockMicroseconds
        }
        waiting.removeFirst(used)
        return blocks
    }

    private mutating func next(_ samples: [Float], at: Int64) -> Block {
        defer { number &+= 1 }
        return Block(number: number, at: at, samples: samples)
    }
}

/// The samples of both channels in turn, as the encoder wants them, whether they came that way
/// or each channel by itself. One channel is given to both sides. Nil if it is not sound of
/// the shape that was asked for.
func interleaved(_ buffers: UnsafeMutableAudioBufferListPointer, of format: AudioStreamBasicDescription) -> [Float]? {
    guard format.mFormatID == kAudioFormatLinearPCM, format.mFormatFlags & kAudioFormatFlagIsFloat != 0,
        format.mBitsPerChannel == 32, format.mSampleRate == SoundFormat.sampleRate, let first = buffers.first
    else { return nil }
    let channels = buffers.map { buffer in
        UnsafeBufferPointer(
            start: buffer.mData?.assumingMemoryBound(to: Float.self),
            count: buffer.mData == nil ? 0 : Int(buffer.mDataByteSize) / MemoryLayout<Float>.size)
    }
    let together = max(Int(first.mNumberChannels), 1)
    let left = channels[0], right = channels.count > 1 ? channels[1] : left
    // Which sample of a frame is the right one: the second, if there are several in a buffer.
    let second = channels.count > 1 || together == 1 ? 0 : 1
    let frames = min(left.count, right.count) / together
    var samples = [Float]()
    samples.reserveCapacity(frames * 2)
    for frame in 0..<frames {
        samples.append(left[frame * together])
        samples.append(right[frame * together + second])
    }
    return samples
}
