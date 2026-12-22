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
}

extension Color {
    static let call = Color(nsColor: .call)
    /// The same behind white, light or dark.
    static let callFill = Color(.sRGB, red: 0.85, green: 0.25, blue: 0.06)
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

/// One line the person writes in, with what belongs to it inside: the same shape wherever
/// Yonda asks for something.
struct WritingLine<Content: View>: View {
    let isFocused: Bool
    @ViewBuilder let content: Content

    static var height: CGFloat { 44 }

    var body: some View {
        HStack(spacing: 8) { content }
            .padding(.horizontal, 6)
            .frame(minHeight: Self.height)
            .background(.quaternary.opacity(0.5), in: .rect(cornerRadius: Self.height / 2, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: Self.height / 2, style: .continuous)
                    .strokeBorder(.primary.opacity(isFocused ? 0.28 : 0.1), lineWidth: 1)
            }
            .animation(.smooth(duration: 0.15), value: isFocused)
    }
}

extension View {
    /// All of a note in the sidebar, whose rows are held to one line otherwise. What to do
    /// about a problem comes at the end of it.
    func wrapsInSidebar() -> some View {
        lineLimit(nil).fixedSize(horizontal: false, vertical: true)
    }
}

/// The round button at the end of a line, which sends it.
struct SendButton: View {
    let title: LocalizedStringKey
    var symbol = "arrow.up"
    /// Whether it answers somebody, which is what the colour is for.
    var isAnswer = true
    let isReady: Bool
    let action: () -> Void

    var body: some View {
        Button(title, systemImage: symbol, action: action)
            .labelStyle(.iconOnly)
            .buttonStyle(RoundButton(isAnswer: isAnswer, isReady: isReady))
            .disabled(!isReady)
    }

    private struct RoundButton: ButtonStyle {
        let isAnswer: Bool
        let isReady: Bool

        private var symbolStyle: AnyShapeStyle {
            guard isReady else { return AnyShapeStyle(.tertiary) }
            return isAnswer ? AnyShapeStyle(.white) : AnyShapeStyle(.background)
        }

        private var fill: AnyShapeStyle {
            guard isReady else { return AnyShapeStyle(.quaternary) }
            return isAnswer ? AnyShapeStyle(Color.callFill) : AnyShapeStyle(.primary)
        }

        func makeBody(configuration: Configuration) -> some View {
            configuration.label
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(symbolStyle)
                .frame(width: 32, height: 32)
                .background(fill, in: .circle)
                .opacity(configuration.isPressed ? 0.75 : 1)
                .contentShape(.circle)
                .animation(.smooth(duration: 0.15), value: isReady)
        }
    }
}

/// What the window shows, on glass of its own in the toolbar: behind it may be anything, dark
/// on one side and light on the other.
struct WindowTitle: View {
    let title: String
    var subtitle = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(verbatim: title).font(.headline)
            if !subtitle.isEmpty { Text(verbatim: subtitle).font(.caption).opacity(0.7) }
        }
        .lineLimit(1)
        .frame(maxWidth: 320, alignment: .leading)
        .fixedSize()
        .padding(.horizontal, 10)
        .accessibilityElement(children: .combine)
    }
}
