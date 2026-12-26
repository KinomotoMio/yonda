import ImageIO
import SwiftUI
import UniformTypeIdentifiers
import YondaCore
import YondaSupport

/// A notification may arrive before the first list of calls. It already knows to open
/// this window. The question, the pixels and the SSH destination come from the viewer.
struct PictureCallView: View {
    let place: CallPlace
    let calls: Calls
    @State private var frame: FrozenWindow?
    @State private var failed = false
    @State private var attempt = 0

    private var asked: Asked? { calls.current(at: place) }

    var body: some View {
        Group {
            if let frame {
                WindowReplyView(calls: calls, frame: frame, words: calls.drafts[place] ?? "")
                    .id(frame.id)
            } else if failed || (asked != nil && asked?.state != .waiting) {
                ContentUnavailableView {
                    Label("Could not open this picture.", systemImage: "photo")
                } actions: {
                    if asked == nil || asked?.state == .waiting {
                        Button("Try Again") { attempt += 1 }
                    }
                }
                .frame(minWidth: 460, minHeight: 260)
            } else {
                ProgressView().frame(minWidth: 460, minHeight: 260)
            }
        }
        .task(id: Request(number: asked?.call.number, attempt: attempt)) {
            // Keep a loaded frame and any draft through a temporary disconnect.
            if let frame, asked == nil || asked?.call == frame.asked.call { return }
            frame = nil
            failed = false
            if asked == nil {
                // A change to the observed number restarts this task as soon as it arrives.
                try? await Task.sleep(for: .seconds(20))
                if !Task.isCancelled { failed = true }
                return
            }
            guard let asked, asked.state == .waiting else { return }
            do {
                let loaded = try await calls.sharedFrame(for: asked)
                if !Task.isCancelled { frame = loaded }
            } catch {
                if !Task.isCancelled { failed = true }
            }
        }
    }

    private struct Request: Equatable {
        let number: UInt32?
        let attempt: Int
    }
}

extension Calls {
    func sharedFrame(for asked: Asked) async throws -> FrozenWindow {
        guard let reference = asked.call.onPicture, asked.state == .waiting, !asked.isOutOfReach else {
            throw CocoaError(.fileReadNoSuchFile)
        }
        let destination = asked.host == nil ? nil : session?.host
        let data = try await picture(for: asked)
        try Task.checkCancellation()
        let image = try await Task.detached(priority: .userInitiated) {
            try FrozenWindow.original(data, for: reference)
        }.value
        let frame = FrozenWindow(asked: asked, title: reference.app, image: image, destination: destination)
        guard canAnswer(frame) else { throw CocoaError(.fileReadNoSuchFile) }
        return frame
    }
}

extension FrozenWindow {
    /// Check dimensions before allocating decoded pixels, and never fit a new picture to
    /// coordinates supplied for a different one.
    static func original(_ data: Data, for reference: PictureReference) throws -> CGImage {
        let width = UInt64(reference.width), height = UInt64(reference.height)
        let mark = reference.mark
        guard width * height <= 64 * 1024 * 1024, mark.width > 0, mark.height > 0,
            UInt64(mark.x) + UInt64(mark.width) <= width, UInt64(mark.y) + UInt64(mark.height) <= height,
            let source = CGImageSourceCreateWithData(data as CFData, nil),
            CGImageSourceGetType(source) as String? == UTType.png.identifier,
            CGImageSourceGetCount(source) == 1, CGImageSourceGetStatus(source) == .statusComplete,
            let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
            properties[kCGImagePropertyPixelWidth] as? UInt64 == width,
            properties[kCGImagePropertyPixelHeight] as? UInt64 == height,
            let image = CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary),
            CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete, image.width == width, image.height == height
        else { throw CocoaError(.fileReadCorruptFile) }
        return image
    }
}
