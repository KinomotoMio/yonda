import Foundation
import Testing

@testable import YondaAudio

@Suite struct OpusTests {
    private func packets(_ count: Int, by encoder: OpusEncoder) throws -> [Data] {
        var tone = Tone()
        return try (0..<count).map { _ in try #require(encoder.encode(tone.next())) }
    }

    private func level(_ samples: ArraySlice<Float>) -> Float {
        (samples.reduce(0) { $0 + $1 * $1 } / Float(max(samples.count, 1))).squareRoot()
    }

    @Test func aToneKeepsItsFrequencyAndLevel() throws {
        let encoder = try #require(OpusEncoder(bitRate: 96_000)), decoder = try #require(OpusDecoder())
        let decoded = try packets(50, by: encoder).map { decoder.decode($0) }
        #expect(decoded.dropFirst().allSatisfy { $0.count == 1920 })
        let heard = decoded.dropFirst(5).flatMap { $0 }
        let frequency = try #require(Tone.frequency(of: heard))
        #expect(abs(frequency - Tone.frequency) < 1, "\(frequency)")
        #expect(abs(level(heard[...]) - Tone.level / Float(2).squareRoot()) < 0.01)
        #expect(abs(Tone.peak(of: heard) - Tone.level) < 0.02)
    }

    @Test func theRateChangesWhileItRuns() throws {
        let encoder = try #require(OpusEncoder(bitRate: 96_000)), decoder = try #require(OpusDecoder())
        let bytes = { (packets: [Data]) in packets.dropFirst(10).reduce(0) { $0 + $1.count } / (packets.count - 10) }
        let many = try packets(50, by: encoder)
        encoder.setBitRate(24_000)
        let few = try packets(50, by: encoder)
        // 240 bytes are 96 kbit/s. A single tone may take less than it is allowed.
        #expect(bytes(many) <= 300)
        #expect(bytes(few) * 2 < bytes(many), "\(bytes(few)) and \(bytes(many))")
        let heard = (many + few).map { decoder.decode($0) }
        #expect(heard.dropFirst().allSatisfy { $0.count == 1920 })
    }

    @Test func aMissingPacketIsMadeUpForAndWhatFollowsIsWhole() throws {
        let encoder = try #require(OpusEncoder(bitRate: 96_000)), decoder = try #require(OpusDecoder())
        var heard: [Float] = []
        for (index, packet) in try packets(40, by: encoder).enumerated() {
            let frames = index == 20 ? decoder.conceal() : decoder.decode(packet)
            if index == 20 {
                #expect(frames.count == 1920)
                #expect(level(frames[...]) > 0.05, "it is not a hole")
            }
            if index > 24 { heard += frames }
        }
        let frequency = try #require(Tone.frequency(of: heard))
        #expect(abs(frequency - Tone.frequency) < 1, "\(frequency)")
    }

    @Test func whatIsNoPacketBreaksNothing() throws {
        let encoder = try #require(OpusEncoder(bitRate: 96_000)), decoder = try #require(OpusDecoder())
        _ = decoder.conceal()
        _ = decoder.decode(Data(repeating: 0xFF, count: 300))
        let heard = try packets(40, by: encoder).map { decoder.decode($0) }.dropFirst(10).flatMap { $0 }
        let frequency = try #require(Tone.frequency(of: heard))
        #expect(abs(frequency - Tone.frequency) < 1, "\(frequency)")
    }

    @Test func aToneIsToldFromSilence() {
        #expect(Tone.frequency(of: [Float](repeating: 0, count: 1920)) == nil)
        #expect(Tone.peak(of: [0.1, -0.5, 0.2]) == 0.5)
        #expect(Tone.peak(of: []) == 0)
    }
}
