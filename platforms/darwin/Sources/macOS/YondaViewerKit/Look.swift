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

/// Yonda's mark: a window that speaks. Its light is on when somebody calls.
struct Mark: Shape {
    /// Width by height of the drawing it is taken from, which is the app's icon.
    static let proportion: CGFloat = 672.0 / 624

    func path(in rect: CGRect) -> Path {
        var path = Path(roundedRect: CGRect(x: 0, y: 0, width: 672, height: 500), cornerRadius: 132, style: .continuous)
        var tail = Path()
        tail.move(to: CGPoint(x: 126, y: 440))
        tail.addLine(to: CGPoint(x: 126, y: 593))
        tail.addQuadCurve(to: CGPoint(x: 176, y: 616), control: CGPoint(x: 130, y: 640))
        tail.addLine(to: CGPoint(x: 340, y: 480))
        tail.closeSubpath()
        path = path.union(tail)
        return path.applying(Self.fitting(rect))
    }

    static func light(in rect: CGRect) -> CGRect {
        CGRect(x: 92, y: 90, width: 116, height: 116).applying(fitting(rect))
    }

    private static func fitting(_ rect: CGRect) -> CGAffineTransform {
        let scale = min(rect.width / 672, rect.height / 624)
        return CGAffineTransform(translationX: rect.midX - 336 * scale, y: rect.midY - 312 * scale).scaledBy(x: scale, y: scale)
    }

    /// For the menu bar, which gives it its colour.
    @MainActor static let template: NSImage = {
        let size = NSSize(width: 17, height: 16)
        let image = NSImage(size: size, flipped: true) { rect in
            let light = Path(ellipseIn: light(in: rect).insetBy(dx: -0.4, dy: -0.4))
            NSColor.black.setFill()
            NSBezierPath(cgPath: Mark().path(in: rect).subtracting(light).cgPath).fill()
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
        Mark()
            .fill(.primary)
            .overlay {
                GeometryReader { area in
                    let light = Mark.light(in: CGRect(origin: .zero, size: area.size))
                    Circle()
                        .fill(isCalling ? AnyShapeStyle(Color.call) : AnyShapeStyle(.background))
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
