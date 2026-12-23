import CoreMedia
import Foundation
import VideoToolbox

/// Turns pictures into an H.264 stream tuned for someone watching live: no reordering (a
/// frame can be shown as soon as it arrives), and keyframes only when asked for or rarely.
///
/// A viewer that lost frames can be sent on its way with less than a keyframe: the encoder
/// keeps some frames for long (long-term references), is told which of them the viewer
/// decoded (`decoded`), and when asked to mend (`encode(..., mend: true)`) builds one frame
/// on such a frame only. That frame is the size of any other. Where the encoder cannot do
/// this, or the viewer has decoded none yet, mending is a keyframe. The encoder is asked
/// to keep frames for long only once it is told a loss will be answered so
/// (`keepForMending`) or what a viewer decoded: a stream nobody mends is encoded as it
/// always was. Told before its first frame, that costs nothing; told later, one keyframe,
/// which on a path that loses much may not arrive, and until one has nothing can be mended.
public final class H264Encoder: @unchecked Sendable {
    /// `mends`: the frame builds only on frames the viewer was said to have decoded, so a
    /// viewer that could not use what came before can go on from it.
    public typealias Output = (_ data: Data, _ keyframe: Bool, _ mends: Bool, _ timestamp: CMTime) -> Void

    private let session: VTCompressionSession
    private let output: Output
    /// Whether the encoder keeps long-term references: not asked of it until it is first
    /// told what a viewer decoded, and `false` from then on if it cannot.
    public var canMend: Bool { lock.withLock { keeping == .yes } }
    private enum Keeping { case notAsked, wanted, yes, cannot }
    private var keeping = Keeping.notAsked
    /// Whether a frame has been handed in yet.
    private var begun = false
    private let lock = NSLock()
    /// What the encoder calls each frame it keeps for long, by the frame's timestamp, until
    /// the viewer is said to have decoded it or it is too old to matter.
    private var kept: [(timestamp: CMTime, token: NSNumber)] = []
    /// The ones the viewer decoded and the encoder has not been told of yet.
    private var acknowledged: [NSNumber] = []
    /// The last keyframe, and whether the viewer has decoded it or a frame after it. Until
    /// it has, there is nothing it is known to have that a frame could be built on: asked
    /// to mend with nothing acknowledged, the encoder was seen to build on a frame all the
    /// same, where its documentation says it makes a keyframe.
    private var lastKeyframe: CMTime?
    private var hasWhatToBuildOn = false
    private static let mostKept = 240

    public init?(width: Int, height: Int, framesPerSecond: Int, bitRate: Int, output: @escaping Output) {
        self.output = output
        func create(_ specification: CFDictionary?) -> VTCompressionSession? {
            var session: VTCompressionSession?
            let status = VTCompressionSessionCreate(
                allocator: nil, width: Int32(width), height: Int32(height), codecType: kCMVideoCodecType_H264,
                encoderSpecification: specification, imageBufferAttributes: nil, compressedDataAllocator: nil,
                outputCallback: nil, refcon: nil, compressionSessionOut: &session)
            return status == noErr ? session : nil
        }
        // The low-latency rate control keeps frame sizes even, which matters more over a slow
        // link than squeezing out the last bit of quality. Not every encoder offers it.
        let lowLatency = [kVTVideoEncoderSpecification_EnableLowLatencyRateControl: kCFBooleanTrue] as CFDictionary
        guard let session = create(lowLatency) ?? create(nil) else { return nil }
        self.session = session

        func set(_ key: CFString, _ value: CFTypeRef) {
            VTSessionSetProperty(session, key: key, value: value)
        }
        set(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue)
        set(kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse)
        set(kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_High_AutoLevel)
        set(kVTCompressionPropertyKey_ExpectedFrameRate, framesPerSecond as CFNumber)
        set(kVTCompressionPropertyKey_AverageBitRate, bitRate as CFNumber)
        // A keyframe costs many times an ordinary frame; a viewer that needs one asks.
        set(kVTCompressionPropertyKey_MaxKeyFrameInterval, (framesPerSecond * 60) as CFNumber)
        set(kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, 60 as CFNumber)
        VTCompressionSessionPrepareToEncodeFrames(session)
    }

    deinit {
        VTCompressionSessionInvalidate(session)
    }

    /// Aim for this many bits and frames a second from the next frame on. Call it from
    /// wherever `encode` is called.
    public func setRate(bitRate: Int, framesPerSecond: Int) {
        VTSessionSetProperty(session, key: kVTCompressionPropertyKey_AverageBitRate, value: bitRate as CFNumber)
        VTSessionSetProperty(session, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: framesPerSecond as CFNumber)
        // No second may carry much more than its share: a burst is what fills the queues
        // between here and the viewer. Encoders that cannot promise this say so and are
        // left to the average.
        let limit = [(bitRate * 3 / 16) as CFNumber, 1 as CFNumber] as CFArray
        VTSessionSetProperty(session, key: kVTCompressionPropertyKey_DataRateLimits, value: limit)
    }

    /// A loss is to be answered by mending: keep frames for long from the next one on, so
    /// that frames the viewer decodes while nothing is lost can be built on once something
    /// is. Call it before the first frame where it can be: then it costs no keyframe.
    public func keepForMending() {
        lock.withLock { if keeping == .notAsked { keeping = .wanted } }
    }

    /// The viewer decoded the frame with this timestamp: later frames may be built on it.
    /// Call it from anywhere.
    public func decoded(timestamp: CMTime) {
        lock.withLock {
            // The first word of a viewer: frames are kept for long from the next one on.
            if keeping == .notAsked { keeping = .wanted }
            guard let index = kept.firstIndex(where: { $0.timestamp == timestamp }) else { return }
            acknowledged.append(kept[index].token)
            if let lastKeyframe, timestamp >= lastKeyframe { hasWhatToBuildOn = true }
            // Older ones will not be heard of any more.
            kept.removeFirst(index + 1)
        }
    }

    /// The output closure is called on a VideoToolbox thread, once per frame, in order.
    /// `mend`: the viewer cannot use the frames before this one, and this one is to build
    /// only on frames it decoded. A keyframe where that cannot be done.
    public func encode(_ pixelBuffer: CVPixelBuffer, timestamp: CMTime, forceKeyframe: Bool, mend: Bool = false) {
        var properties: [CFString: Any] = [:]
        var forceKeyframe = forceKeyframe
        if lock.withLock({ keeping == .wanted }) {
            // Not while a frame is still in the encoder: the next one handed in then waits for
            // the encoder's process, which is waiting for this one, and neither ever goes on.
            // Seen when the first frame came before the word to keep them. Once in a stream.
            if lock.withLock({ self.begun }) { finish() }
            // Here, where frames are handed in, so that it does not happen between two.
            let kept =
                VTSessionSetProperty(session, key: kVTCompressionPropertyKey_EnableLTR, value: kCFBooleanTrue) == noErr
            let hadBegun = lock.withLock {
                keeping = kept ? .yes : .cannot
                return self.begun
            }
            // The encoder was seen to keep no frame for long until the keyframe after it is
            // asked to: until then a viewer could only be mended from the last keyframe,
            // however old. One keyframe now, once in a stream, and every frame after it
            // is one that can be built on. Before the first frame, that one is it.
            if kept && hadBegun { forceKeyframe = true }
        }
        lock.withLock { begun = true }
        let (decoded, canBuild, canMend) = lock.withLock {
            let decoded = acknowledged
            acknowledged = []
            return (decoded, hasWhatToBuildOn, keeping == .yes)
        }
        let mending = mend && canMend && canBuild && !forceKeyframe
        if forceKeyframe || (mend && !mending) { properties[kVTEncodeFrameOptionKey_ForceKeyFrame] = true }
        if canMend {
            if !decoded.isEmpty { properties[kVTEncodeFrameOptionKey_AcknowledgedLTRTokens] = decoded }
            if mending { properties[kVTEncodeFrameOptionKey_ForceLTRRefresh] = true }
        }
        let output = self.output
        VTCompressionSessionEncodeFrame(
            session, imageBuffer: pixelBuffer, presentationTimeStamp: timestamp, duration: .invalid,
            frameProperties: properties.isEmpty ? nil : properties as CFDictionary, infoFlagsOut: nil
        ) { [weak self] status, _, sample in
            guard status == noErr, let sample, let encoded = AnnexB.data(from: sample) else { return }
            let timestamp = CMSampleBufferGetPresentationTimeStamp(sample)
            if let self {
                let token = Self.token(of: sample)
                self.lock.withLock {
                    if encoded.keyframe {
                        // Nothing from before it can be built on any more.
                        self.kept.removeAll()
                        self.acknowledged.removeAll()
                        self.lastKeyframe = timestamp
                        self.hasWhatToBuildOn = false
                    }
                    if let token { self.kept.append((timestamp, token)) }
                    if self.kept.count > Self.mostKept { self.kept.removeFirst(self.kept.count - Self.mostKept) }
                }
            }
            output(encoded.data, encoded.keyframe, mending && !encoded.keyframe, timestamp)
        }
    }

    /// What the encoder calls this frame, if it is one it keeps for long.
    private static func token(of sample: CMSampleBuffer) -> NSNumber? {
        let attachments =
            CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[CFString: Any]]
        return attachments?.first?[kVTSampleAttachmentKey_RequireLTRAcknowledgementToken] as? NSNumber
    }

    /// Waits for every frame handed in so far to come out.
    public func finish() {
        VTCompressionSessionCompleteFrames(session, untilPresentationTimeStamp: .invalid)
    }
}
