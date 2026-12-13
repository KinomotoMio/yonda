import Foundation
import Testing
import YondaCore
@testable import YondaViewerKit

@Suite struct PictureTests {
    let room = CGSize(width: 1440, height: 900)

    @Test func automaticIgnoresStoredCustomValues() {
        let suite = UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("p720", forKey: PictureChoice.sizeKey)
        defaults.set(60, forKey: PictureChoice.framesKey)
        defaults.set(20.0, forKey: PictureChoice.megabitsKey)
        let choice = PictureChoice(defaults: defaults)
        #expect(choice == PictureChoice())
        #expect(choice.followsRoom)
        #expect(choice.options(room: room) ==
            CaptureOptions(maxWidth: 1440, maxHeight: 900, framesPerSecond: 30, bitrate: nil))
    }

    @Test func customPresetsKeepTheirRateAndPixelBounds() {
        var choice = PictureChoice()
        choice.mode = .custom
        choice.framesPerSecond = 60
        choice.megabits = 7.5
        let cases: [(PictureSize, UInt32?, UInt32?)] = [
            (.fit, 1440, 900), (.full, nil, nil), (.p1080, 1920, 1080), (.p720, 1280, 720),
        ]
        for (size, width, height) in cases {
            choice.size = size
            #expect(choice.followsRoom == (size == .fit))
            #expect(choice.options(room: room) ==
                CaptureOptions(maxWidth: width, maxHeight: height, framesPerSecond: 60, bitrate: 7_500_000))
        }
    }

    @Test func invalidSavedChoicesUseTheExistingFallbacks() {
        let suite = UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set("custom", forKey: PictureChoice.modeKey)
        defaults.set("unknown", forKey: PictureChoice.sizeKey)
        defaults.set(24, forKey: PictureChoice.framesKey)
        defaults.set(-1, forKey: PictureChoice.megabitsKey)
        let choice = PictureChoice(defaults: defaults)
        #expect(choice.mode == .custom)
        #expect(choice.size == .fit)
        #expect(choice.framesPerSecond == 30)
        #expect(choice.megabits == 10)
        defaults.set(0.5, forKey: PictureChoice.megabitsKey)
        #expect(PictureChoice(defaults: defaults).megabits == 1)
        defaults.set(99, forKey: PictureChoice.megabitsKey)
        #expect(PictureChoice(defaults: defaults).megabits == 50)
    }

    @Test func controlsOfferTheExistingFrameRatesAndBitrateRange() {
        #expect(PictureChoice.frameRates == [15, 30, 60])
        #expect(PictureChoice.megabits == 1...50)
        #expect(PictureChoice().framesPerSecond == 30)
        #expect(PictureChoice().megabits == 10)
    }

    @Test func resizingUsesAPerAxisThresholdAndATwoPixelTolerance() {
        var choice = PictureChoice()
        let asked = CGSize(width: 1000, height: 800)
        func resize(_ width: Int, _ height: Int, picture: CGSize) -> Bool {
            choice.shouldResize(askedFor: asked, picture: picture, wanted: CGSize(width: width, height: height))
        }
        #expect(!choice.shouldResize(askedFor: .zero, picture: asked, wanted: room))
        #expect(!resize(1050, 840, picture: asked))
        #expect(resize(1051, 800, picture: CGSize(width: 998, height: 600)))
        #expect(resize(1000, 841, picture: CGSize(width: 700, height: 802)))
        #expect(!resize(1100, 900, picture: CGSize(width: 997, height: 797)))
        let small = CGSize(width: 640, height: 480)
        #expect(!resize(638, 478, picture: small))
        #expect(resize(637, 480, picture: small))
        #expect(resize(640, 477, picture: small))
        choice.mode = .custom
        #expect(resize(1200, 900, picture: asked))
        for fixed in [PictureSize.full, .p1080, .p720] {
            choice.size = fixed
            #expect(!resize(1200, 900, picture: asked))
        }
    }
}
