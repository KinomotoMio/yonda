import AppKit
import SwiftUI

/// What is Yonda's own in the way it looks. The rest is the system's.
///
/// There is one colour, and it means that something needs the person: a call that waits,
/// what they point at, their answer about to go. Everything else is the system's greys, so
/// that a glance is enough to know whether there is anything to do.
extension NSColor {
    static let call = NSColor(name: "Yonda.call") { appearance in
        appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            ? NSColor(srgbRed: 1, green: 0.47, blue: 0.3, alpha: 1) : NSColor(srgbRed: 0.85, green: 0.25, blue: 0.06, alpha: 1)
    }
    /// The same behind white, light or dark.
    static let callFill = NSColor(srgbRed: 0.85, green: 0.25, blue: 0.06, alpha: 1)
}

extension Color {
    static let call = Color(nsColor: .call)
    static let callFill = Color(nsColor: .callFill)
}

/// Yonda's mark: somebody with a hand up, which is also its letter. The head lights up when
/// somebody calls.
struct Mark: Shape {
    /// Width by height of the drawing it is taken from, which is the app's icon.
    static let proportion: CGFloat = drawn.width / drawn.height
    private static let drawn = CGRect(x: 202, y: 142, width: 634, height: 748)

    func path(in rect: CGRect) -> Path {
        Self.arm.union(Self.raised).applying(Self.fitting(rect))
    }

    fileprivate static let arm = stroke { path in
        path.move(to: CGPoint(x: 286, y: 388))
        path.addCurve(to: CGPoint(x: 560, y: 600), control1: CGPoint(x: 300, y: 520), control2: CGPoint(x: 400, y: 606))
    }
    fileprivate static let raised = stroke { path in
        path.move(to: CGPoint(x: 752, y: 226))
        path.addCurve(to: CGPoint(x: 500, y: 806), control1: CGPoint(x: 742, y: 470), control2: CGPoint(x: 566, y: 560))
    }

    private static func stroke(_ draw: (inout Path) -> Void) -> Path {
        var path = Path()
        draw(&path)
        return path.strokedPath(StrokeStyle(lineWidth: 168, lineCap: .round, lineJoin: .round))
    }

    static func light(in rect: CGRect) -> CGRect {
        CGRect(x: 404, y: 220, width: 184, height: 184).applying(fitting(rect))
    }

    fileprivate static func fitting(_ rect: CGRect) -> CGAffineTransform {
        let scale = min(rect.width / drawn.width, rect.height / drawn.height)
        return CGAffineTransform(translationX: rect.midX - drawn.midX * scale, y: rect.midY - drawn.midY * scale).scaledBy(x: scale, y: scale)
    }

    /// For the menu bar, which gives it its colour.
    @MainActor static let template: NSImage = {
        let size = NSSize(width: 15, height: 17)
        let image = NSImage(size: size, flipped: true) { rect in
            NSColor.black.setFill()
            NSBezierPath(cgPath: Mark().path(in: rect).cgPath).fill()
            NSBezierPath(ovalIn: light(in: rect)).fill()
            return true
        }
        image.isTemplate = true
        return image
    }()
}

/// The mark at the size of a heading's picture.
struct MarkView: View {
    var isCalling = false

    var body: some View {
        // Two strokes that show through each other where they cross, as in the icon.
        Color.clear
            .overlay {
                GeometryReader { area in
                    let whole = CGRect(origin: .zero, size: area.size)
                    let light = Mark.light(in: whole)
                    Mark.raised.applying(Mark.fitting(whole)).fill(.primary.opacity(0.7))
                    Mark.arm.applying(Mark.fitting(whole)).fill(.primary.opacity(0.78))
                    Circle()
                        .fill(isCalling ? AnyShapeStyle(Color.call) : AnyShapeStyle(.primary))
                        .frame(width: light.width, height: light.height)
                        .position(x: light.midX, y: light.midY)
                        .animation(.smooth(duration: 0.4), value: isCalling)
                }
            }
            .aspectRatio(Mark.proportion, contentMode: .fit)
            .accessibilityHidden(true)
    }
}

/// What the window shows, on glass of its own at the top: behind it may be anything, dark on
/// one side and light on the other.
struct WindowTitle: View {
    let title: String
    var subtitle = ""
    var most: CGFloat = 420

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: title).font(.headline)
            if !subtitle.isEmpty { Text(verbatim: subtitle).font(.subheadline).opacity(0.65) }
        }
        .lineLimit(1)
        .frame(maxWidth: most)
        .fixedSize()
        .padding(.horizontal, 8)
        .accessibilityElement(children: .combine)
    }
}

/// Makes the window dark or light for what is shown in it, or leaves that to the system.
/// (`preferredColorScheme` does not: once it has been dark, taking the preference back
/// makes the window light again and leaves what is in it white on that.)
struct WindowAppearance: NSViewRepresentable {
    let isDark: Bool?

    final class Setter: NSView {
        var isDark: Bool? {
            didSet { if isDark != oldValue { apply() } }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            apply()
        }

        private func apply() {
            window?.appearance = isDark.flatMap { NSAppearance(named: $0 ? .darkAqua : .aqua) }
        }
    }

    func makeNSView(context: Context) -> Setter { Setter() }
    func updateNSView(_ nsView: Setter, context: Context) { nsView.isDark = isDark }
}

extension View {
    /// Has only what the window shows behind its toolbar, in full screen as in a window.
    func nothingBehindToolbar() -> some View { modifier(NothingBehindToolbar()) }

    /// Makes such a window of frosted glass, which takes on what is behind it, unless the
    /// person would rather have it plain. In full screen black is behind it, and would leave
    /// dark text on a dark grey: there it is always plain.
    func frostedWindow() -> some View { modifier(FrostedWindow()) }

    /// For what scrolls in such a window. In full screen the system draws an edge across
    /// anything that scrolls on under the toolbar, whatever it is told of edges. There it
    /// ends below the toolbar instead, and fades out towards it.
    func scrollsBelowToolbar() -> some View { modifier(ScrollsBelowToolbar()) }
}

extension EnvironmentValues {
    /// Whether the window is in full screen, said by `nothingBehindToolbar`.
    @Entry fileprivate(set) var isFullScreen = false
}

/// In full screen the system moves the toolbar to a window of its own, over this one. With
/// its background hidden it was seen to be an opaque white strip there. Left to the system
/// it is clear, as long as something that scrolls lies under it, seen or not.
private struct NothingBehindToolbar: ViewModifier {
    @State private var isFullScreen = false

    func body(content: Content) -> some View {
        content
            .environment(\.isFullScreen, isFullScreen)
            .background {
                if isFullScreen {
                    ScrollView { Color.clear.frame(height: 1) }
                        .scrollDisabled(true)
                        .opacity(0)
                        .accessibilityHidden(true)
                }
            }
            .background { FullScreenWatch { isFullScreen = $0 } }
            .toolbarBackgroundVisibility(isFullScreen ? .automatic : .hidden, for: .windowToolbar)
    }
}

struct FrostedWindow: ViewModifier {
    static let key = "translucentBackground"
    @AppStorage(key) private var isTranslucent = true
    @Environment(\.isFullScreen) private var isFullScreen
    /// What the glass looks like with nothing behind it.
    private static let plain = NSColor(name: "Yonda.window") { appearance in
        let white = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? 0.15 : 0.91
        return NSColor(srgbRed: white, green: white, blue: white, alpha: 1)
    }

    func body(content: Content) -> some View {
        content.containerBackground(
            isTranslucent && !isFullScreen ? AnyShapeStyle(.regularMaterial) : AnyShapeStyle(Color(nsColor: Self.plain)), for: .window)
    }
}

private struct ScrollsBelowToolbar: ViewModifier {
    @Environment(\.isFullScreen) private var isFullScreen
    @State private var isScrolled = false

    func body(content: Content) -> some View {
        if isFullScreen {
            content
                .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.y + $0.contentInsets.top > 1 } action: { isScrolled = $1 }
                .mask {
                    VStack(spacing: 0) {
                        LinearGradient(colors: [.black.opacity(isScrolled ? 0 : 1), .black], startPoint: .top, endPoint: .bottom)
                            .frame(height: 18)
                        Color.black
                    }
                    .ignoresSafeArea(edges: [.horizontal, .bottom])
                    .animation(.smooth(duration: 0.2), value: isScrolled)
                }
                // Apart from the toolbar by as little as makes it end there.
                .padding(.top, 1)
        } else {
            content
        }
    }
}

private struct FullScreenWatch: NSViewRepresentable {
    let changed: @MainActor (Bool) -> Void

    final class Watch: NSView {
        var changed: @MainActor (Bool) -> Void = { _ in }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self)
            guard let window else { return }
            center.addObserver(self, selector: #selector(enters), name: NSWindow.willEnterFullScreenNotification, object: window)
            center.addObserver(self, selector: #selector(left), name: NSWindow.didExitFullScreenNotification, object: window)
            // Not while the views are being put in place.
            if window.styleMask.contains(.fullScreen) { Task { [weak self] in self?.changed(true) } }
        }

        @objc private func enters() { changed(true) }
        @objc private func left() { changed(false) }
    }

    func makeNSView(context: Context) -> Watch { Watch() }
    func updateNSView(_ nsView: Watch, context: Context) { nsView.changed = changed }
}
