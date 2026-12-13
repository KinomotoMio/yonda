import CoreMedia
import Foundation
import VideoToolbox

/// Turns Yonda's H.264 stream back into pictures (BGRA, ready to draw or save).
/// Not thread-safe: feed it from one thread; pictures come out on that thread.
public final class H264Decoder {
    public typealias Output = (CVPixelBuffer) -> Void

    private let output: Output
    private var parameterSets: [Data] = []
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?

    public init(output: @escaping Output) {
        self.output = output
    }

    deinit {
        if let session { VTDecompressionSessionInvalidate(session) }
    }

    /// Returns false when the frame could not be decoded; the caller should then ask the host
    /// for a keyframe, since frames after a lost one build on it.
    @discardableResult
    public func decode(_ stream: Data, timestampUs: UInt64) -> Bool {
        var sps: Data?
        var pps: Data?
        var payload = Data()
        for unit in AnnexB.nalUnits(in: stream) {
            guard let header = unit.first else { continue }
            switch header & 0x1F {
            case 7: sps = unit
            case 8: pps = unit
            case 9: continue  // access unit delimiter: framing only
            default:
                var length = UInt32(unit.count).bigEndian
                withUnsafeBytes(of: &length) { payload.append(contentsOf: $0) }
                payload.append(unit)
            }
        }
        if let sps, let pps, [sps, pps] != parameterSets {
            guard configure(sps: sps, pps: pps) else { return false }
        }
        guard let session, let format, !payload.isEmpty else { return false }

        var block: CMBlockBuffer?
        let length = payload.count
        guard
            CMBlockBufferCreateWithMemoryBlock(
                allocator: nil, memoryBlock: nil, blockLength: length, blockAllocator: nil, customBlockSource: nil,
                offsetToData: 0, dataLength: length, flags: 0, blockBufferOut: &block) == kCMBlockBufferNoErr,
            let block, CMBlockBufferAssureBlockMemory(block) == kCMBlockBufferNoErr
        else { return false }
        let copied = payload.withUnsafeBytes {
            CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: length)
        }
        guard copied == kCMBlockBufferNoErr else { return false }

        var sample: CMSampleBuffer?
        var timing = CMSampleTimingInfo(
            duration: .invalid, presentationTimeStamp: CMTime(value: CMTimeValue(timestampUs), timescale: 1_000_000),
            decodeTimeStamp: .invalid)
        var size = length
        guard
            CMSampleBufferCreateReady(
                allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 1,
                sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sample) == noErr,
            let sample
        else { return false }

        // No flags: decoding is synchronous, so the handler has run by the time this returns.
        var decoded = false
        let output = self.output
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) {
            status, _, image, _, _ in
            if status == noErr, let image {
                decoded = true
                output(image)
            }
        }
        return status == noErr && decoded
    }

    private func configure(sps: Data, pps: Data) -> Bool {
        var newFormat: CMVideoFormatDescription?
        let status = sps.withUnsafeBytes { spsBytes in
            pps.withUnsafeBytes { ppsBytes in
                let pointers = [
                    spsBytes.bindMemory(to: UInt8.self).baseAddress!, ppsBytes.bindMemory(to: UInt8.self).baseAddress!,
                ]
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: nil, parameterSetCount: 2, parameterSetPointers: pointers,
                    parameterSetSizes: [sps.count, pps.count], nalUnitHeaderLength: 4, formatDescriptionOut: &newFormat)
            }
        }
        guard status == noErr, let newFormat else { return false }

        if let session { VTDecompressionSessionInvalidate(session) }
        session = nil
        let attributes: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any],
        ]
        var newSession: VTDecompressionSession?
        guard
            VTDecompressionSessionCreate(
                allocator: nil, formatDescription: newFormat, decoderSpecification: nil,
                imageBufferAttributes: attributes as CFDictionary, outputCallback: nil, decompressionSessionOut: &newSession)
                == noErr, let newSession
        else { return false }
        VTSessionSetProperty(newSession, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        session = newSession
        format = newFormat
        parameterSets = [sps, pps]
        return true
    }
}
