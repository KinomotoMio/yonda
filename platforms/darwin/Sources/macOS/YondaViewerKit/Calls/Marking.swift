import AppKit
import Observation
import YondaCore

/// The places in a page that an agent marked: where they are, as the page tells it, and which
/// of them the person is at. They may appear late, move, and go.
@MainActor
@Observable
final class Marking {
    enum Sight: Equatable {
        /// The page is still coming.
        case looking
        case inSight
        /// It is scrolled away, or something is over it.
        case outOfSight
        /// It was never there.
        case missing
        /// It was there.
        case gone
    }

    /// Where an element is, and what part of the window it can be seen in, in the page's own
    /// coordinates.
    struct Spot: Equatable {
        var box: CGRect
        /// Nil where all of it is under something.
        var opening: CGRect?
    }

    /// Of each mark, in their order.
    private(set) var sights: [Sight] = []
    /// The place the person is at is where the reply floats, and the page cannot scroll it
    /// away from there: it has to keep clear of the reply.
    private(set) var isUnderReply = false

    /// The marks that were seen in any page opened for this call.
    @ObservationIgnored private(set) var found: Set<Int> = []
    @ObservationIgnored private var marks: [YondaCore.Mark] = []
    @ObservationIgnored private var spots: [Spot?] = []
    /// Those that were in the page as it is now, and when they went.
    @ObservationIgnored private var were: Set<Int> = []
    @ObservationIgnored private var since: [Int: ContinuousClock.Instant] = [:]
    /// The page has had the time it takes to show what it has.
    @ObservationIgnored private var hasSettled = false
    /// The mark the person is at still has to be brought into view.
    @ObservationIgnored private var isToBring = false
    @ObservationIgnored private var at: Int?
    @ObservationIgnored private var later: [Task<Void, Never>] = []
    @ObservationIgnored let view = MarksView()
    @ObservationIgnored var ask: (_ script: String, _ arguments: [String: Any]) async -> [String: Any]? = { _, _ in nil }
    /// How much of the page's bottom the reply is over, and between which sides.
    @ObservationIgnored var covered: () -> CGRect? = { nil }

    static let patience = Duration.seconds(3)
    static let grace = Duration.milliseconds(800)

    /// Marks other places, or none, in the page that is about to come.
    func mark(_ marks: [YondaCore.Mark], anew: Bool = false) {
        guard anew || marks != self.marks else { return }
        self.marks = marks
        found = []
        isUnderReply = false
        began()
        if marks.isEmpty { view.at = nil }
        tell()
    }

    /// There is another page, or the same anew.
    func began() {
        later.forEach { $0.cancel() }
        later = []
        (spots, were, since, hasSettled) = (Array(repeating: nil, count: marks.count), [], [:], false)
        isToBring = at != nil
        isUnderReply = false
        view.show([], notes: [])
        settle()
        tell()
    }

    private func tell() {
        let selectors = marks.map(\.selector)
        Task { _ = await ask("yonda.mark(selectors)", ["selectors": selectors]) }
    }

    /// All of the page is here. What a script adds may still come.
    func arrived() {
        guard !marks.isEmpty else { return }
        after(Self.patience) { $0.hasSettled = true }
        // Pictures that came late have moved everything.
        after(.milliseconds(300)) { if $0.isToBring { $0.bring(smoothly: false) } }
        after(.milliseconds(1200)) { $0.isToBring = $0.isToBring && $0.at.map { $0 < self.spots.count && self.spots[$0] == nil } ?? false }
    }

    /// The person is with the page now, and it is not to be scrolled away under them.
    func used() { isToBring = false }

    /// Goes to a mark, or to none of them.
    func go(to index: Int?, smoothly: Bool = true) {
        at = index
        view.at = index
        isUnderReply = false
        isToBring = index != nil
        if index != nil { bring(smoothly: smoothly && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion) }
    }

    /// The same page in another version comes to the front: what the person is at is in view
    /// here too, if it was there.
    func stay(with other: Marking) async {
        guard let at, other.sight(of: at) == .inSight else { return }
        // As far as it is scrolled there is best, if any of it can be seen so.
        let below = covered()?.height ?? 0
        _ = await ask("yonda.bring(index, below, false, true)", ["index": at, "below": below])
        await findSide()
        checkRoom()
    }

    private func bring(smoothly: Bool) {
        guard let at, at < spots.count, spots[at] != nil else { return }
        let below = covered()?.height ?? 0
        if hasSettled { isToBring = false }
        Task {
            _ = await ask("yonda.bring(index, below, isSmooth, false)", ["index": at, "below": below, "isSmooth": smoothly])
            if !smoothly { await findSide() }
        }
        checkRoom()
    }

    /// Puts the note where it hides nothing of the page, if there is such a side.
    private func findSide() async {
        let parts = view.sides.map { side -> Any in
            guard let side else { return NSNull() }
            return ["x": side.minX, "y": side.minY, "width": side.width, "height": side.height]
        }
        guard !parts.isEmpty, let bare = await ask("return yonda.bare(parts)", ["parts": parts])?["bare"] as? [Bool] else { return }
        view.side = bare.indices.first { bare[$0] && view.sides[safe: $0].flatMap { $0 } != nil }
    }

    /// Once nothing moves any more.
    private func checkRoom() {
        after(.milliseconds(700)) {
            Task { [marking = $0] in await marking.findSide() }
            guard let at = $0.at, at < $0.spots.count, let spot = $0.spots[at], let covered = $0.covered() else { return }
            let seen = spot.opening.map { $0.intersection(spot.box) } ?? .null
            if !seen.isNull, seen.maxY > covered.minY + 4, seen.minY < covered.maxY, seen.maxX > covered.minX, seen.minX < covered.maxX, !$0.isUnderReply {
                $0.isUnderReply = true
            }
        }
    }

    private func after(_ time: Duration, _ act: @escaping @MainActor (Marking) -> Void) {
        later.removeAll(where: \.isCancelled)
        later.append(Task { [weak self] in
            guard (try? await Task.sleep(for: time)) != nil, let self else { return }
            act(self)
            self.settle()
        })
    }

    /// What the page says of the marks, whenever that has changed.
    func heard(_ spots: [Spot?]) {
        guard spots.count == marks.count else { return }
        let isNew = at.map { $0 < spots.count && spots[$0] != nil && self.spots[$0] == nil } ?? false
        self.spots = spots
        for (index, spot) in spots.enumerated() {
            if spot != nil {
                were.insert(index)
                found.insert(index)
                since[index] = nil
            } else if were.contains(index), since[index] == nil {
                // A page that draws itself again takes things away for a moment.
                since[index] = .now
                after(Self.grace + .milliseconds(20)) { _ in }
            }
        }
        view.show(spots, notes: marks.map(\.note))
        settle()
        if isNew, isToBring { bring(smoothly: false) }
    }

    private func settle() {
        let now = marks.indices.map { index -> Sight in
            if let spot = spots[index] {
                let seen = spot.opening.map { $0.intersection(spot.box).intersection(view.open) } ?? .null
                return seen.isNull || seen.height < min(8, spot.box.height / 2) || seen.width < min(8, spot.box.width / 2) ? .outOfSight : .inSight
            }
            if let since = since[index] { return .now - since < Self.grace ? sights[safe: index] ?? .looking : .gone }
            return hasSettled ? .missing : .looking
        }
        if now != sights { sights = now }
    }

    func sight(of index: Int) -> Sight { sights[safe: index] ?? .looking }
}

extension Array {
    subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}

/// The lines around the marks, their numbers, and what the agent says to the one the person
/// is at. All of it only to be seen: the page below keeps the pointer.
@MainActor
final class MarksView: NSView {
    private var lines: [MarkLine] = []
    private let note = NoteView()
    private var spots: [Marking.Spot?] = []
    private var notes: [String?] = []
    /// The part of the page nothing floats over, with the page's coordinates beginning there.
    var open: CGRect = .zero { didSet { if open != oldValue { place() } } }
    /// Where the reply floats, in the page's coordinates.
    var covered: () -> CGRect? = { nil }

    /// Where the note would be on each side of its place, in the page's coordinates; nil where
    /// it does not fit. None if there is no note to be seen.
    private(set) var sides: [CGRect?] = []
    /// Which of them hides nothing.
    var side: Int? { didSet { if side != oldValue { placeNote() } } }

    /// The one the person is at. The others are fainter.
    var at: Int? {
        didSet {
            guard at != oldValue else { return }
            side = nil
            place()
            if let at { lines[safe: at]?.greet() }
        }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        addSubview(note)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func show(_ spots: [Marking.Spot?], notes: [String?]) {
        let before = self.spots
        (self.spots, self.notes) = (spots, notes)
        if lines.count != spots.count {
            lines.forEach { $0.removeFromSuperlayer() }
            lines = spots.indices.map { MarkLine(number: spots.count > 1 ? $0 + 1 : nil) }
            for line in lines.reversed() { layer?.insertSublayer(line, below: note.layer) }
        }
        place()
        for (index, spot) in spots.enumerated() where spot != nil && before[safe: index].flatMap({ $0 }) == nil && index == at {
            lines[index].greet()
        }
    }

    private func place() {
        CATransaction.begin()
        defer { CATransaction.commit() }
        // It goes with the page, and not after it.
        CATransaction.setDisableActions(true)
        let scale = window?.backingScaleFactor ?? 2
        for (index, line) in lines.enumerated() {
            line.show(spots[index], isAt: index == at, isAlone: at == nil, in: bounds, from: open.origin, scale: scale)
            line.zPosition = index == at ? 1 : 0
        }
        placeNote()
    }

    private func placeNote() {
        note.isHidden = true
        sides = []
        guard let at, let spot = spots[safe: at].flatMap({ $0 }), let text = notes[safe: at].flatMap({ $0 }), let opening = spot.opening
        else { return }
        let page = CGRect(origin: .zero, size: open.size)
        let seen = spot.box.intersection(opening).intersection(page)
        guard page.width > 60, page.height > 60, !seen.isNull, seen.height >= min(8, spot.box.height / 2), seen.width >= min(8, spot.box.width / 2) else { return }
        var room = page.insetBy(dx: 10, dy: 10)
        if let covered = covered(), covered.minY > page.midY { room.size.height = min(room.height, covered.minY - 6 - room.minY) }
        note.text = text
        let size = note.size(within: min(320, room.width))
        sides = Self.sides(of: seen, for: size, isNumbered: spots.count > 1, in: room)
        // In what it is about only where that is all there is to see.
        let inside = CGPoint(x: max(room.minX, min(seen.maxX, room.maxX) - size.width - 9), y: max(room.minY, seen.minY + 9))
        let origin = side.flatMap { sides[$0] }?.origin ?? sides.compactMap(\.self).first?.origin ?? inside
        note.frame = CGRect(origin: origin, size: size).offsetBy(dx: open.minX, dy: open.minY)
        note.isHidden = false
    }

    /// Above a place, to the right and to the left of it, below it, and above and below its end.
    static func sides(of mark: CGRect, for size: CGSize, isNumbered: Bool, in room: CGRect) -> [CGRect?] {
        // The number stands out from the corner, above and to the left.
        let (gap, corner): (CGFloat, CGFloat) = (9, isNumbered ? 16 : 9)
        func along(_ x: CGFloat) -> CGFloat { min(max(x, room.minX), max(room.minX, room.maxX - size.width)) }
        func down(_ y: CGFloat) -> CGFloat { min(max(y, room.minY), max(room.minY, room.maxY - size.height)) }
        return [
            CGPoint(x: along(mark.minX - 3), y: mark.minY - corner - size.height),
            CGPoint(x: mark.maxX + gap, y: down(mark.midY - size.height / 2)),
            CGPoint(x: mark.minX - corner - size.width, y: down(mark.midY - size.height / 2)),
            CGPoint(x: along(mark.minX - 3), y: mark.maxY + gap),
            CGPoint(x: along(mark.maxX + 3 - size.width), y: mark.minY - gap - size.height),
            CGPoint(x: along(mark.maxX + 3 - size.width), y: mark.maxY + gap),
        ].map { CGRect(origin: $0, size: size) }.map { room.contains($0) ? $0 : nil }
    }
}

/// The line around one place, with its number if there are several. It ends where the place
/// goes on under something else.
private final class MarkLine: CALayer {
    private let line = CALayer()
    private let badge = CALayer()
    private let figure = CATextLayer()
    private static let around: CGFloat = 4
    private static let size: CGFloat = 22

    init(number: Int?) {
        super.init()
        masksToBounds = true
        isHidden = true
        line.cornerRadius = 7
        line.cornerCurve = .continuous
        addSublayer(line)
        guard let number else { return }
        badge.bounds = CGRect(x: 0, y: 0, width: Self.size, height: Self.size)
        badge.cornerRadius = Self.size / 2
        badge.backgroundColor = NSColor.callFill.cgColor
        figure.string = NSAttributedString(
            string: String(number), attributes: [.font: NSFont.systemFont(ofSize: 13, weight: .semibold), .foregroundColor: NSColor.white])
        figure.alignmentMode = .center
        figure.frame = CGRect(x: 0, y: 3, width: Self.size, height: 16)
        badge.addSublayer(figure)
        addSublayer(badge)
    }

    override init(layer: Any) { super.init(layer: layer) }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    func show(_ spot: Marking.Spot?, isAt: Bool, isAlone: Bool, in window: CGRect, from origin: CGPoint, scale: CGFloat) {
        guard let spot, let opening = spot.opening else {
            isHidden = true
            return
        }
        let box = spot.box.offsetBy(dx: origin.x, dy: origin.y)
        let edge = opening.offsetBy(dx: origin.x, dy: origin.y)
        // Room for the line and the number on the sides where the place itself ends.
        let out = Self.size
        let left = edge.minX > box.minX ? edge.minX : box.minX - out
        let top = edge.minY > box.minY ? edge.minY : box.minY - out
        let right = edge.maxX < box.maxX ? edge.maxX : box.maxX + out
        let bottom = edge.maxY < box.maxY ? edge.maxY : box.maxY + out
        guard right > left, bottom > top, box.intersects(edge) else {
            isHidden = true
            return
        }
        isHidden = false
        frame = CGRect(x: left, y: top, width: right - left, height: bottom - top)
        var outline = box.insetBy(dx: -Self.around, dy: -Self.around)
        // What fills the window from side to side has its line in the window too.
        let inside = window.insetBy(dx: 2, dy: 2)
        if box.minX >= window.minX - 1 { outline = outline.trimmed(minX: inside.minX) }
        if box.maxX <= window.maxX + 1 { outline.size.width = min(outline.maxX, inside.maxX) - outline.minX }
        if box.minY >= window.minY - 1 { outline = outline.trimmed(minY: inside.minY) }
        line.frame = outline.offsetBy(dx: -left, dy: -top)
        line.borderWidth = isAt ? 2.5 : 1.5
        line.borderColor = NSColor.callFill.cgColor
        line.opacity = isAt || isAlone ? 1 : 0.45
        // So does its number, but not the number of what is scrolled away.
        let corner = CGPoint(x: line.frame.minX + 3, y: line.frame.minY + 3)
        badge.position = CGPoint(
            x: box.minX >= window.minX - 1 ? max(corner.x, Self.size / 2 + 2 - left) : corner.x,
            y: box.minY >= window.minY - 1 ? max(corner.y, Self.size / 2 + 2 - top) : corner.y)
        badge.opacity = isAt || isAlone ? 1 : 0.7
        for part in [self, line, badge, figure] { part.contentsScale = scale }
    }

    /// Draws the eye to it once.
    func greet() {
        guard !isHidden, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return }
        let size = line.bounds.size
        guard size.width > 0, size.height > 0 else { return }
        let grown = CABasicAnimation(keyPath: "transform")
        grown.fromValue = CATransform3DMakeScale((size.width + 28) / size.width, (size.height + 28) / size.height, 1)
        let seen = CABasicAnimation(keyPath: "opacity")
        seen.fromValue = 0
        let both = CAAnimationGroup()
        both.animations = [grown, seen]
        both.duration = 0.35
        both.timingFunction = CAMediaTimingFunction(name: .easeOut)
        line.add(both, forKey: "greet")
    }
}

extension CGRect {
    fileprivate func trimmed(minX x: CGFloat) -> CGRect { x > minX ? CGRect(x: x, y: minY, width: maxX - x, height: height) : self }
    fileprivate func trimmed(minY y: CGFloat) -> CGRect { y > minY ? CGRect(x: minX, y: y, width: width, height: maxY - y) : self }
}

/// What the agent says to a place, beside it. It lets the page through while the pointer is
/// on it, for the person to see what is under it.
private final class NoteView: NSView {
    private let label = NSTextField(wrappingLabelWithString: "")
    private static let (across, down): (CGFloat, CGFloat) = (11, 7)

    var text: String {
        get { label.stringValue }
        set { if newValue != label.stringValue { label.stringValue = newValue } }
    }

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 10
        layer?.cornerCurve = .continuous
        layer?.backgroundColor = NSColor.callFill.cgColor
        layer?.zPosition = 2
        label.font = .systemFont(ofSize: 13, weight: .medium)
        label.textColor = .white
        label.isSelectable = false
        addSubview(label)
        isHidden = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override var isFlipped: Bool { true }

    func size(within most: CGFloat) -> CGSize {
        let room = CGRect(x: 0, y: 0, width: most - Self.across * 2, height: 10_000)
        let needed = label.cell?.cellSize(forBounds: room) ?? .zero
        return CGSize(width: ceil(needed.width) + Self.across * 2, height: ceil(needed.height) + Self.down * 2)
    }

    override func layout() {
        super.layout()
        guard bounds.width > Self.across * 2, bounds.height > Self.down * 2 else { return }
        label.frame = bounds.insetBy(dx: Self.across, dy: Self.down)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    override func mouseEntered(with event: NSEvent) { animator().alphaValue = 0.12 }
    override func mouseExited(with event: NSEvent) { animator().alphaValue = 1 }
}
