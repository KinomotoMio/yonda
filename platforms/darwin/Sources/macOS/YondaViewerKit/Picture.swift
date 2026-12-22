import Foundation
import YondaCore

/// How the picture is chosen: by Yonda, to suit the connection, or by the person.
public enum PictureMode: String, Sendable {
    case automatic, custom
}

/// How large a picture to ask for when the person is choosing.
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

/// What the person chose in settings. In automatic mode the rest is not looked at, so two
/// automatic choices are the same choice whatever was left in the custom controls.
public struct PictureChoice: Equatable, Sendable {
    public static let modeKey = "pictureMode"
    public static let sizeKey = "customPictureSize"
    public static let framesKey = "customFramesPerSecond"
    public static let megabitsKey = "customMegabits"
    private static let controls = pictureControls()
    public static let frameRates = controls.frameRates.map(Int.init)
    public static let megabits = controls.minMegabits...controls.maxMegabits
    static let defaultFrames = Int(controls.defaultRate.framesPerSecond)
    static let defaultMegabits = controls.defaultRate.megabits

    public var mode = PictureMode.automatic
    public var size = PictureSize.fit
    public var framesPerSecond = defaultFrames
    public var megabits = defaultMegabits

    public init() {}

    public init(defaults: UserDefaults) {
        guard defaults.string(forKey: Self.modeKey) == PictureMode.custom.rawValue else { return }
        mode = .custom
        size = defaults.string(forKey: Self.sizeKey).flatMap(PictureSize.init) ?? .fit
        let rate = normalizedPictureRate(rate: PictureRate(
            framesPerSecond: UInt32(clamping: defaults.integer(forKey: Self.framesKey)),
            megabits: defaults.double(forKey: Self.megabitsKey)))
        framesPerSecond = Int(rate.framesPerSecond)
        megabits = rate.megabits
    }

    private var preset: PicturePreset { mode == .automatic ? .automatic : size.preset }

    var followsRoom: Bool { viewerFollowsRoom(preset: preset) }

    func shouldResize(askedFor: CGSize, picture: CGSize, wanted: CGSize) -> Bool {
        viewerShouldResize(preset: preset, requested: askedFor.pixels, picture: picture.pixels, room: wanted.pixels)
    }

    func options(room: CGSize) -> CaptureOptions {
        let rate = PictureRate(framesPerSecond: UInt32(clamping: framesPerSecond), megabits: megabits)
        return viewerCaptureOptions(preset: preset, room: room.pixels, custom: rate)
    }
}
