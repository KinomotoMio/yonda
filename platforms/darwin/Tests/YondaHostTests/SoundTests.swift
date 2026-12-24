import CoreAudio
import Foundation
import Synchronization
import Testing
import YondaAudio
import YondaCore
@testable import YondaHostKit

/// A count for each frame, on both sides, so that what was cut can be put together again.
private func counted(_ frames: Range<Int>) -> [Float] { frames.flatMap { [Float($0), -Float($0)] } }

private func microseconds(_ frames: Int) -> Int64 { Int64(frames) * 1_000_000 / 48_000 }

@Suite struct SoundBlockTests {
    @Test func buffersOfAnySizeBecomeBlocksWithNothingLostBetween() {
        var blocks = SoundBlocks(), made: [SoundBlocks.Block] = [], frame = 0
        for size in [1, 480, 512, 959, 960, 961, 1024, 4800, 7] + [Int](repeating: 471, count: 40) {
            made += blocks.add(counted(frame..<frame + size), at: 5_000_000 + microseconds(frame))
            frame += size
        }
        #expect(made.count == frame / 960)
        #expect(made.allSatisfy { $0.samples.count == 1920 })
        #expect(made.map(\.number) == (0..<UInt32(made.count)).map { $0 })
        #expect(made.flatMap(\.samples) == counted(0..<made.count * 960))
        for block in made {
            #expect(abs(block.at - (5_000_000 + Int64(block.number) * 20_000)) <= 1)
        }
    }

    @Test func whatIsMissingIsCountedAndWhatWasBegunGoesOutWithSilence() throws {
        var blocks = SoundBlocks()
        #expect(blocks.add(counted(0..<1440), at: 0).map(\.number) == [0])
        // From 30 ms on nothing for 100 ms.
        let after = blocks.add(counted(1..<961), at: 130_000)
        #expect(after.map(\.number) == [1, 6 + 1])
        let begun = try #require(after.first)
        #expect(begun.at == 20_000)
        #expect(Array(begun.samples.prefix(960)) == counted(960..<1440))
        #expect(begun.samples.suffix(960).allSatisfy { $0 == 0 })
        #expect(after.last?.at == 130_000)
        #expect(after.last?.samples == counted(1..<961))
    }

    @Test func aLittleLateOrEarlyIsNoGap() {
        var blocks = SoundBlocks(), numbers: [UInt32] = []
        for (index, late) in [0, 39_000, 5_000, 0, 30_000, 0, 12_000].enumerated() {
            numbers += blocks.add(counted(0..<960), at: Int64(index) * 20_000 + Int64(late)).map(\.number)
        }
        #expect(numbers == [0, 1, 2, 3, 4, 5, 6])
    }

    /// An hour of a device that is 100 millionths slow is 360 ms off in the end.
    @Test func aClockThatIsALittleOffLeavesNothingOut() {
        var blocks = SoundBlocks(), last: UInt32 = 0
        let buffer = [Float](repeating: 0, count: 1920)
        for index in 0..<180_000 {
            last = blocks.add(buffer, at: Int64(Double(index) * 20_002)).last?.number ?? last
        }
        #expect(last == 179_999)
    }

    @Test(arguments: [(1, 1), (2, 1), (1, 2)]) func bothSidesInTurnHoweverTheyCome(buffers: Int, together: Int) throws {
        var format = AudioStreamBasicDescription(
            mSampleRate: 48_000, mFormatID: kAudioFormatLinearPCM, mFormatFlags: kAudioFormatFlagIsFloat,
            mBytesPerPacket: 4, mFramesPerPacket: 1, mBytesPerFrame: 4, mChannelsPerFrame: UInt32(buffers * together),
            mBitsPerChannel: 32, mReserved: 0)
        let list = AudioBufferList.allocate(maximumBuffers: buffers)
        defer { free(list.unsafeMutablePointer) }
        let isBoth = buffers * together == 2
        var held = together == 2 ? [counted(0..<5)] : [(0..<5).map { Float($0) }, (0..<5).map { -Float($0) }]
        held = Array(held.prefix(buffers))
        let memory = held.map { samples in
            let place = UnsafeMutableBufferPointer<Float>.allocate(capacity: samples.count)
            _ = place.initialize(from: samples)
            return place
        }
        defer { memory.forEach { $0.deallocate() } }
        for (index, place) in memory.enumerated() { list[index] = AudioBuffer(place, numberOfChannels: together) }
        #expect(interleaved(list, of: format) == (isBoth ? counted(0..<5) : (0..<5).flatMap { [Float($0), Float($0)] }))
        format.mSampleRate = 44_100
        #expect(interleaved(list, of: format) == nil)
    }
}

/// Starts and gives sound only when a test says so.
private final class TestSource: SoundSource, @unchecked Sendable {
    var queue: DispatchQueue?
    var heard: (([Float], Int64) -> Void)?
    var started: ((String?) -> Void)?
    var ended: ((String) -> Void)?
    var stops = 0

    func start(
        on queue: DispatchQueue, heard: @escaping ([Float], Int64) -> Void, started: @escaping (String?) -> Void,
        ended: @escaping (String) -> Void
    ) {
        (self.queue, self.heard, self.started, self.ended) = (queue, heard, started, ended)
    }
    func stop() { stops += 1 }

    /// Once it has been asked to start, on the queue it was asked on.
    func say(_ what: (TestSource) -> Void) throws {
        for _ in 0..<500 where started == nil { usleep(2_000) }
        try #require(queue).sync { what(self) }
    }
}

private final class TestSink: FrameSink, @unchecked Sendable {
    struct Told {
        var numbers: [UInt32] = [], peaks: [Float] = [], times: [UInt64] = [], ends: [String] = []
    }
    private let state = Mutex(Told())
    var told: Told { state.withLock { $0 } }
    init() { super.init(noHandle: NoHandle()) }
    required init(unsafeFromHandle handle: UInt64) { fatalError("not from Rust") }
    override func sound(number: UInt32, timestampUs: UInt64, data: Data, peak: Float) {
        state.withLock {
            $0.numbers.append(number)
            $0.peaks.append(peak)
            $0.times.append(timestampUs)
        }
    }
    override func soundEnded(reason: String) { state.withLock { $0.ends.append(reason) } }
}

@Suite struct SoundCaptureTests {
    private let source = TestSource(), sink = TestSink()

    @Test func everyPacketIsHandedOverUntilItIsStoppedAlsoSilentOnes() throws {
        let capture = try #require(SoundCapture(bitRate: 96_000, source: source, sink: sink))
        var tone = Tone()
        let began = hostClockMicroseconds()
        try source.say {
            $0.started?(nil)
            $0.heard?(tone.next(), hostTimeMicroseconds())
            $0.heard?([Float](repeating: 0, count: 1920), hostTimeMicroseconds() + 20_000)
        }
        #expect(sink.told.numbers == [0, 1])
        #expect(try #require(sink.told.peaks.first) > 0.24)
        #expect(sink.told.peaks.last == 0)
        // On the clock of the pictures.
        #expect(try #require(sink.told.times.first) + 100_000 > began)
        #expect(try #require(sink.told.times.first) <= hostClockMicroseconds() + 1_000)
        #expect(capture.setBitRate(24_000))
        capture.stop()
        #expect(!capture.setBitRate(96_000))
        try source.say {
            $0.heard?(tone.next(), hostTimeMicroseconds() + 40_000)
            $0.ended?("late")
        }
        #expect(source.stops == 1)
        #expect(sink.told.numbers == [0, 1])
        #expect(sink.told.ends.isEmpty)
    }

    @Test func stoppedWhileItStartsItEndsAsSoonAsItHasStarted() throws {
        let capture = try #require(SoundCapture(bitRate: 96_000, source: source, sink: sink))
        try source.say { _ in }
        capture.stop()
        #expect(source.stops == 0, "there is nothing to stop yet")
        try source.say { $0.started?(nil) }
        #expect(source.stops == 1)
        #expect(sink.told.ends.isEmpty)
    }

    @Test func whatGoesWrongIsToldOnceAndItIsOver() throws {
        let refused = try #require(SoundCapture(bitRate: 96_000, source: source, sink: sink))
        try source.say { $0.started?("not allowed") }
        #expect(sink.told.ends == ["not allowed"])
        #expect(!refused.setBitRate(48_000))
        refused.stop()
        #expect(source.stops == 0)

        let other = TestSource()
        let broken = try #require(SoundCapture(bitRate: 96_000, source: other, sink: sink))
        try other.say {
            $0.started?(nil)
            $0.ended?("gone")
            $0.ended?("gone again")
        }
        #expect(sink.told.ends == ["not allowed", "gone"])
        broken.stop()
        #expect(other.stops == 0)
    }

    @Test func whatYondaPlaysIsNotSentOn() {
        #expect(ScreenSound.isYonda(process: getpid(), bundle: "org.example.editor"))
        #expect(ScreenSound.isYonda(process: 1, bundle: "io.github.kinomotomio.yonda.viewer"))
        #expect(!ScreenSound.isYonda(process: 1, bundle: "org.example.editor"))
    }
}
