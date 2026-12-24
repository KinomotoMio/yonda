import AudioToolbox
import Foundation

/// The one shape sound has between two machines, before and after its packets: interleaved
/// 32-bit floating point.
public enum SoundFormat {
    public static let sampleRate = 48_000.0
    public static let channels = 2
    /// 20 ms.
    public static let framesPerPacket = 960

    static var pcm: AudioStreamBasicDescription {
        let frame = UInt32(channels * MemoryLayout<Float>.size)
        return AudioStreamBasicDescription(
            mSampleRate: sampleRate, mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked, mBytesPerPacket: frame,
            mFramesPerPacket: 1, mBytesPerFrame: frame, mChannelsPerFrame: UInt32(channels), mBitsPerChannel: 32,
            mReserved: 0)
    }

    static var opus: AudioStreamBasicDescription {
        AudioStreamBasicDescription(
            mSampleRate: sampleRate, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
            mFramesPerPacket: UInt32(framesPerPacket), mBytesPerFrame: 0, mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: 0, mReserved: 0)
    }
}

/// The system's converter, given one packet or one block at a time and nothing more.
private final class Converter {
    /// What the input says when it has given what there was: not an error of the converter's.
    private static let nothingMore: OSStatus = 1

    private struct Input {
        var bytes: UnsafeMutableRawPointer?
        var count: UInt32
        var packets: UInt32
        /// Only what is encoded has one.
        var description: UnsafeMutablePointer<AudioStreamPacketDescription>?
    }

    let converter: AudioConverterRef

    init?(from: AudioStreamBasicDescription, to: AudioStreamBasicDescription) {
        var from = from, to = to, made: AudioConverterRef?
        guard AudioConverterNew(&from, &to, &made) == noErr, let made else { return nil }
        converter = made
    }

    deinit { AudioConverterDispose(converter) }

    /// Fills `output` with at most `packets` packets made of `input`. Returns how many there
    /// were and how many bytes, or nil if it could make nothing of the input.
    func convert(
        _ input: UnsafeMutableRawBufferPointer, packets: Int, isEncoded: Bool,
        into output: UnsafeMutableRawBufferPointer, atMost most: Int
    ) -> (packets: Int, bytes: Int)? {
        var whole = AudioStreamPacketDescription(
            mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(input.count))
        var list = AudioBufferList(
            mNumberBuffers: 1,
            mBuffers: AudioBuffer(
                mNumberChannels: UInt32(SoundFormat.channels), mDataByteSize: UInt32(output.count),
                mData: output.baseAddress))
        var made = UInt32(most)
        // Of what comes out only the packets of an encoder have a description.
        var described = AudioStreamPacketDescription()
        let status = withUnsafeMutablePointer(to: &whole) { whole in
            withUnsafeMutablePointer(to: &described) { described in
                var given = Input(
                    bytes: input.baseAddress, count: UInt32(input.count), packets: UInt32(packets),
                    description: isEncoded ? whole : nil)
                return AudioConverterFillComplexBuffer(
                    converter,
                    { _, count, list, descriptions, context in
                        guard let given = context?.assumingMemoryBound(to: Input.self), given.pointee.packets > 0 else {
                            count.pointee = 0
                            return Converter.nothingMore
                        }
                        list.pointee.mBuffers.mData = given.pointee.bytes
                        list.pointee.mBuffers.mDataByteSize = given.pointee.count
                        list.pointee.mBuffers.mNumberChannels = UInt32(SoundFormat.channels)
                        count.pointee = given.pointee.packets
                        descriptions?.pointee = given.pointee.description
                        given.pointee.packets = 0
                        return noErr
                    }, &given, &made, &list, isEncoded ? nil : described)
            }
        }
        guard status == noErr || status == Self.nothingMore else { return nil }
        return (Int(made), Int(list.mBuffers.mDataByteSize))
    }
}

/// Makes a packet of each 20 ms. To be used from one thread at a time.
public final class OpusEncoder {
    private let converter: Converter
    private var output = [UInt8](repeating: 0, count: 4096)

    public init?(bitRate: Int) {
        guard let converter = Converter(from: SoundFormat.pcm, to: SoundFormat.opus) else { return nil }
        self.converter = converter
        setBitRate(bitRate)
    }

    /// Also while it runs.
    public func setBitRate(_ bitRate: Int) {
        var bits = UInt32(clamping: bitRate)
        AudioConverterSetProperty(
            converter.converter, kAudioConverterEncodeBitRate, UInt32(MemoryLayout<UInt32>.size), &bits)
    }

    /// `samples` is 960 frames of both channels. Nil if no packet comes of it.
    public func encode(_ samples: [Float]) -> Data? {
        precondition(samples.count == SoundFormat.framesPerPacket * SoundFormat.channels)
        var samples = samples
        let made = samples.withUnsafeMutableBytes { input in
            output.withUnsafeMutableBytes { output in
                converter.convert(
                    input, packets: SoundFormat.framesPerPacket, isEncoded: false, into: output, atMost: 1)
            }
        }
        guard let made, made.packets == 1, made.bytes > 0 else { return nil }
        return Data(output.prefix(made.bytes))
    }
}

/// Makes 20 ms of each packet, and of a packet that did not come something that may pass for
/// it. The very first gives a little less. To be used from one thread at a time.
public final class OpusDecoder {
    private let converter: Converter
    private var output = [Float](repeating: 0, count: SoundFormat.framesPerPacket * SoundFormat.channels)

    public init?() {
        guard let converter = Converter(from: SoundFormat.opus, to: SoundFormat.pcm) else { return nil }
        self.converter = converter
    }

    /// The frames of both channels, none if it is not a packet.
    public func decode(_ packet: Data) -> [Float] {
        var packet = [UInt8](packet)
        // Somewhere to point to, also when there is nothing there.
        let count = packet.count
        if packet.isEmpty { packet = [0] }
        let made = packet.withUnsafeMutableBytes { input in
            output.withUnsafeMutableBytes { output in
                converter.convert(
                    UnsafeMutableRawBufferPointer(rebasing: input.prefix(count)), packets: 1, isEncoded: true,
                    into: output, atMost: SoundFormat.framesPerPacket)
            }
        }
        guard let made else { return [] }
        return Array(output.prefix(made.packets * SoundFormat.channels))
    }

    /// In the place of a packet that is missing: the decoder goes on from what came before.
    public func conceal() -> [Float] { decode(Data()) }
}
