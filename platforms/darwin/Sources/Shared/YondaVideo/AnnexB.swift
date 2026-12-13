import CoreMedia
import Foundation

/// H.264 as Yonda sends it: an Annex B byte stream (NAL units separated by start codes),
/// with the parameter sets in front of every keyframe. Apple's encoder and decoder speak the
/// other dialect (length-prefixed units, parameter sets on the side), so this converts.
public enum AnnexB {
    private static let startCode: [UInt8] = [0, 0, 0, 1]

    /// The NAL units of a byte stream, without their start codes.
    public static func nalUnits(in data: Data) -> [Data] {
        let bytes = [UInt8](data)
        var units: [Data] = []
        var unitStart: Int?
        var index = 0
        while index + 2 < bytes.count {
            let isShort = bytes[index] == 0 && bytes[index + 1] == 0 && bytes[index + 2] == 1
            let isLong = !isShort && index + 3 < bytes.count
                && bytes[index] == 0 && bytes[index + 1] == 0 && bytes[index + 2] == 0 && bytes[index + 3] == 1
            guard isShort || isLong else {
                index += 1
                continue
            }
            if let start = unitStart, start < index { units.append(Data(bytes[start..<index])) }
            index += isShort ? 3 : 4
            unitStart = index
        }
        if let start = unitStart, start < bytes.count { units.append(Data(bytes[start...])) }
        return units
    }

    /// One encoded frame from VideoToolbox as an Annex B stream, and whether it is a keyframe.
    public static func data(from sample: CMSampleBuffer) -> (data: Data, keyframe: Bool)? {
        guard let block = CMSampleBufferGetDataBuffer(sample),
            let format = CMSampleBufferGetFormatDescription(sample)
        else { return nil }

        var keyframe = true
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
            as? [[CFString: Any]], let first = attachments.first
        {
            keyframe = !((first[kCMSampleAttachmentKey_NotSync] as? Bool) ?? false)
        }

        var stream = Data()
        if keyframe {
            var count = 0
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format, parameterSetIndex: 0, parameterSetPointerOut: nil, parameterSetSizeOut: nil,
                parameterSetCountOut: &count, nalUnitHeaderLengthOut: nil)
            for index in 0..<count {
                var pointer: UnsafePointer<UInt8>?
                var size = 0
                let status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    format, parameterSetIndex: index, parameterSetPointerOut: &pointer, parameterSetSizeOut: &size,
                    parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil)
                guard status == noErr, let pointer else { return nil }
                stream.append(contentsOf: startCode)
                stream.append(pointer, count: size)
            }
        }

        let length = CMBlockBufferGetDataLength(block)
        var bytes = [UInt8](repeating: 0, count: length)
        guard CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: &bytes) == kCMBlockBufferNoErr
        else { return nil }
        var offset = 0
        while offset + 4 <= length {
            let unitLength =
                Int(bytes[offset]) << 24 | Int(bytes[offset + 1]) << 16 | Int(bytes[offset + 2]) << 8 | Int(bytes[offset + 3])
            offset += 4
            guard unitLength > 0, offset + unitLength <= length else { break }
            stream.append(contentsOf: startCode)
            stream.append(contentsOf: bytes[offset..<offset + unitLength])
            offset += unitLength
        }
        return (stream, keyframe)
    }
}
