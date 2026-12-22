import AppKit
import SwiftUI
import Testing
@testable import YondaViewerKit

/// How the picture of the other Mac sits in the window here.
@Suite struct RemotePictureTests {
    @Test func aPictureFillsAnAreaOfAllButItsShape() {
        let picture = CGSize(width: 2360, height: 1326)
        let area = CGSize(width: 1180, height: 664)
        #expect(RemotePicture.fitted(picture, in: area) == area)
        #expect(RemotePicture.fitted(picture, in: CGSize(width: 1180, height: 900)) == CGSize(width: 1180, height: 663))
    }

    @Test func theWindowClosesInOnThePicture() {
        let least = CGSize(width: 460, height: 200)
        let screen = CGSize(width: 2560, height: 1440), room = CGSize(width: 1180, height: 708)
        #expect(ShapedWindow.picture(screen, in: room, least: least) == CGSize(width: 1180, height: 664))
        #expect(ShapedWindow.picture(CGSize(width: 900, height: 1200), in: room, least: least) == CGSize(width: 531, height: 708))
        // Not larger than it is there, nor narrower than its toolbar.
        #expect(ShapedWindow.picture(CGSize(width: 800, height: 600), in: room, least: least) == CGSize(width: 800, height: 600))
        #expect(ShapedWindow.picture(CGSize(width: 400, height: 850), in: room, least: least) == CGSize(width: 460, height: 708))
    }

    @Test func thePictureFollowsTheEdgeThatWasDragged() {
        let least = CGSize(width: 460, height: 200)
        let screen = CGSize(width: 1600, height: 900), from = CGSize(width: 1120, height: 630)
        func dragged(_ width: CGFloat, _ height: CGFloat) -> CGSize {
            ShapedWindow.picture(screen, dragged: from, to: CGSize(width: width, height: height), least: least, most: 1000)
        }
        #expect(dragged(1280, 630) == CGSize(width: 1280, height: 720))
        #expect(dragged(1120, 720) == CGSize(width: 1280, height: 720))
        #expect(dragged(800, 600) == CGSize(width: 800, height: 450))
        #expect(dragged(2400, 630) == CGSize(width: 1778, height: 1000))
    }

    @Test func aRowGoesOnInTheCornersAsItIsBesideThem() throws {
        let width = 200, height = 4
        let context = try #require(CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        context.setFillColor(CGColor(gray: 0, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1))
        context.fill(CGRect(x: 20, y: 0, width: 160, height: height))
        let picture = try #require(context.makeImage())
        let edge = try #require(PageEdge(of: picture, reach: 1, corners: 24))
        for end in edge.ends { #expect(end.components == [1, 1, 1, 1]) }
        let row = NSBitmapImageRep(cgImage: edge.row)
        #expect([0, 10, 100, 199].allSatisfy { row.colorAt(x: $0, y: 0)!.redComponent == 1 })
        #expect(edge.ends.count == 2)
    }

    /// What is in the window is dark while the picture is, and then as the system has it.
    @MainActor @Test func theWindowIsLeftAsTheSystemHasItAfterADarkPicture() async throws {
        final class Seen { var schemes: [ColorScheme] = [] }
        struct Probe: View {
            let isDark: Bool?
            let seen: Seen
            @Environment(\.colorScheme) private var scheme
            var body: some View {
                Color.clear
                    .background { WindowAppearance(isDark: isDark) }
                    .onChange(of: scheme, initial: true) { seen.schemes.append(scheme) }
            }
        }
        let seen = Seen()
        let host = NSHostingView(rootView: Probe(isDark: nil, seen: seen))
        let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        func settle(on scheme: ColorScheme?) async throws {
            for _ in 0..<100 where seen.schemes.last != scheme { try await Task.sleep(for: .milliseconds(10)) }
        }
        try await settle(on: window.effectiveAppearance.name == .darkAqua ? .dark : .light)
        let system = try #require(seen.schemes.last)
        let other = system == .dark ? ColorScheme.light : .dark
        host.rootView = Probe(isDark: other == .dark, seen: seen)
        try await settle(on: other)
        #expect(seen.schemes.last == other)
        host.rootView = Probe(isDark: nil, seen: seen)
        try await settle(on: system)
        #expect(seen.schemes.last == system)
        #expect(window.appearance == nil)
    }
}
