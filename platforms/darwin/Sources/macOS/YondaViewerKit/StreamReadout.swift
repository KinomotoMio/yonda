import SwiftUI

/// The host reports the stream statistics. Keep them in the toolbar so they
/// cannot obscure the picture or intercept clicks meant for the other Mac.
/// The readout expands on hover and stays open after a click.
///
/// The mark never moves: it is what the pointer is on. The numbers are uncovered from it
/// leftwards as the glass around both grows.
struct StreamReadout: View {
    let stats: StreamStats?
    let size: CGSize?
    /// For how many seconds nothing has come from the host, when that is what is wrong.
    let silent: Int?
    @Binding var pinned: Bool
    @State private var hovering = false
    @State private var leaving: Task<Void, Never>?
    /// Whether the numbers are drawn, which is animated, and whether the toolbar is asked for
    /// the room they need, which cannot be: the toolbar moves in one step. So room is taken
    /// before opening and given back after closing, where nothing is seen of it.
    @State private var open = false
    @State private var roomy = false
    /// How wide the numbers are when all of them show.
    @State private var numbersWidth = CGFloat.zero
    @Environment(\.appearsActive) private var appearsActive

    private static let side: CGFloat = 36

    /// Made into text here, so no number is given a thousands separator.
    private var numbers: String {
        if let silent { return String(localized: "No signal for \(silent) s") }
        guard let stats, let size else { return "" }
        return "\(stats.delayMilliseconds) ms · \(Self.megabits(stats.sentBitsPerSecond)) of \(Self.megabits(stats.bitsPerSecond)) Mbit/s · \(Int(size.width))×\(Int(size.height)) · \(stats.framesPerSecond) fps"
    }

    private var wanted: Bool {
        (pinned || hovering) && !numbers.isEmpty
    }

    /// The picture is well behind what is happening on the other Mac, or not arriving at
    /// all. The mark says so even while it is closed.
    private var troubled: Bool {
        silent != nil || (stats?.delayMilliseconds ?? 0) >= 1000
    }

    var body: some View {
        Button {
            pinned.toggle()
        } label: {
            HStack(spacing: 0) {
                Text(verbatim: numbers)
                    .font(.callout.monospacedDigit())
                    .contentTransition(.numericText())
                    .animation(.snappy, value: numbers)
                    .lineLimit(1)
                    .fixedSize()
                    .padding(.leading, 14)
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { numbersWidth = $0 }
                    // Held by its right end, so growing uncovers it; it is never squeezed.
                    .frame(width: open ? numbersWidth : 0, alignment: .trailing)
                    .clipped()
                    // While it moves, the edge it is uncovered at is soft, not a cut through
                    // a letter.
                    .mask {
                        HStack(spacing: 0) {
                            LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing)
                                .frame(width: open ? 0 : 24)
                            Rectangle()
                        }
                    }
                    .opacity(open ? 1 : 0)
                Image(systemName: troubled ? "exclamationmark.triangle.fill" : "info.circle")
                    .font(.system(size: 15))
                    .foregroundStyle(troubled ? AnyShapeStyle(.yellow) : AnyShapeStyle(.primary))
                    .contentTransition(.symbolEffect(.replace))
                    .animation(.snappy, value: troubled)
                    .frame(width: Self.side, height: Self.side)
            }
            // As the toolbar's own buttons do in a window that is not the one in use.
            .opacity(appearsActive ? 1 : 0.5)
            .contentShape(.capsule)
            .glassEffect(.regular.interactive(), in: .capsule)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Stream Statistics")
        .accessibilityValue(open ? numbers : "")
        .onHover { inside in
            leaving?.cancel()
            if inside {
                hovering = true
            } else {
                // Leaving for a moment should not start it closing.
                leaving = Task {
                    try? await Task.sleep(for: .milliseconds(200))
                    if !Task.isCancelled { hovering = false }
                }
            }
        }
        .help("Delay there and back · what is being sent, of what is allowed · picture size · frames a second. \(pinned ? String(localized: "Click to fold these away.") : String(localized: "Click to keep these shown."))")
        .frame(width: roomy ? numbersWidth + Self.side : Self.side, height: Self.side, alignment: .trailing)
        .onChange(of: wanted, initial: true) { _, wanted in
            if wanted {
                roomy = true
                // In the next turn, so that taking the room is not part of the animation.
                Task { withAnimation(Self.motion) { open = self.wanted } }
            } else {
                withAnimation(Self.motion) {
                    open = false
                } completion: {
                    if !self.wanted { roomy = false }
                }
            }
        }
    }

    private static let motion = Animation.smooth(duration: 0.35)

    private static func megabits(_ bits: Int) -> String {
        String(format: "%.1f", Double(bits) / 1_000_000)
    }
}
