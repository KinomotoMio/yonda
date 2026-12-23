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
    /// Of a page only its ground is to go on: colours that are the very same for `ground`
    /// columns or more, or change smoothly over much of the page. A photograph or a button
    /// would be drawn out into stripes, and what is beside it goes on in its place.
    ///
    /// The `corners` at either end are not the picture's but what is around its round ones:
    /// the row goes on there as it is beside them.
    init?(of picture: CGImage, reach: Int, ground: Int = 0, corners: Int = 0) {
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

        var columns = [SIMD3<UInt8>](repeating: .zero, count: width)
        for channel in 0..<3 {
            var middle = Middle()
            for x in 0..<width {
                for y in 0..<height { middle.add(read[(y * width + x) * 4 + channel]) }
                columns[x][channel] = middle.value
                for y in 0..<height { middle.remove(read[(y * width + x) * 4 + channel]) }
            }
        }
        // Where there is no ground there is no telling what is beside what: one colour for all.
        let reach = ground == 0 || Self.keep(ground, in: &columns) ? reach : width

        var light = 0.0
        for (channel, weight) in [0.299, 0.587, 0.114].enumerated() {
            var middle = Middle()
            for x in 0..<min(reach, width) { middle.add(columns[x][channel]) }
            for x in 0..<width {
                if x + reach < width { middle.add(columns[x + reach][channel]) }
                if x - reach > 0 { middle.remove(columns[x - reach - 1][channel]) }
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

    /// Puts the nearest ground in the place of whatever is not, if there is any.
    private static func keep(_ ground: Int, in columns: inout [SIMD3<UInt8>]) -> Bool {
        let width = columns.count
        var wide: [SIMD3<UInt8>: Int] = [:]
        for colour in columns { wide[colour, default: 0] += 1 }
        var isGround = columns.map { wide[$0, default: 0] >= ground }
        // A band along the side, however narrow.
        for side in [Array(0..<width), (0..<width).reversed()] {
            let band = side.prefix { columns[$0] == columns[side[0]] }
            if band.count >= 4 { for x in band { isGround[x] = true } }
        }
        // A colour that turns into another.
        var start = 0
        for x in 1...width {
            if x < width, (0..<3).allSatisfy({ abs(Int(columns[x][$0]) - Int(columns[x - 1][$0])) <= 3 }) { continue }
            if (x - start) * 3 >= width { for x in start..<x { isGround[x] = true } }
            start = x
        }
        let kept = isGround.indices.filter { isGround[$0] }
        guard !kept.isEmpty else { return false }
        var nearest = 0
        for x in 0..<width {
            while nearest < kept.count - 1, abs(kept[nearest + 1] - x) <= abs(kept[nearest] - x) { nearest += 1 }
            // What is written has been passed, and what is ahead is as it was.
            columns[x] = columns[kept[nearest]]
        }
        return true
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
