import CoreMedia
import Foundation
import Testing

@testable import YondaVideo

/// Collects encoder output across VideoToolbox's threads.
private final class Collected: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: [(data: Data, keyframe: Bool)] = []
    func add(_ data: Data, _ keyframe: Bool) { lock.withLock { stored.append((data, keyframe)) } }
    var frames: [(data: Data, keyframe: Bool)] { lock.withLock { stored } }
}

@Suite struct AnnexBTests {
    @Test func splitsOnShortAndLongStartCodes() {
        let stream = Data([0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 5, 6])
        #expect(AnnexB.nalUnits(in: stream) == [Data([0x67, 1, 2]), Data([0x68, 3]), Data([0x65, 4, 5, 6])])
        #expect(AnnexB.nalUnits(in: Data()).isEmpty)
        #expect(AnnexB.nalUnits(in: Data([1, 2, 3])).isEmpty)
    }
}

@Suite struct CodecTests {
    @Test func picturesSurviveEncodingAndDecoding() throws {
        let collected = Collected()
        let encoder = try #require(
            H264Encoder(width: 640, height: 480, framesPerSecond: 30, bitRate: 2_000_000) { data, keyframe, _, _ in
                collected.add(data, keyframe)
            })
        // The lit quarter moves, so later frames only decode right if they build on earlier ones.
        for number in 0..<12 {
            let picture = try #require(TestPattern.make(width: 640, height: 480, lit: number < 6 ? nil : 3))
            encoder.encode(picture, timestamp: CMTime(value: CMTimeValue(number), timescale: 30), forceKeyframe: number == 0)
        }
        encoder.finish()

        let frames = collected.frames
        #expect(frames.count == 12)
        #expect(frames.first?.keyframe == true)
        #expect(frames.dropFirst().allSatisfy { !$0.keyframe }, "no keyframes unless asked for")
        // A keyframe is self-contained: it starts with the parameter sets.
        let firstTypes = AnnexB.nalUnits(in: frames[0].data).compactMap { $0.first.map { $0 & 0x1F } }
        #expect(firstTypes.prefix(2) == [7, 8])

        var pictures: [CVPixelBuffer] = []
        let decoder = H264Decoder { pictures.append($0) }
        for (index, frame) in frames.enumerated() {
            #expect(decoder.decode(frame.data, timestampUs: UInt64(index) * 33_333))
        }
        #expect(pictures.count == 12)
        let first = try #require(pictures.first), last = try #require(pictures.last)
        #expect(CVPixelBufferGetWidth(first) == 640 && CVPixelBufferGetHeight(first) == 480)
        for quarter in 0..<4 {
            let color = try #require(TestPattern.color(ofQuarter: quarter, in: first))
            #expect(color.isClose(to: TestPattern.quarterColors[quarter]), "quarter \(quarter) is \(color)")
        }
        let lit = try #require(TestPattern.color(ofQuarter: 3, in: last))
        #expect(lit.isClose(to: TestPattern.litColor), "lit quarter is \(lit)")
    }

    @Test func aStreamJoinedMidwayNeedsAKeyframe() throws {
        let collected = Collected()
        let encoder = try #require(
            H264Encoder(width: 320, height: 240, framesPerSecond: 30, bitRate: 1_000_000) { data, keyframe, _, _ in
                collected.add(data, keyframe)
            })
        for number in 0..<4 {
            let picture = try #require(TestPattern.make(width: 320, height: 240))
            // The third frame is the keyframe a viewer asked for.
            encoder.encode(picture, timestamp: CMTime(value: CMTimeValue(number), timescale: 30), forceKeyframe: number == 2)
        }
        encoder.finish()
        let frames = collected.frames
        #expect(frames.map(\.keyframe) == [true, false, true, false])

        var pictures = 0
        let decoder = H264Decoder { _ in pictures += 1 }
        #expect(!decoder.decode(frames[1].data, timestampUs: 0), "a frame that builds on a missing one is refused")
        #expect(decoder.decode(frames[2].data, timestampUs: 1))
        #expect(decoder.decode(frames[3].data, timestampUs: 2))
        #expect(pictures == 2)
    }

    @Test func quartersAreFoundByPosition() {
        #expect(TestPattern.quarter(atX: 0.1, y: 0.1) == 0)
        #expect(TestPattern.quarter(atX: 0.9, y: 0.1) == 1)
        #expect(TestPattern.quarter(atX: 0.1, y: 0.9) == 2)
        #expect(TestPattern.quarter(atX: 0.9, y: 0.9) == 3)
    }
}

@Suite struct MendingTests {
    private final class Frames: @unchecked Sendable {
        private let lock = NSLock()
        private var stored: [(data: Data, keyframe: Bool, mends: Bool)] = []
        func add(_ data: Data, _ keyframe: Bool, _ mends: Bool) { lock.withLock { stored.append((data, keyframe, mends)) } }
        var all: [(data: Data, keyframe: Bool, mends: Bool)] { lock.withLock { stored } }
    }

    private static let time = { (number: Int) in CMTime(value: CMTimeValue(number), timescale: 30) }

    /// A stream of which the viewer loses the frames in `lost`, and every keyframe from
    /// `keyframesLostFrom` on, and can use none after a loss until one that mends or a
    /// keyframe, as a viewer cannot. From `keepFrom` the encoder is told a loss will be
    /// answered by mending, and from `acksFrom` the viewer says of each frame it decoded
    /// that it did, `late` frames later; nil, never. `lit` is the quarter lit in each frame;
    /// the frames in `mendAt` are asked to mend. What the viewer's decoder shows after each
    /// frame it was given: the quarter lit, if exactly one is and the rest is right.
    private func stream(
        lit: [Int], lost: Set<Int>, mendAt: Set<Int>, late: Int = 2, keepFrom: Int? = 0, acksFrom: Int? = 0,
        keyframesLostFrom: Int? = nil
    ) throws -> (frames: [(data: Data, keyframe: Bool, mends: Bool)], shown: [Int: Int?]) {
        let frames = Frames()
        let encoder = try #require(
            H264Encoder(width: 640, height: 480, framesPerSecond: 30, bitRate: 2_000_000) { data, keyframe, mends, _ in
                frames.add(data, keyframe, mends)
            })
        var pictures: [CVPixelBuffer] = []
        let decoder = H264Decoder { pictures.append($0) }
        var shown: [Int: Int?] = [:]
        var broken = false
        var decoded: Set<Int> = []
        for number in lit.indices {
            if number == keepFrom { encoder.keepForMending() }
            let picture = try #require(TestPattern.make(width: 640, height: 480, lit: lit[number], noise: UInt64(number)))
            encoder.encode(picture, timestamp: Self.time(number), forceKeyframe: number == 0, mend: mendAt.contains(number))
            encoder.finish()
            let frame = try #require(frames.all.last)
            let keyframeLost = frame.keyframe && keyframesLostFrom.map { number >= $0 } == true
            if lost.contains(number) || keyframeLost {
                broken = true
            } else if !broken || frame.keyframe || frame.mends {
                broken = false
                let before = pictures.count
                _ = decoder.decode(frame.data, timestampUs: UInt64(number) * 33_333)
                shown[number] = pictures.count > before ? Self.litQuarter(in: pictures[pictures.count - 1]) : nil
                decoded.insert(number)
            }
            if let acksFrom, number - late >= acksFrom, decoded.contains(number - late) {
                encoder.decoded(timestamp: Self.time(number - late))
            }
        }
        #expect(frames.all.count == lit.count)
        // Asked of the encoder only once it was told a loss would be mended, or what a
        // viewer decoded.
        #expect(
            encoder.canMend == (keepFrom != nil || acksFrom != nil),
            "this machine's encoder keeps no long-term references")
        return (frames.all, shown)
    }

    /// The one quarter that is lit, if exactly one is and the others have their own colours.
    private static func litQuarter(in picture: CVPixelBuffer) -> Int? {
        var lit: [Int] = []
        for quarter in 0..<4 {
            guard let color = TestPattern.color(ofQuarter: quarter, in: picture) else { return nil }
            if color.isClose(to: TestPattern.litColor) {
                lit.append(quarter)
            } else if !color.isClose(to: TestPattern.quarterColors[quarter]) {
                return nil
            }
        }
        return lit.count == 1 ? lit[0] : nil
    }

    /// Frames 8 and 9 are lost, and frame 10 shows what 9 did: built on 9 it says "nothing
    /// changed", which on top of frame 7, the last the viewer has, is the wrong picture.
    private static let short = [0, 1, 2, 3, 0, 1, 2, 3, 1, 1, 1, 1, 2, 3]

    @Test func aViewerThatLostFramesGoesOnFromAFrameBuiltOnOneItDecoded() throws {
        let mended = try stream(lit: Self.short, lost: [8, 9], mendAt: [10])
        // Told before the first frame that a loss will be mended: the first keyframe is all.
        #expect(mended.frames.map(\.keyframe) == (0..<14).map { $0 == 0 })
        #expect(mended.frames.map(\.mends) == (0..<14).map { $0 == 10 })
        // The size of the frames around it, where a keyframe is several times one.
        let others = mended.frames[1...7].map(\.data.count).max() ?? 0
        #expect(mended.frames[10].data.count < others * 2, "\(mended.frames.map(\.data.count))")
        #expect(mended.shown[10] == .some(1), "the picture after the loss is the one that was sent")
        #expect(mended.shown[13] == .some(3), "and the frames after it build on it")
    }

    @Test func withoutMendingTheSameLossLeavesAWrongPicture() throws {
        // What the test above would look like if mending did nothing: the same frames and
        // the same loss, with a viewer that goes on regardless, as the test's does when a
        // frame says it mends. The frame after the loss was built on one it never had.
        let frames = Frames()
        let encoder = try #require(
            H264Encoder(width: 640, height: 480, framesPerSecond: 30, bitRate: 2_000_000) { data, keyframe, mends, _ in
                frames.add(data, keyframe, mends)
            })
        var pictures: [CVPixelBuffer] = []
        let decoder = H264Decoder { pictures.append($0) }
        var after: Int??
        for number in Self.short.indices {
            let picture = try #require(
                TestPattern.make(width: 640, height: 480, lit: Self.short[number], noise: UInt64(number)))
            encoder.encode(picture, timestamp: Self.time(number), forceKeyframe: number == 0)
            encoder.finish()
            let frame = try #require(frames.all.last)
            #expect(!frame.mends)
            guard ![8, 9].contains(number) else { continue }
            let before = pictures.count
            _ = decoder.decode(frame.data, timestampUs: UInt64(number) * 33_333)
            if number == 10 { after = pictures.count > before ? Self.litQuarter(in: pictures[pictures.count - 1]) : nil }
            if number >= 2 { encoder.decoded(timestamp: Self.time(number - 2)) }
        }
        #expect(after != .some(.some(1)), "frame 10 says nothing changed since a frame that never arrived")
    }

    @Test func mendingIsAKeyframeWhileTheViewerHasSaidNothing() throws {
        let unheard = try stream(lit: Self.short, lost: [8, 9], mendAt: [10], acksFrom: nil)
        #expect(unheard.frames[10].keyframe && !unheard.frames[10].mends)
        #expect(unheard.shown[10] == .some(1) && unheard.shown[13] == .some(3))
    }

    @Test func anEncoderToldOnlyWhatWasDecodedBeginsKeepingFramesWithOneKeyframe() throws {
        let late = try stream(lit: Self.short, lost: [8, 9], mendAt: [10], keepFrom: nil)
        // Heard of the viewer at frame 2: frames are kept for long from the keyframe after.
        #expect(late.frames.map(\.keyframe) == (0..<14).map { $0 == 0 || $0 == 3 })
        #expect(late.frames[10].mends && late.shown[10] == .some(1) && late.shown[13] == .some(3))
    }

    /// Thirty frames while nothing is lost, then a path on which no keyframe arrives whole
    /// and frames 34 and 35 do not arrive: what a phone's hotspot did through a relay.
    private static let worsening = (0..<60).map { $0 % 4 == 3 ? 1 : $0 % 4 }

    @Test func toldFromTheStartAViewerIsMendedWhereKeyframesNoLongerArrive() throws {
        let mended = try stream(
            lit: Self.worsening, lost: [34, 35], mendAt: [36], keyframesLostFrom: 30)
        #expect(mended.frames.indices.filter { mended.frames[$0].keyframe } == [0])
        #expect(mended.frames[36].mends)
        for number in 36..<60 {
            #expect(mended.shown[number] == .some(Self.worsening[number]), "frame \(number)")
        }
    }

    @Test func toldWhileTheFirstFrameIsStillInTheEncoderItGoesOn() throws {
        // How a capture begins: its first frame can come before the word that a loss will be
        // mended, and a keyframe is asked for right after. Handing that one in once never
        // returned, and the viewer's picture stood still for good. Of the size of the window
        // it was seen with: at 1280 by 960 it does not happen.
        for round in 0..<5 {
            let picture = try #require(TestPattern.make(width: 2190, height: 1414))
            let encoder = try #require(
                H264Encoder(width: 2190, height: 1414, framesPerSecond: 60, bitRate: 4_000_000) { _, _, _, _ in })
            let handedIn = DispatchSemaphore(value: 0)
            // On a thread of its own, so that one that never returns fails the test and no more.
            Thread.detachNewThread {
                encoder.encode(picture, timestamp: Self.time(0), forceKeyframe: true)
                encoder.keepForMending()
                encoder.encode(picture, timestamp: Self.time(1), forceKeyframe: true)
                handedIn.signal()
            }
            try #require(handedIn.wait(timeout: .now() + 5) == .success, "round \(round): the second frame never went in")
        }
    }

    @Test func toldOnlyOnceKeyframesNoLongerArriveNothingCanBeMended() throws {
        // What happened on that hotspot when mending was chosen with the path already like
        // that: the encoder begins keeping frames with a keyframe, which does not arrive,
        // and with nothing decoded since, a loss is answered by another.
        let stuck = try stream(
            lit: Self.worsening, lost: [34, 35], mendAt: [36], keepFrom: 30, acksFrom: 30, keyframesLostFrom: 30)
        #expect(!stuck.frames[36].mends)
        #expect((36..<60).allSatisfy { stuck.shown[$0] == nil }, "no picture after the loss")
    }

    @Test func aViewerFarAwayIsMendedMoreThanOnceWithoutAKeyframe() throws {
        // Nine frames there and back, as on a path of 300 ms: the viewer's word of a frame
        // comes nine frames late, and so does its word that it lost one. The frame that
        // mends shows what the frame before it did, so building on that would not show.
        var lit = (0..<60).map { $0 % 4 }
        lit[21] = lit[20]
        lit[41] = lit[40]
        let far = try stream(lit: lit, lost: Set(12...20).union(30...40), mendAt: [21, 41], late: 9)
        #expect(far.frames.indices.filter { far.frames[$0].keyframe } == [0], "none to mend")
        #expect(far.frames.indices.filter { far.frames[$0].mends } == [21, 41])
        #expect(far.shown[21] == .some(lit[21]) && far.shown[41] == .some(lit[41]))
        // Everything it was given after each mending is the picture that was sent.
        for number in Array(21..<30) + Array(41..<60) {
            #expect(far.shown[number] == .some(lit[number]), "frame \(number) shows \(String(describing: far.shown[number]))")
        }
    }
}
