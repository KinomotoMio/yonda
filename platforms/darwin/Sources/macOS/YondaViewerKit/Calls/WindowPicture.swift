import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers
import YondaCore
import YondaSupport

/// A choice offered to the person, not an image. Only the chosen window is captured.
package struct WindowSource: Identifiable {
    package let id: UInt32
    let title: String
    let take: @MainActor () async throws -> CGImage

    package init(id: UInt32, title: String, take: @escaping @MainActor () async throws -> CGImage) {
        (self.id, self.title, self.take) = (id, title, take)
    }
}

/// The same immutable image is shown, pointed at and sent. Coordinates are in the original
/// PNG, measured from the top left, even when the picture was fitted into a smaller view.
struct FrozenWindow: Identifiable {
    let id = UUID()
    let asked: Asked
    let title: String
    let image: CGImage
    /// The SSH destination, independent of the display name of the host.
    let destination: String?
    var size: CGSize { CGSize(width: image.width, height: image.height) }

    func description(mark: PictureMark?) -> WindowPicture {
        WindowPicture(width: UInt32(image.width), height: UInt32(image.height), mark: mark)
    }

    func saying(words: String, mark: PictureMark?) -> Saying {
        if asked.call.wants == .hands { return .done(words) }
        if asked.call.onPicture != nil && mark == nil { return .said(words) }
        if !words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return .said(words) }
        // The button itself is the answer, even to a host that predates window marks.
        return .said(mark == nil ? String(localized: "See the window picture.") : String(localized: "Right here"))
    }

    func mark(from start: CGPoint, to end: CGPoint, in view: CGSize) -> PictureMark? {
        guard view.width > 0, view.height > 0, CGRect(origin: .zero, size: view).contains(start) else { return nil }
        let sx = size.width / view.width, sy = size.height / view.height
        let point = hypot(end.x - start.x, end.y - start.y) < 4
        let x = max(0, min(size.width - 1, floor((point ? start.x : min(start.x, end.x)) * sx)))
        let y = max(0, min(size.height - 1, floor((point ? start.y : min(start.y, end.y)) * sy)))
        let right = min(size.width, ceil(max(start.x, end.x) * sx))
        let bottom = min(size.height, ceil(max(start.y, end.y) * sy))
        return PictureMark(
            x: UInt32(x), y: UInt32(y), width: point ? 1 : UInt32(max(1, right - x)),
            height: point ? 1 : UInt32(max(1, bottom - y)))
    }

    /// Both the preview and the PNG use this path. A ring leaves a digit underneath readable.
    func draw(_ mark: PictureMark, in context: CGContext, fromAgent: Bool = false) {
        let weight = max(2, size.width / 480)
        let rect = CGRect(x: Int(mark.x), y: Int(mark.y), width: Int(mark.width), height: Int(mark.height))
        let path: CGPath
        if mark.width == 1, mark.height == 1 {
            let radius = weight * (fromAgent ? 6.5 : 5)
            path = CGPath(ellipseIn: rect.insetBy(dx: -radius, dy: -radius), transform: nil)
        } else {
            let radius = min(weight * 2, min(rect.width, rect.height) / 2)
            path = CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)
        }
        context.saveGState()
        defer { context.restoreGState() }
        for (color, width) in [
            (CGColor(gray: 0, alpha: 0.5), weight * 2.5),
            (CGColor(gray: 1, alpha: 1), weight * 1.9),
            (fromAgent ? CGColor(red: 0, green: 0.43, blue: 1, alpha: 1) : CGColor(red: 0.85, green: 0.25, blue: 0.06, alpha: 1), weight),
        ] {
            context.addPath(path)
            context.setStrokeColor(color)
            context.setLineWidth(width)
            context.strokePath()
        }
    }

    func png(mark: PictureMark?) throws -> Data {
        var still = image
        if let mark {
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                let context = CGContext(
                    data: nil, width: image.width, height: image.height, bitsPerComponent: 8,
                    bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { throw CocoaError(.fileWriteUnknown) }
            context.draw(image, in: CGRect(origin: .zero, size: size))
            context.translateBy(x: 0, y: size.height)
            context.scaleBy(x: 1, y: -1)
            draw(mark, in: context)
            guard let drawn = context.makeImage() else { throw CocoaError(.fileWriteUnknown) }
            still = drawn
        }
        let data = NSMutableData()
        guard let target = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)
        else { throw CocoaError(.fileWriteUnknown) }
        CGImageDestinationAddImage(target, still, nil)
        guard CGImageDestinationFinalize(target) else { throw CocoaError(.fileWriteUnknown) }
        return data as Data
    }
}

@MainActor
extension Calls {
    /// A window can be open for several conversations at once. Let the person pick
    /// the question, not whichever agent happened to call last.
    func questions(for window: RemoteWindow) -> [Asked] {
        guard let session, session.all.contains(where: { $0 === window }), let shown = window.windowForReply else { return [] }
        return waiting.filter { asked in
            guard asked.host == session.hostLabel, !asked.isOutOfReach, let name = asked.call.window else { return false }
            return SoughtWindow(name: name).isSurely(shown)
        }
    }

    func sources(for asked: Asked) async throws -> [WindowSource] {
        guard let name = asked.call.window, !asked.onlyTells else { return [] }
        if asked.host == nil { return try await localWindows?(name) ?? [] }
        return session?.all.compactMap { source(for: asked, in: $0) } ?? []
    }

    func source(for asked: Asked, in window: RemoteWindow) -> WindowSource? {
        guard let info = window.windowForReply, questions(for: window).contains(where: { $0.id == asked.id && $0.call == asked.call })
        else { return nil }
        let title = info.title.isEmpty ? info.app : info.title
        return WindowSource(id: info.id, title: title) { [weak window] in
            guard let window, let current = window.windowForReply, current.id == info.id,
                current.app == info.app, current.bundle == info.bundle, let image = window.video.still()
            else { throw YondaError.Failed(message: String(localized: "That window is no longer available.")) }
            return image
        }
    }

    func canAnswer(_ frame: FrozenWindow) -> Bool {
        let asked = frame.asked
        if let reference = asked.call.onPicture {
            guard frame.image.width == reference.width, frame.image.height == reference.height else { return false }
        } else if asked.call.window == nil || asked.onlyTells {
            return false
        }
        guard let now = all.first(where: { $0.id == asked.id }), now.state == .waiting, now.call == asked.call, !now.isOutOfReach
        else { return false }
        if asked.host == nil { return frame.destination == nil }
        guard let session else { return false }
        return session.host == frame.destination && session.hostLabel == asked.host
    }

    func send(_ frame: FrozenWindow, mark: PictureMark?, saying: Saying) async throws {
        // A follow-up adds words and coordinates. Its blue mark is only an overlay in this viewer.
        let picture: Data?
        if frame.asked.call.onPicture == nil {
            picture = try await Task.detached(priority: .userInitiated) { try frame.png(mark: mark) }.value
        } else {
            picture = nil
        }
        // Encoding can take long enough for a replacement, withdrawal, or change of host.
        guard canAnswer(frame) else {
            throw YondaError.Failed(message: String(localized: "This question is no longer available. The picture was not sent."))
        }
        var reply = saying.answer
        if picture != nil || mark != nil { reply.windowPicture = frame.description(mark: mark) }
        try await answer(frame.asked, with: reply, picture: picture)
        drafts[frame.asked.place] = nil
    }
}
