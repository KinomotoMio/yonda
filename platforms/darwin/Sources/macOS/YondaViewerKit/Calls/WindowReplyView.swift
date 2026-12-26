import SwiftUI
import YondaCore
import YondaSupport

extension View {
    /// Present from the window itself. During a network interruption the toolbar button can
    /// disappear, but the person still has the frozen frame and what they wrote about it.
    func windowReply(_ frame: Binding<FrozenWindow?>, calls: Calls?, words: String? = nil, sent: (() async -> Void)? = nil) -> some View {
        sheet(item: frame) { frozen in
            if let calls {
                WindowReplyView(calls: calls, frame: frozen, words: words ?? calls.drafts[frozen.asked.place] ?? "", sent: sent)
            }
        }
    }
}

/// A sheet over the chosen window or the call. The live VideoView is never the target
/// of a gesture in this sheet. Only the Send button can give the picture to the agent.
struct WindowReplyView: View {
    let calls: Calls
    let frame: FrozenWindow
    @State var words: String
    var sent: (() async -> Void)?
    @State private var mark: PictureMark?
    @State private var sending = false
    @State private var problem: String?
    @Environment(\.dismiss) private var dismiss

    private var asked: Asked { frame.asked }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(verbatim: "\(asked.caller ?? asked.agent) · #\(asked.call.number)")
                    .fontWeight(.medium)
                Spacer()
                Text(verbatim: frame.title).truncationMode(.middle)
            }
            .lineLimit(1)
            .foregroundStyle(.secondary)
            Text(verbatim: asked.call.question)
                .font(.title2.weight(.semibold))
                .lineLimit(3)
                .help(Text(verbatim: asked.call.question))
            canvas
            HStack {
                Label("Click to point or drag to outline an area.", systemImage: "scope")
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Clear Mark") { mark = nil }
                    .disabled(mark == nil)
            }
            .font(.callout)
            TextField("Add a note", text: $words, axis: .vertical)
                .lineLimit(1...3)
                .textFieldStyle(.roundedBorder)
                .controlSize(.large)
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle").foregroundStyle(.secondary)
            } else if calls.all.first(where: { $0.id == asked.id })?.isOutOfReach == true {
                Text("The other Mac cannot be reached right now.").foregroundStyle(.secondary)
            } else if !calls.canAnswer(frame) {
                Text("This question is no longer available. The picture was not sent.").foregroundStyle(.secondary)
            }
            HStack {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                if sending { ProgressView().controlSize(.small) }
                if asked.call.wants == .hands {
                    Button("Cannot Do It, Send Picture") { send(.cannot(words)) }
                        .disabled(!calls.canAnswer(frame))
                }
                if !asked.call.options.isEmpty {
                    Menu("Send with Choice") {
                        ForEach(asked.call.options, id: \.self) { choice in
                            Button { send(.chose(choice, words)) } label: { Text(verbatim: choice) }
                        }
                    }
                    .disabled(!calls.canAnswer(frame))
                }
                Button { send(frame.saying(words: words, mark: mark)) } label: {
                    Label(action, systemImage: "arrow.up")
                        .padding(.horizontal, 6)
                }
                .buttonStyle(.glassProminent)
                .tint(.callFill)
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(!calls.canAnswer(frame))
            }
            .controlSize(.large)
        }
        .disabled(sending)
        .interactiveDismissDisabled(sending)
        .padding(20)
        .frame(width: min(screen.width - 70, max(540, canvasSize.width + 40)))
    }

    private var action: LocalizedStringKey {
        if asked.call.wants == .hands { return "Done and Send Picture" }
        return mark != nil && words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "Right here" : "Send Picture"
    }

    private var screen: CGSize { NSScreen.main?.visibleFrame.size ?? CGSize(width: 1100, height: 780) }
    // A sheet asks for the view's ideal size. A resizable image with only a maximum
    // height can collapse to a single row, leaving nowhere to point.
    private var canvasSize: CGSize {
        let maxWidth = max(1, min(1080, screen.width - 110))
        let maxHeight = max(180, min(680, screen.height - 360))
        let scale = min(1, maxWidth / frame.size.width, maxHeight / frame.size.height)
        return CGSize(width: frame.size.width * scale, height: frame.size.height * scale)
    }

    private var canvas: some View {
        Image(decorative: frame.image, scale: 1)
            .resizable()
            .frame(width: canvasSize.width, height: canvasSize.height)
            .overlay {
                WindowMarker(still: frame, mark: $mark)
                    .accessibilityElement()
                    .accessibilityLabel("Window picture")
                    .accessibilityHint("Click to point or drag to outline an area.")
            }
            .clipped()
            .frame(maxWidth: .infinity)
            .background(.black.opacity(0.06), in: .rect(cornerRadius: 10))
    }

    private func send(_ saying: Saying) {
        guard !sending, calls.canAnswer(frame) else { return }
        sending = true
        problem = nil
        Task {
            defer { sending = false }
            do {
                try await calls.send(frame, mark: mark, saying: saying)
                dismiss()
                await sent?()
            } catch { problem = message(of: error) }
        }
    }
}

/// Like the catcher over a page, this receives the first click even in an inactive window.
struct WindowMarker: NSViewRepresentable {
    let still: FrozenWindow
    @Binding var mark: PictureMark?

    func makeNSView(context: Context) -> Marker { Marker() }
    func updateNSView(_ view: Marker, context: Context) {
        view.content = self
        view.enabled = context.environment.isEnabled
        view.needsDisplay = true
    }

    final class Marker: NSView {
        var content: WindowMarker?
        var enabled = true
        private var start: CGPoint?
        override var isFlipped: Bool { true }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func resetCursorRects() { addCursorRect(bounds, cursor: .crosshair) }

        override func mouseDown(with event: NSEvent) {
            guard enabled else { return }
            start = convert(event.locationInWindow, from: nil)
            mouseDragged(with: event)
        }

        override func mouseDragged(with event: NSEvent) {
            guard enabled, let start, let content else { return }
            let end = convert(event.locationInWindow, from: nil)
            content.mark = content.still.mark(from: start, to: end, in: bounds.size)
        }

        override func mouseUp(with event: NSEvent) {
            mouseDragged(with: event)
            start = nil
        }

        override func draw(_ dirtyRect: NSRect) {
            guard let content, let mark = content.mark, let context = NSGraphicsContext.current?.cgContext else { return }
            let size = content.still.size
            context.scaleBy(x: bounds.width / size.width, y: bounds.height / size.height)
            content.still.draw(mark, in: context)
        }
    }
}
