import SwiftUI
import YondaCore
import YondaSupport

/// The window server gets an ID. The picture and the draft stay in the viewer.
struct WindowPreview {
    let frame: FrozenWindow
    let words: String
    let sent: (() async -> Void)?
}

extension Calls {
    func preview(for question: Asked) -> UUID? {
        previews.first {
            let frame = $0.value.frame
            return frame.asked.id == question.id && frame.asked.call == question.call && canAnswer(frame)
        }?.key
    }
}

/// The shape of a shared picture and the glass bar and reply controls of a page.
/// This window contains no live video or remote input target.
struct WindowReplyView: View {
    let calls: Calls
    let frame: FrozenWindow
    @State private var words: String
    private let sent: (() async -> Void)?
    @State private var mark: PictureMark?
    @State private var sending = false
    @State private var problem: String?
    @State private var below: CGFloat = 0
    @FocusState private var writing: Bool
    @Namespace private var glass
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var systemScheme

    private let top: PictureEdge?
    private let bottom: PictureEdge?

    init(calls: Calls, frame: FrozenWindow, words: String, sent: (() async -> Void)? = nil) {
        self.calls = calls
        self.frame = frame
        _words = State(initialValue: words)
        self.sent = sent
        top = PictureEdge(still: frame.image, atBottom: false)
        bottom = PictureEdge(still: frame.image, atBottom: true)
    }

    private var asked: Asked { frame.asked }
    private var pointingBack: Bool { asked.call.onPicture != nil }
    private var hasWords: Bool { !words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(spacing: 0) {
            canvas
            reply
                .environment(\.colorScheme, bottom.map { $0.isDark ? .dark : .light } ?? systemScheme)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { below = $0 }
        }
        .background { if let bottom { PictureEdgeRow(edge: bottom) } }
        .ignoresSafeArea()
        .frame(minWidth: 460, minHeight: 260)
        .background {
            ShapedWindow(shape: below > 0 ? .init(size: frame.size, below: below, underTitleBar: true) : nil, keepsSize: true)
            WindowAppearance(isDark: bottom?.isDark)
        }
        .frostedWindow()
        .navigationTitle(frame.title)
        .modifier(
            PageBar(
                title: frame.title, subtitle: pointingBack ? String(localized: "Shared picture") : String(localized: "Window picture"),
                isDarkAbove: top?.isDark,
                uses: mark == nil ? 0 : 1, stays: false
            ) { } actions: { })
        .background {
            Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true)
        }
        .disabled(sending)
        .interactiveDismissDisabled(sending)
        .onChange(of: words) {
            if pointingBack { calls.drafts[asked.place] = words }
        }
    }

    private var canvas: some View {
        Image(decorative: frame.image, scale: 1)
            .resizable()
            .overlay {
                WindowMarker(still: frame, mark: $mark)
                    .accessibilityElement()
                    .accessibilityLabel("Window picture")
                    .accessibilityHint("Click to point or drag to outline an area.")
            }
            .clipped()
            .modifier(RemotePicture.Shaped(size: frame.size))
            .frame(maxWidth: frame.size.width, maxHeight: frame.size.height)
            .frame(maxWidth: .infinity, minHeight: min(120, frame.size.height), maxHeight: .infinity)
    }

    private var reply: some View {
        GlassEffectContainer(spacing: 10) {
            VStack(alignment: .leading, spacing: 10) {
                QuestionBubble(asked: asked, glass: glass) {
                    if pointingBack, let about = asked.call.about {
                        Text(about).font(.callout)
                    }
                    status.font(.callout).foregroundStyle(.secondary)
                }
                .lineLimit(3)
                .help(Text(verbatim: asked.call.question))
                actions
                HStack(alignment: .bottom, spacing: 10) {
                    AnswerField(
                        words: $words, writing: $writing, prompt: prompt,
                        hasPoint: mark != nil, glass: glass
                    ) {
                        if mark != nil {
                            AnswerPoint(title: Text("Right here")) { mark = nil }
                                .accessibilityLabel("Clear Mark")
                                .help("Clear Mark")
                        }
                    }
                    if sending {
                        ProgressView().controlSize(.small).frame(width: AnswerParts.height, height: AnswerParts.height)
                    } else if asked.onlyTells {
                        ChoiceButton(title: Text("Got It"), symbol: "checkmark", id: "noted", glass: glass) { send(.done(words)) }
                            .disabled(!calls.canAnswer(frame))
                    } else if asked.call.wants != .hands {
                        SendButton(title: action, glass: glass) { send(frame.saying(words: words, mark: mark)) }
                            .help(action)
                            .keyboardShortcut(.return, modifiers: .command)
                            .disabled(!calls.canAnswer(frame) || (pointingBack && mark == nil && !hasWords))
                    }
                }
            }
            .frame(maxWidth: ReplyView.width, alignment: .leading)
        }
        .padding(20)
        .frame(maxWidth: .infinity)
        .animation(.smooth(duration: 0.25), value: mark != nil)
    }

    @ViewBuilder private var status: some View {
        if let problem {
            Label(problem, systemImage: "exclamationmark.triangle")
        } else if calls.all.first(where: { $0.id == asked.id })?.isOutOfReach == true {
            Text("The other Mac cannot be reached right now.")
        } else if !calls.canAnswer(frame) {
            if pointingBack {
                Text("This question is no longer available.")
            } else {
                Text("This question is no longer available. The picture was not sent.")
            }
        }
    }

    @ViewBuilder private var actions: some View {
        if asked.call.wants == .hands || !asked.call.options.isEmpty {
            HStack(spacing: 10) {
                if asked.call.wants == .hands {
                    // A picture alone must not make an unlabelled arrow mean "done".
                    ChoiceButton(
                        title: pointingBack ? Text("Done") : Text("Done and Send Picture"), symbol: "checkmark", id: "done", glass: glass
                    ) { send(.done(words)) }
                        .keyboardShortcut(.return, modifiers: .command)
                    ChoiceButton(
                        title: pointingBack ? Text("Cannot Be Done") : Text("Cannot Do It, Send Picture"), id: "cannot", glass: glass
                    ) { send(.cannot(words)) }
                }
                if !asked.call.options.isEmpty {
                    Menu("Send with Choice") {
                        ForEach(asked.call.options, id: \.self) { choice in
                            Button { send(.chose(choice, words)) } label: { Text(verbatim: choice) }
                        }
                    }
                    .menuStyle(.button)
                    .buttonStyle(.glass)
                    .controlSize(.large)
                }
            }
            .disabled(!calls.canAnswer(frame))
        }
    }

    private var prompt: LocalizedStringKey {
        if mark != nil { return "Add a note" }
        return pointingBack ? "Reply or point somewhere else" : "Click to point or drag to outline an area."
    }

    private var action: LocalizedStringKey {
        if mark != nil && !hasWords { return "Right here" }
        return pointingBack ? "Send" : "Send Picture"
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
            guard let content, let context = NSGraphicsContext.current?.cgContext else { return }
            let size = content.still.size
            context.scaleBy(x: bounds.width / size.width, y: bounds.height / size.height)
            if let reference = content.still.asked.call.onPicture {
                content.still.draw(reference.mark, in: context, fromAgent: true)
            }
            if let mark = content.mark { content.still.draw(mark, in: context) }
        }
    }
}
