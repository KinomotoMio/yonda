import Foundation
import YondaCore

/// How large a picture to ask for.
public enum PictureSize: String, CaseIterable, Sendable {
    /// As many pixels as the room for the picture has.
    case fit
    /// Every pixel the host has.
    case full
    case p1080
    case p720

    var title: LocalizedStringResource {
        switch self {
        case .fit: "Fits the Window"
        case .full: "Full Size"
        case .p1080: "Up to 1920 × 1080"
        case .p720: "Up to 1280 × 720"
        }
    }

    var preset: PicturePreset {
        switch self {
        case .fit: .fit
        case .full: .full
        case .p1080: .hd1080
        case .p720: .hd720
        }
    }
}

private extension CGSize {
    /// The session has already applied the display scale and rounded to pixels.
    var pixels: PixelSize { PixelSize(width: UInt32(width), height: UInt32(height)) }
}

/// What the person chose of the picture. Each is chosen apart from the others, and what is
/// not chosen suits the connection.
public struct PictureChoice: Equatable, Sendable {
    public static let sizeKey = "pictureSize"
    public static let framesKey = "pictureFramesPerSecond"
    /// 0 leaves it to the connection.
    public static let megabitsKey = "pictureMegabits"
    private static let controls = pictureControls()
    public static let frameRates = controls.frameRates.map(Int.init)
    public static let megabits = controls.megabits
    static let defaultFrames = Int(controls.defaultRate.framesPerSecond)

    public var size = PictureSize.fit
    public var framesPerSecond = defaultFrames
    public var megabits: Double?

    public init() {}

    public init(defaults: UserDefaults) {
        size = defaults.string(forKey: Self.sizeKey).flatMap(PictureSize.init) ?? .fit
        let rate = normalizedPictureRate(rate: PictureRate(
            framesPerSecond: UInt32(clamping: defaults.integer(forKey: Self.framesKey)),
            megabits: defaults.double(forKey: Self.megabitsKey)))
        framesPerSecond = Int(rate.framesPerSecond)
        megabits = rate.megabits
    }

    var followsRoom: Bool { viewerFollowsRoom(preset: size.preset) }

    func shouldResize(askedFor: CGSize, picture: CGSize, wanted: CGSize) -> Bool {
        viewerShouldResize(preset: size.preset, requested: askedFor.pixels, picture: picture.pixels, room: wanted.pixels)
    }

    func options(room: CGSize) -> CaptureOptions {
        let rate = PictureRate(framesPerSecond: UInt32(clamping: framesPerSecond), megabits: megabits)
        return viewerCaptureOptions(preset: size.preset, room: room.pixels, rate: rate)
    }
}
