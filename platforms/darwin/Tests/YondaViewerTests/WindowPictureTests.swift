import AppKit
import SwiftUI
import Testing
import YondaCore
@testable import YondaViewerKit

/// With a different colour at the top so that a flipped image cannot pass the check.
func windowTestImage() throws -> CGImage {
    let context = try #require(CGContext(
        data: nil, width: 240, height: 120, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.setFillColor(CGColor(gray: 1, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: 240, height: 120))
    context.setFillColor(CGColor(gray: 0, alpha: 1))
    context.fill(CGRect(x: 0, y: 60, width: 240, height: 60))
    return try #require(context.makeImage())
}

struct WindowPictureTests {
    private func frozen() throws -> FrozenWindow {
        let call = Call(
            number: 1, at: 1, question: "Where?", wants: .answer, page: nil, window: "Player",
            project: nil, servedFrom: nil, caller: nil)
        return try FrozenWindow(asked: Asked(call: call, state: .waiting), title: "Take", image: windowTestImage(), destination: nil)
    }

    @Test func aGestureIsInOriginalPixelsFromTheTopLeftEvenWhenFitted() throws {
        let frame = try frozen()
        let fitted = CGSize(width: 120, height: 60)
        func mark(_ x: CGFloat, _ y: CGFloat, _ toX: CGFloat, _ toY: CGFloat) -> PictureMark? {
            frame.mark(from: CGPoint(x: x, y: y), to: CGPoint(x: toX, y: toY), in: fitted)
        }
        #expect(mark(30.2, 12.5, 31, 13) == PictureMark(x: 60, y: 25, width: 1, height: 1))
        #expect(mark(119.9, 59.9, 119.9, 59.9) == PictureMark(x: 239, y: 119, width: 1, height: 1))
        #expect(mark(94.1, 22, 10, 6) == PictureMark(x: 20, y: 12, width: 169, height: 32))
        #expect(mark(10, 20, -10, 70) == PictureMark(x: 0, y: 40, width: 20, height: 80))
        #expect(mark(-1, 20, 30, 45) == nil)
        #expect(mark(30, 61, 30, 1) == nil)
        #expect(frame.mark(from: .zero, to: .zero, in: .zero) == nil)
    }

    @Test func theBarAndTheReplyFollowOppositeEdgesOfTheSamePicture() throws {
        let image = try windowTestImage()
        #expect(PictureEdge(still: image, atBottom: false)?.isDark == true)
        #expect(PictureEdge(still: image, atBottom: true)?.isDark == false)
    }

    @Test @MainActor func thePreviewFitsTheWholeImageAndTakesTheFirstClick() throws {
        let still = try frozen()
        let desk = CallDesk.open(directory: FileManager.default.temporaryDirectory.appending(path: UUID().uuidString).path)
        let host = NSHostingView(rootView: WindowReplyView(calls: Calls(desk: desk), frame: still, words: ""))
        let window = NSWindow(contentRect: CGRect(origin: .zero, size: host.fittingSize), styleMask: .titled, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        func marker(in view: NSView) -> WindowMarker.Marker? {
            if let found = view as? WindowMarker.Marker { return found }
            return view.subviews.lazy.compactMap { marker(in: $0) }.first
        }
        let view = try #require(marker(in: host))
        #expect(view.bounds.size == still.size)
        #expect(view.acceptsFirstMouse(for: nil))
        func event(_ type: NSEvent.EventType, _ x: CGFloat, _ y: CGFloat) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(
                with: type, location: view.convert(CGPoint(x: x, y: y), to: nil), modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        view.mouseDown(with: try event(.leftMouseDown, 60, 25))
        view.mouseUp(with: try event(.leftMouseUp, 60, 25))
        #expect(view.content?.mark == PictureMark(x: 60, y: 25, width: 1, height: 1))
        view.mouseDown(with: try event(.leftMouseDown, 140, 80))
        view.mouseDragged(with: try event(.leftMouseDragged, 20, 14))
        view.mouseUp(with: try event(.leftMouseUp, 20, 14))
        #expect(view.content?.mark == PictureMark(x: 20, y: 14, width: 120, height: 66))
    }

    @Test @MainActor func theGlassBarWithdrawsAndTheReplyDoesNotCoverTheLastRow() async throws {
        let small = try frozen()
        let context = try #require(CGContext(
            data: nil, width: 1200, height: 600, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.draw(small.image, in: CGRect(x: 0, y: 0, width: 1200, height: 600))
        let still = FrozenWindow(asked: small.asked, title: small.title, image: try #require(context.makeImage()), destination: nil)
        let desk = CallDesk.open(directory: FileManager.default.temporaryDirectory.appending(path: UUID().uuidString).path)
        let host = NSHostingView(rootView: WindowReplyView(calls: Calls(desk: desk), frame: still, words: ""))
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 620, height: 590),
            styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        func views(in view: NSView) -> [NSView] { [view] + view.subviews.flatMap(views(in:)) }
        let marker = try #require(views(in: host).compactMap { $0 as? WindowMarker.Marker }.first)
        let native = try #require(window.standardWindowButton(.closeButton))
        for _ in 0..<80 {
            if native.isHidden && abs(marker.convert(marker.bounds, to: nil).maxY - window.frame.height) < 1 { break }
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(native.isHidden)
        #expect(views(in: host).compactMap { $0 as? NSButton }.count == 3)
        let picture = marker.convert(marker.bounds, to: nil)
        #expect(abs(picture.width - window.frame.width) < 1)
        #expect(abs(picture.maxY - window.frame.height) < 1)
        #expect(picture.minY > AnswerParts.height)
        func hit(_ x: CGFloat, _ y: CGFloat) -> NSView? {
            window.contentView?.superview?.hitTest(CGPoint(x: x, y: y))
        }
        #expect(hit(picture.midX, picture.minY + 1) === marker)
        let down = try #require(NSEvent.mouseEvent(
            with: .leftMouseDown, location: CGPoint(x: picture.midX, y: picture.minY + 0.1), modifierFlags: [], timestamp: 0,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        marker.mouseDown(with: down)
        #expect(marker.content?.mark?.y == 599)
        for _ in 0..<80 where window.isMovable { try await Task.sleep(for: .milliseconds(20)) }
        #expect(!window.isMovable)
        for _ in 0..<40 where hit(30, picture.maxY - 22) !== marker { try await Task.sleep(for: .milliseconds(20)) }
        #expect(hit(30, picture.maxY - 22) === marker)
    }

    @Test func aSharedFrameMustBeACompletePngMatchingBothTheSizeAndTheMark() throws {
        let data = try frozen().png(mark: nil)
        var ref = PictureReference(
            source: 1, sourceAt: 1, app: "Player", width: 240, height: 120, mark: PictureMark(x: 239, y: 119, width: 1, height: 1))
        let image = try FrozenWindow.original(data, for: ref)
        #expect(image.width == 240 && image.height == 120)
        #expect(throws: CocoaError.self) { try FrozenWindow.original(data.prefix(24), for: ref) }
        ref.width = 241
        #expect(throws: CocoaError.self) { try FrozenWindow.original(data, for: ref) }
        ref.width = 240
        ref.mark.width = UInt32.max
        #expect(throws: CocoaError.self) { try FrozenWindow.original(data, for: ref) }
    }

    @Test func thePngContainsTheMarkWithoutCoveringTheTargetOrFlippingThePicture() throws {
        let frame = try frozen()
        func png(_ mark: PictureMark?) throws -> NSBitmapImageRep {
            let data = try frame.png(mark: mark)
            let rep = try #require(NSBitmapImageRep(data: data))
            #expect(rep.pixelsWide == 240 && rep.pixelsHigh == 120)
            return rep
        }
        func red(_ image: NSBitmapImageRep, _ x: Int, _ y: Int) throws -> CGFloat {
            try #require(image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)).redComponent
        }
        let point = try png(PictureMark(x: 60, y: 25, width: 1, height: 1))
        #expect(try red(point, 60, 25) < 0.1)
        #expect(try red(point, 70, 25) > 0.7)
        #expect(try red(point, 70, 95) > 0.99)
        let area = try png(PictureMark(x: 20, y: 12, width: 140, height: 34))
        #expect(try red(area, 70, 12) > 0.7)
        #expect(try red(area, 70, 25) < 0.1)
        let clear = try png(nil)
        #expect(try red(clear, 70, 12) < 0.1)
        #expect(try red(clear, 70, 25) < 0.1)
        #expect(try red(clear, 70, 95) > 0.99)
    }
}
