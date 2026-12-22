import Foundation
import Testing
import YondaCore
@testable import YondaViewerKit

@Suite struct PictureTests {
    let room = CGSize(width: 1440, height: 900)

    private func saved(_ values: [String: Any]) -> PictureChoice {
        let suite = UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        for (key, value) in values { defaults.set(value, forKey: key) }
        return PictureChoice(defaults: defaults)
    }

    @Test func nothingChosenSuitsTheConnection() {
        let choice = saved([:])
        #expect(choice == PictureChoice())
        #expect(choice.followsRoom)
        #expect(choice.options(room: room) ==
            CaptureOptions(maxWidth: 1440, maxHeight: 900, framesPerSecond: 60, bitrate: nil))
    }

    @Test func eachIsChosenApartFromTheOthers() {
        #expect(saved([PictureChoice.framesKey: 30]).options(room: room) ==
            CaptureOptions(maxWidth: 1440, maxHeight: 900, framesPerSecond: 30, bitrate: nil))
        #expect(saved([PictureChoice.megabitsKey: 20.0]).options(room: room) ==
            CaptureOptions(maxWidth: 1440, maxHeight: 900, framesPerSecond: 60, bitrate: 20_000_000))
        let cases: [(PictureSize, UInt32?, UInt32?)] = [
            (.fit, 1440, 900), (.full, nil, nil), (.p1080, 1920, 1080), (.p720, 1280, 720),
        ]
        for (size, width, height) in cases {
            let choice = saved([PictureChoice.sizeKey: size.rawValue])
            #expect(choice.followsRoom == (size == .fit))
            #expect(choice.options(room: room) ==
                CaptureOptions(maxWidth: width, maxHeight: height, framesPerSecond: 60, bitrate: nil))
        }
    }

    @Test func whatIsSavedAndCannotBeUsedIsNotChosen() {
        #expect(saved([PictureChoice.sizeKey: "unknown", PictureChoice.framesKey: 24, PictureChoice.megabitsKey: -1]) == PictureChoice())
        #expect(PictureChoice.frameRates == [15, 30, 60])
        #expect(PictureChoice.megabits.allSatisfy { saved([PictureChoice.megabitsKey: $0]).megabits == $0 })
    }

    @Test func aRoomThatTookThePicturesShapeAsksForNothing() {
        var choice = PictureChoice()
        let asked = CGSize(width: 2360, height: 1416), picture = CGSize(width: 2360, height: 1326)
        #expect(!choice.shouldResize(askedFor: asked, picture: picture, wanted: CGSize(width: 2360, height: 1328)))
        #expect(choice.shouldResize(askedFor: asked, picture: picture, wanted: CGSize(width: 1800, height: 1013)))
        choice.size = .p1080
        #expect(!choice.shouldResize(askedFor: asked, picture: picture, wanted: CGSize(width: 1800, height: 1013)))
    }
}
