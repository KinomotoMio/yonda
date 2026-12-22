import AppKit

/// The uppermost row of a page or of the other Mac's screen, drawn on upwards behind the
/// toolbar.
///
/// A row and not a reflection: a page that begins with a narrow band would have the band
/// again above it, and the toolbar across both.
struct PageEdge {
    let row: CGImage
    /// Whether what stands on it has to be light.
    let isDark: Bool
    /// The colours it ends in, on the left and on the right.
    let ends: [CGColor]

    /// `picture` is the uppermost row, or a few more of a page that is scrolled: text may be
    /// passing under the edge then, and one row of it would be drawn out into stripes. Every
    /// column takes its middle colour, and then the middle one of the columns within `reach`
    /// of it. That leaves out strokes both ways and keeps a border between two wide parts
    /// where it is.
    ///
    /// The `corners` at either end are not the picture's but what is around its round ones:
    /// the row goes on there as it is beside them.
    init?(of picture: CGImage, reach: Int, corners: Int = 0) {
        let (width, height) = (picture.width, picture.height)
        let space = picture.colorSpace.flatMap { $0.model == .rgb ? $0 : nil } ?? CGColorSpace(name: CGColorSpace.sRGB)!
        func drawing(_ height: Int) -> CGContext? {
            CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        }
        guard width > 0, height > 0, let from = drawing(height), let to = drawing(1) else { return nil }
        from.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let read = from.data?.assumingMemoryBound(to: UInt8.self), let write = to.data?.assumingMemoryBound(to: UInt8.self) else { return nil }

        var light = 0.0
        var columns = [UInt8](repeating: 0, count: width)
        for (channel, weight) in [0.299, 0.587, 0.114].enumerated() {
            var middle = Middle()
            for x in 0..<width {
                for y in 0..<height { middle.add(read[(y * width + x) * 4 + channel]) }
                columns[x] = middle.value
                for y in 0..<height { middle.remove(read[(y * width + x) * 4 + channel]) }
            }
            for x in 0..<min(reach, width) { middle.add(columns[x]) }
            for x in 0..<width {
                if x + reach < width { middle.add(columns[x + reach]) }
                if x - reach > 0 { middle.remove(columns[x - reach - 1]) }
                write[x * 4 + channel] = middle.value
                light += weight * Double(middle.value)
            }
            let corners = min(corners, (width - 1) / 2)
            for x in 0..<corners {
                write[x * 4 + channel] = write[corners * 4 + channel]
                write[(width - 1 - x) * 4 + channel] = write[(width - 1 - corners) * 4 + channel]
            }
        }
        guard let row = to.makeImage() else { return nil }
        self.row = row
        isDark = light / Double(width) / 255 < 0.5
        ends = [0, width - 1].compactMap { x in
            CGColor(colorSpace: space, components: (0..<3).map { CGFloat(write[x * 4 + $0]) / 255 } + [1])
        }
    }

    /// The middle one of some values that come and go.
    private struct Middle {
        private var counts = [Int](repeating: 0, count: 256)
        private var held = 0
        /// Where the middle was last, and how many are below that: it seldom moves far.
        private var at = 0
        private var below = 0

        mutating func add(_ value: UInt8) {
            counts[Int(value)] += 1
            held += 1
            if Int(value) < at { below += 1 }
        }

        mutating func remove(_ value: UInt8) {
            counts[Int(value)] -= 1
            held -= 1
            if Int(value) < at { below -= 1 }
        }

        var value: UInt8 {
            mutating get {
                while below * 2 > held, at > 0 {
                    at -= 1
                    below -= counts[at]
                }
                while (below + counts[at]) * 2 <= held, at < 255 {
                    below += counts[at]
                    at += 1
                }
                return UInt8(at)
            }
        }
    }
}

/// Fills itself with the row. The page changes it many times a second while it moves, which is
/// nothing the rest of the window needs to hear of.
@MainActor
final class PageEdgeView: NSView {
    var edge: PageEdge? {
        didSet { layer?.contents = edge?.row }
    }

    /// With `fades`, less and less of it towards the bottom, to go over what passes under it.
    init(fades: Bool = false) {
        super.init(frame: .zero)
        wantsLayer = true
        if fades {
            let mask = CAGradientLayer()
            mask.colors = [1, 0.75, 0.3, 0].map { CGColor(gray: 0, alpha: $0) }
            // A layer's own coordinates begin at the bottom here.
            mask.startPoint = CGPoint(x: 0.5, y: 1)
            mask.endPoint = CGPoint(x: 0.5, y: 0)
            layer?.mask = mask
        }
        layer?.contentsGravity = .resize
        layer?.magnificationFilter = .nearest
        layer?.actions = ["contents": NSNull()]
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer?.mask?.frame = bounds
        CATransaction.commit()
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}
