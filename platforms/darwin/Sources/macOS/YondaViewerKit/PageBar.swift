import AppKit
import SwiftUI

/// The top of a window that is all page or picture: the window's own buttons, its
/// title and actions, on glass over the content.
///
/// The page begins at the window's upper edge, and what it has there must be in reach. So the
/// glass is seen when the page appears, and withdraws. It comes back while the pointer rests at
/// the upper edge, as the menu bar does in full screen. The system's toolbar can do neither:
/// it takes every click in its strip, and in full screen has something opaque behind it.
///
/// In full screen the system brings a title bar down with the menu bar, for a pointer at the
/// same edge. What can be done with the page is in that then, and there is no glass.
struct PageBar<Back: View, Actions: View>: ViewModifier {
    let title: String
    let subtitle: String
    let isDarkAbove: Bool?
    var arrivals = 0
    var uses = 0
    var look: () -> Void = {}
    /// There is no page to see that it could be in the way of.
    let stays: Bool
    @ViewBuilder let back: Back
    @ViewBuilder let actions: Actions

    @State private var presence = BarPresence()
    @State private var isFullScreen = false
    @State private var width: CGFloat = 1000
    @Environment(\.accessibilityVoiceOverEnabled) private var isSpoken
    @Environment(\.accessibilityReduceMotion) private var isStill
    @Environment(\.colorScheme) private var systemScheme

    static var height: CGFloat { 36 }
    static var margin: CGFloat { 10 }

    // Nobody who hears the window rests a pointer at its edge.
    private var isShown: Bool { !isFullScreen && (presence.isShown || stays || isSpoken) }

    /// Glass has to go with what is under it, whatever the system is.
    private var scheme: ColorScheme {
        guard !stays, let isDark = isDarkAbove else { return systemScheme }
        return isDark ? .dark : .light
    }

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .top) {
                bar
                    .padding(Self.margin)
                    // Not taken away: its shortcuts are to work without it.
                    .opacity(isShown ? 1 : 0)
                    .blur(radius: isShown || isStill ? 0 : 5)
                    .offset(y: isShown || isStill ? 0 : -Self.margin)
                    .allowsHitTesting(isShown)
                    .animation(.smooth(duration: 0.3), value: isShown)
                    .environment(\.colorScheme, scheme)
                    .ignoresSafeArea()
            }
            .background {
                WindowTop(
                    presence: presence, isShown: isShown, reach: Self.margin * 2 + Self.height,
                    back: AnyView(back.environment(\.isInTitleBar, true)),
                    actions: AnyView(HStack(spacing: 4) { actions }.padding(.trailing, 6).environment(\.isInTitleBar, true))
                ) { isFullScreen = $0 }
                .ignoresSafeArea()
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .onAppear {
                presence.comes = look
                presence.appear()
            }
            .onChange(of: arrivals) { presence.appear() }
            .onChange(of: uses) { presence.withdraw() }
    }

    private var bar: some View {
        GlassEffectContainer(spacing: 8) {
            HStack(spacing: 8) {
                HStack(spacing: 0) {
                    WindowButtons().fixedSize().padding(.trailing, 4)
                    back
                    WindowTitle(title: title, subtitle: width < 700 ? "" : subtitle, most: min(420, max(80, width - 320)))
                }
                .padding(.leading, 13)
                .padding(.trailing, 6)
                .frame(height: Self.height)
                .contentShape(.capsule)
                .glassEffect(.regular, in: .capsule)
                .gesture(WindowDragGesture())
                Spacer(minLength: 0)
                actions
            }
        }
    }
}

extension EnvironmentValues {
    /// In the title bar of full screen, and not on glass.
    @Entry fileprivate var isInTitleBar = false
}

/// Buttons that share a piece of glass in the bar.
struct BarGroup<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(\.isInTitleBar) private var isInTitleBar

    var body: some View {
        let buttons = HStack(spacing: 0) { content }.buttonStyle(BarButton())
        if isInTitleBar {
            buttons
        } else {
            buttons
                .padding(.horizontal, 4)
                .glassEffect(.regular.interactive(), in: .capsule)
        }
    }
}

struct BarButton: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.isInTitleBar) private var isInTitleBar

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14))
            .frame(minWidth: 32, minHeight: isInTitleBar ? 28 : 36)
            .contentShape(.rect)
            .opacity(!isEnabled ? 0.4 : configuration.isPressed ? 0.6 : 1)
    }
}

/// When the bar is there.
@MainActor
@Observable
final class BarPresence {
    enum Pointer { case elsewhere, near, atEdge }

    /// Long enough to be seen by somebody who has just looked up.
    static let introduction = Duration.seconds(1.6)
    /// The pointer passes the edge on its way out of the window, and does not stop there.
    static let rest = Duration.milliseconds(150)
    static let lingering = Duration.milliseconds(350)

    private(set) var isShown = true
    /// It is about to come.
    @ObservationIgnored var comes: () -> Void = {}
    @ObservationIgnored private var pointer = Pointer.elsewhere
    @ObservationIgnored private var next: Task<Void, Never>?

    /// There is another page under it.
    func appear() {
        next?.cancel()
        isShown = true
        if pointer == .elsewhere { set(false, after: Self.introduction) }
    }

    /// The person has turned to the page.
    func withdraw() {
        next?.cancel()
        isShown = false
    }

    func pointer(is now: Pointer) {
        guard now != pointer else { return }
        pointer = now
        next?.cancel()
        switch now {
        case .atEdge where !isShown:
            comes()
            set(true, after: Self.rest)
        case .elsewhere where isShown: set(false, after: Self.lingering)
        default: break
        }
    }

    private func set(_ shown: Bool, after time: Duration) {
        next = Task { [weak self] in
            try? await Task.sleep(for: time)
            if !Task.isCancelled { self?.isShown = shown }
        }
    }
}

/// Sees the pointer at the top of the window, and leaves the page its clicks there.
private struct WindowTop: NSViewRepresentable {
    let presence: BarPresence
    let isShown: Bool
    /// How far down the pointer is with the bar.
    let reach: CGFloat
    /// What is in the title bar in full screen, before the title and at the end.
    let back: AnyView
    let actions: AnyView
    let fullScreen: @MainActor (Bool) -> Void

    final class Top: NSView {
        weak var presence: BarPresence?
        var fullScreen: @MainActor (Bool) -> Void = { _ in }
        var isShown = true { didSet { if isShown != oldValue { settle() } } }
        var reach: CGFloat = 0 { didSet { if reach != oldValue { updateTrackingAreas() } } }
        private static let edge: CGFloat = 10
        private var areas: (edge: NSTrackingArea, near: NSTrackingArea)?
        private var (isAtEdge, isNear) = (false, false)
        private weak var settled: NSWindow?
        private var isFullScreen = false
        private let back = NSHostingView(rootView: AnyView(EmptyView()))
        private let actions = NSHostingView(rootView: AnyView(EmptyView()))
        private var accessories: [NSTitlebarAccessoryViewController] = []
        /// The window puts its buttons back at moments of its own.
        private var watches: [NSKeyValueObservation] = []
        private static let all = NSHashTable<Top>.weakObjects()
        private static let own = NSMapTable<NSWindow, NSArray>.weakToStrongObjects()

        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewWillMove(toWindow new: NSWindow?) {
            super.viewWillMove(toWindow: new)
            guard window !== new else { return }
            NotificationCenter.default.removeObserver(self)
            watches = []
            Self.all.remove(self)
            // Not `window`, which may be on its way out, and then must not be referred to again.
            // This is nil by then.
            guard let window = settled else { return }
            settled = nil
            leaveTitleBar(of: window)
            Task { [weak window] in
                // Unless another page has come in the place of this one.
                guard let window, !Self.all.allObjects.contains(where: { $0.window === window }) else { return }
                window.isMovable = true
                window.toolbar?.isVisible = true
                for button in Self.buttons(of: window) { button.isHidden = false }
            }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            settled = window
            Self.all.add(self)
            let center = NotificationCenter.default
            center.addObserver(self, selector: #selector(enters), name: NSWindow.willEnterFullScreenNotification, object: window)
            center.addObserver(self, selector: #selector(entered), name: NSWindow.didEnterFullScreenNotification, object: window)
            center.addObserver(self, selector: #selector(leaves), name: NSWindow.willExitFullScreenNotification, object: window)
            center.addObserver(self, selector: #selector(left), name: NSWindow.didExitFullScreenNotification, object: window)
            watches = Self.buttons(of: window).map { button in
                button.observe(\.isHidden) { [weak self] _, _ in
                    MainActor.assumeIsolated { self?.settleSoon() }
                }
            }
            // Not while the views are being put in place.
            if window.styleMask.contains(.fullScreen) {
                Task { [weak self] in
                    self?.enters()
                    self?.entered()
                }
            } else {
                settleSoon()
            }
        }

        private func settleSoon() { Task { [weak self] in self?.settle() } }

        /// A window that can be moved takes the clicks at its top for that.
        private func settle() {
            guard let settled else { return }
            settled.isMovable = isShown
            // Empty, it would still take the clicks, and in full screen be a white strip.
            if settled.toolbar?.isVisible == true { settled.toolbar?.isVisible = false }
            // They are on the glass instead, and in full screen come with the menu bar.
            for button in Self.buttons(of: settled) where button.isHidden == isFullScreen { button.isHidden = !isFullScreen }
        }

        /// The window's own. Once they are hidden it gives out the ones on the glass when it is
        /// asked for them, so they are kept from the first time.
        private static func buttons(of window: NSWindow) -> [NSButton] {
            if let kept = own.object(forKey: window) { return kept as? [NSButton] ?? [] }
            let found = [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].compactMap { window.standardWindowButton($0) }
                .filter { button in window.contentView.map { !button.isDescendant(of: $0) } ?? true }
            own.setObject(found as NSArray, forKey: window)
            return found
        }

        func offer(back: AnyView, actions: AnyView) {
            self.back.rootView = back
            self.actions.rootView = actions
        }

        @objc private func entered() {
            guard let settled, accessories.isEmpty else { return }
            settled.titleVisibility = .visible
            [back, actions].forEach { $0.setFrameSize($0.fittingSize) }
            let beside = BesideButtons(back, last: Self.buttons(of: settled).last)
            accessories = [(beside, NSLayoutConstraint.Attribute.leading), (actions, .trailing)].map { view, side in
                let accessory = NSTitlebarAccessoryViewController()
                accessory.view = view
                accessory.layoutAttribute = side
                settled.addTitlebarAccessoryViewController(accessory)
                return accessory
            }
        }

        @objc private func leaves() { if let settled { leaveTitleBar(of: settled) } }

        private func leaveTitleBar(of window: NSWindow) {
            guard !accessories.isEmpty else { return }
            accessories.forEach { $0.removeFromParent() }
            accessories = []
            window.titleVisibility = .hidden
        }

        @objc private func enters() { change(toFullScreen: true) }
        @objc private func left() { change(toFullScreen: false) }

        private func change(toFullScreen now: Bool) {
            isFullScreen = now
            fullScreen(now)
            settleSoon()
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            let options: NSTrackingArea.Options = [.mouseEnteredAndExited, .activeAlways]
            func area(_ height: CGFloat) -> NSTrackingArea {
                NSTrackingArea(rect: CGRect(x: 0, y: 0, width: bounds.width, height: height), options: options, owner: self)
            }
            let new = (edge: area(Self.edge), near: area(reach))
            addTrackingArea(new.near)
            addTrackingArea(new.edge)
            areas = new
        }

        override func mouseEntered(with event: NSEvent) { saw(event, inside: true) }
        override func mouseExited(with event: NSEvent) { saw(event, inside: false) }

        private func saw(_ event: NSEvent, inside: Bool) {
            if event.trackingArea === areas?.edge { isAtEdge = inside }
            if event.trackingArea === areas?.near { isNear = inside }
            presence?.pointer(is: isAtEdge ? .atEdge : isNear ? .near : .elsewhere)
        }
    }

    func makeNSView(context: Context) -> Top { Top() }
    func updateNSView(_ nsView: Top, context: Context) {
        nsView.presence = presence
        nsView.fullScreen = fullScreen
        nsView.reach = reach
        nsView.offer(back: back, actions: actions)
        nsView.isShown = isShown
    }
}

/// Keeps what is first in the title bar clear of the window's buttons: in full screen the
/// system puts it where they are.
private final class BesideButtons: NSView {
    private let content: NSView
    private weak var last: NSView?
    private static let gap: CGFloat = 8

    init(_ content: NSView, last: NSView?) {
        self.content = content
        self.last = last
        super.init(frame: CGRect(x: 0, y: 0, width: 60 + content.frame.width, height: content.frame.height))
        addSubview(content)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        NotificationCenter.default.removeObserver(self)
        guard let superview else { return }
        NotificationCenter.default.addObserver(self, selector: #selector(place), name: NSView.frameDidChangeNotification, object: superview)
        place()
    }

    override func layout() {
        super.layout()
        place()
    }

    @objc private func place() {
        guard let last, last.window != nil, last.window === window else { return }
        let start = max(0, convert(last.bounds, from: last).maxX + Self.gap)
        content.setFrameOrigin(CGPoint(x: min(start, 60), y: (bounds.height - content.frame.height) / 2))
    }
}

/// The system's buttons for a window, to put where they are wanted.
private struct WindowButtons: NSViewRepresentable {
    final class Group: NSView {
        private static let step: CGFloat = 21
        private var isInside = false

        init() {
            super.init(frame: .zero)
            let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
            for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
                guard let button = NSWindow.standardWindowButton(kind, for: style) else { continue }
                button.setFrameOrigin(CGPoint(x: CGFloat(subviews.count) * Self.step, y: 0))
                addSubview(button)
            }
            setFrameSize(intrinsicContentSize)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not used") }

        override var intrinsicContentSize: NSSize {
            CGSize(width: subviews.last?.frame.maxX ?? 0, height: subviews.first?.frame.height ?? 0)
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self)
            guard let window else { return }
            for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification, NSWindow.didBecomeMainNotification, NSWindow.didResignMainNotification] {
                center.addObserver(self, selector: #selector(redraw), name: name, object: window)
            }
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
        }

        override func mouseEntered(with event: NSEvent) { isInside = true; redraw() }
        override func mouseExited(with event: NSEvent) { isInside = false; redraw() }

        /// The buttons ask this of what they are in, to show their signs all together.
        @objc(_mouseInGroup:) private func isMouseInGroup(_ button: NSButton) -> Bool { isInside }

        @objc private func redraw() { for button in subviews { button.needsDisplay = true } }
    }

    func makeNSView(context: Context) -> Group { Group() }
    func updateNSView(_ nsView: Group, context: Context) {}
}
