import SwiftUI
import YondaCore

/// A window or the screen of the other Mac, or the wait for it.
///
/// It fills this window from side to side, and this window takes its shape (`ShapedWindow`),
/// so there is one window to look at and not one inside another. Nothing lies over it: the
/// toolbar has a strip of its own, where the picture's upper edge goes on.
struct RemotePicture: View {
    let session: Session
    let showTextBar: Bool

    private static let textBarHeight: CGFloat = 56

    var body: some View {
        ZStack {
            Surroundings(edge: session.pictureEdge, picture: session.pictureSize)
                .ignoresSafeArea()
            ShapedWindow(shape: shape)
            picture
        }
        .animation(.smooth(duration: 0.2), value: showTextBar)
    }

    private var picture: some View {
        VStack(spacing: 0) {
            Group {
                if let size = session.pictureSize, session.openWindow != nil {
                    VideoArea(view: session.video)
                        .modifier(Shaped(size: size))
                } else {
                    ProgressView("Opening…")
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onGeometryChange(for: CGSize.self) { $0.size } action: { session.pictureArea(is: $0) }
            if showTextBar {
                TextBar(session: session)
                    .frame(height: Self.textBarHeight)
                    .transition(.opacity)
            }
        }
    }

    private var shape: ShapedWindow.Shape? {
        guard let window = session.shownWindowInfo, window.width > 0, window.height > 0 else { return nil }
        let size = CGSize(width: Int(window.width), height: Int(window.height))
        return .init(size: size, below: showTextBar ? Self.textBarHeight : 0)
    }

    /// Whether two shapes are the same but for what rounding to whole pixels does. A picture
    /// is stretched by that much, where it would leave a hairline beside it.
    static func isShaped(_ area: CGSize, as picture: CGSize) -> Bool {
        guard area.width > 0, area.height > 0, picture.width > 0, picture.height > 0 else { return false }
        return abs(area.width * picture.height / (area.height * picture.width) - 1) < 0.01
    }

    /// How large the picture comes out in an area.
    static func fitted(_ picture: CGSize, in area: CGSize) -> CGSize {
        if isShaped(area, as: picture) { return area }
        let scale = min(area.width / picture.width, area.height / picture.height)
        return CGSize(width: picture.width * scale, height: picture.height * scale)
    }

    private struct Shaped: ViewModifier {
        let size: CGSize

        func body(content: Content) -> some View {
            GeometryReader { area in
                let fitted = RemotePicture.fitted(size, in: area.size)
                content
                    .frame(width: fitted.width, height: fitted.height)
                    .position(x: area.size.width / 2, y: area.size.height / 2)
            }
        }
    }
}

/// What is around the picture: its upper edge, going on behind the toolbar, and down beside
/// it where this window cannot have its shape, as when it fills the screen.
private struct Surroundings: View {
    let edge: PageEdge?
    let picture: CGSize?

    var body: some View {
        GeometryReader { whole in
            if let edge, let picture, let first = edge.ends.first, let last = edge.ends.last {
                let safe = whole.safeAreaInsets
                let area = CGSize(width: whole.size.width, height: whole.size.height - safe.top - safe.bottom)
                HStack(spacing: 0) {
                    Color(cgColor: first)
                    EdgeRow(edge: edge)
                        .frame(width: RemotePicture.fitted(picture, in: area).width)
                    Color(cgColor: last)
                }
            }
        }
    }
}

private struct EdgeRow: NSViewRepresentable {
    let edge: PageEdge

    func makeNSView(context: Context) -> PageEdgeView { PageEdgeView() }
    func updateNSView(_ nsView: PageEdgeView, context: Context) { nsView.edge = edge }
}

/// Text written here with this Mac's input method, sent as a whole.
private struct TextBar: View {
    @Bindable var session: Session

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "keyboard")
                .foregroundStyle(.secondary)
            TextField("Text", text: $session.typed, prompt: Text("Write here, then send it all at once"))
                .textFieldStyle(.plain)
                .labelsHidden()
                .onSubmit(session.sendTyped)
            Button("Send", systemImage: "arrow.up.circle.fill", action: session.sendTyped)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .font(.title2)
                .foregroundStyle(session.typed.isEmpty ? AnyShapeStyle(.tertiary) : AnyShapeStyle(.tint))
                .disabled(session.typed.isEmpty)
                .help("Send this text to the window")
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: 40)
        .frame(maxWidth: 520)
        .glassEffect(.regular, in: .capsule)
        .padding(.horizontal, 20)
    }
}

private struct VideoArea: NSViewRepresentable {
    let view: VideoView

    func makeNSView(context: Context) -> VideoView { view }
    func updateNSView(_ nsView: VideoView, context: Context) {}
}
