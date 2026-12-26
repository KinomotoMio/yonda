import AppKit
import SwiftUI
import YondaCore
import YondaSupport

/// A call without a page: a small window with what the agent needs, and what there is to say to
/// it. It is as large as that takes.
struct AskView: View {
    let place: CallPlace
    let calls: Calls
    @State private var words = ""
    @State private var frozen: FrozenWindow?
    @State private var problem: String?
    @State private var isSending = false
    /// The call as it was last known. The other Mac may be out of reach by now.
    @State private var last: Asked?
    /// What was sent had words in it.
    @State private var hasWritten = false
    @State private var answersHeight: CGFloat = 0
    @FocusState private var isWriting: Bool
    @Environment(\.controlActiveState) private var activity
    @Environment(\.dismiss) private var dismiss
    @Namespace private var glass

    static let width: CGFloat = 460
    private static let height = AnswerParts.height
    private static let titleBar: CGFloat = 32
    private static let (above, between, below): (CGFloat, CGFloat, CGFloat) = (14, 20, 20)

    private var current: Asked? { calls.current(at: place) }
    private var asked: Asked? { current ?? last }
    private var said: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment: .leading, spacing: Self.between) {
            if let asked {
                Fitting(most: questionRoom) { question(asked) }
                Group {
                    if asked.state == .waiting { answering(asked).disabled(isSending || current == nil) } else { outcome(asked) }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { answersHeight = $0 }
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, Self.above)
        .padding(.bottom, Self.below)
        .frame(width: Self.width, alignment: .topLeading)
        .fixedSize(horizontal: false, vertical: true)
        .overlay(alignment: .top) { heading }
        .frostedWindow()
        .navigationTitle(asked?.project ?? "Yonda")
        .windowReply($frozen, calls: calls, words: words, sent: sent)
        .animation(.smooth(duration: 0.25), value: asked?.state)
        .animation(.smooth(duration: 0.25), value: said.isEmpty)
        .animation(.smooth(duration: 0.25), value: problem)
        .background {
            // Escape closes it wherever the keyboard is.
            Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).opacity(0).accessibilityHidden(true)
        }
        .onChange(of: current, initial: true) { _, now in if let now { last = now } }
        .onChange(of: activity, initial: true) { _, activity in attend(activity == .key) }
        .onAppear(perform: appear)
        .onDisappear(perform: close)
        .task(id: asked.flatMap { calls.unsent[$0.id] }) {
            guard let asked, let unsent = calls.unsent[asked.id] else { return }
            problem = unsent
            if words.isEmpty { words = calls.drafts[place] ?? "" }
        }
    }

    /// The answers are always in reach, on whichever screen the window is.
    private var questionRoom: CGFloat {
        let screen = NSScreen.screens.map(\.visibleFrame.height).min() ?? 800
        return max(120, screen - Self.titleBar - Self.above - Self.between - Self.below - answersHeight - 40)
    }

    /// Whose it is, beside the window's own buttons.
    private var heading: some View {
        Text(verbatim: [asked?.project, place.host].compactMap(\.self).joined(separator: " · "))
            .font(.subheadline)
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .padding(.horizontal, 84)
            .frame(maxWidth: .infinity)
            .frame(height: Self.titleBar)
            .offset(y: -Self.titleBar)
            .allowsHitTesting(false)
    }

    private func question(_ asked: Asked) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if let caller = asked.caller {
                HStack(spacing: 8) {
                    if asked.state == .waiting, !asked.onlyTells { Circle().fill(Color.call).frame(width: 8, height: 8) }
                    Text(verbatim: caller).lineLimit(1)
                }
                .font(.callout)
                .foregroundStyle(.secondary)
            }
            Text(verbatim: asked.call.question)
                .font(.title2.weight(.semibold))
                .textSelection(.enabled)
            if let about = asked.call.about {
                Text(verbatim: about)
                    .font(.body)
                    .foregroundStyle(.secondary)
                    .lineSpacing(2)
                    .textSelection(.enabled)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Answering

    private func answering(_ asked: Asked) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            GlassEffectContainer(spacing: 10) {
                VStack(alignment: .leading, spacing: 10) {
                    if let window = asked.call.window {
                        HStack(spacing: 10) {
                            choice(Text("Open \(window)"), icon: Applications.icon(of: window, for: asked), id: "window") { open(asked) }
                            WindowReplyButton(calls: calls, asked: asked, frame: $frozen)
                                .id(asked.id)
                        }
                    }
                    ForEach(Array(asked.call.options.enumerated()), id: \.offset) { index, option in
                        choice(Text(verbatim: option), id: "option \(index)") { send(.chose(option, words)) }
                            .keyboardShortcut(KeyEquivalent(Character(String(index + 1))))
                    }
                    switch asked.call.wants {
                    case .hands:
                        HStack(spacing: 10) {
                            choice(Text("Done"), symbol: "checkmark", id: "done") { send(.done(words)) }
                            choice(Text("Cannot Be Done"), id: "cannot") { send(.cannot(words)) }
                        }
                    case .nothing:
                        choice(Text("Got It"), symbol: "checkmark", id: "noted") { send(.done(words)) }
                    case .answer:
                        EmptyView()
                    }
                    line(asked)
                }
            }
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !asked.onlyTells {
                NotNowMenu(calls: calls, asked: asked) { dismiss() } failed: { problem = $0 }
                    .menuStyle(.button)
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
                    .fixedSize()
            }
        }
    }

    private func choice(
        _ title: Text, symbol: String? = nil, icon: NSImage? = nil, id: String, action: @escaping () -> Void
    ) -> some View {
        ChoiceButton(title: title, symbol: symbol, icon: icon, fills: true, id: id, glass: glass, action: action)
    }

    private func line(_ asked: Asked) -> some View {
        HStack(alignment: .bottom, spacing: 10) {
            TextField("Answer", text: $words, prompt: Text(prompt(asked)).foregroundStyle(.secondary), axis: .vertical)
                .textFieldStyle(.plain)
                .labelsHidden()
                .accessibilityLabel("Answer")
                .font(.title3)
                .lineLimit(1...6)
                .focused($isWriting)
                .onSubmit { if !said.isEmpty { send(.said(words)) } }
                .padding(.horizontal, 18)
                .padding(.vertical, 10)
                .frame(minHeight: Self.height)
                .contentShape(.rect)
                .onTapGesture { isWriting = true }
                .glassEffect(.regular, in: .rect(cornerRadius: Self.height / 2))
                .glassEffectID("line", in: glass)
            if !said.isEmpty {
                SendButton(glass: glass) { send(.said(words)) }
            }
        }
    }

    private func prompt(_ asked: Asked) -> LocalizedStringKey {
        switch asked.call.wants {
        case .hands: "Or say what is in the way"
        case .nothing: "Or say something to it"
        case .answer: asked.call.options.isEmpty ? "Your answer" : "Or something else"
        }
    }

    // MARK: What became of it

    private func outcome(_ asked: Asked) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: asked.state == .withdrawn ? "arrow.uturn.backward" : "checkmark")
            Text(outcomeText(asked)).fixedSize(horizontal: false, vertical: true)
        }
        .font(.title3)
        .frame(maxWidth: .infinity, minHeight: Self.height, alignment: .leading)
        .transition(.blurReplace)
    }

    private func outcomeText(_ asked: Asked) -> LocalizedStringKey {
        switch asked.state {
        case .waiting: ""
        case .answered where asked.onlyTells: hasWritten ? "Sent. If \(asked.agentWithin) has stopped, it reads this once you go on with it." : "Seen"
        case .answered: "Sent to \(asked.agentWithin)"
        case .taken: asked.onlyTells && !hasWritten ? "Seen" : "\(asked.agent) has your answer"
        case .withdrawn: "\(asked.agent) took the question back."
        case .replaced: "\(asked.agent) asked again."
        }
    }

    private func send(_ saying: Saying) {
        guard let asked = current, !isSending else { return }
        isSending = true
        problem = nil
        Task {
            defer { isSending = false }
            hasWritten = saying.words != nil
            do {
                try await calls.answer(asked, with: saying.answer, picture: nil)
                await sent()
            } catch {
                problem = String(localized: "Your answer was not sent: \(message(of: error))")
            }
        }
    }

    private func sent() async {
        words = ""
        // Long enough to be seen. There is nothing more to do here.
        try? await Task.sleep(for: .seconds(asked?.onlyTells == true && hasWritten ? 3 : 1))
        if calls.current(at: place)?.state != .waiting { dismiss() }
    }

    private func open(_ asked: Asked) {
        Task {
            do { try await calls.openWindow(of: asked) } catch { problem = message(of: error) }
        }
    }

    // MARK: The window

    private func appear() {
        words = calls.drafts[place] ?? ""
        // Not where a button may be all that is wanted.
        isWriting = asked.map { $0.call.wants == .answer && $0.call.options.isEmpty } ?? false
    }

    /// Closed is not answered: the call waits on, with what was written. Only what an agent just
    /// wanted to be known is known now.
    private func close() {
        attend(false)
        calls.drafts[place] = said.isEmpty ? nil : words
        if let current, current.onlyTells, current.state == .waiting, said.isEmpty {
            let calls = calls
            Task { try? await calls.answer(current, with: Saying.noted.answer, picture: nil) }
        }
    }

    private func attend(_ isHere: Bool) {
        if isHere { calls.attended = place } else if calls.attended == place { calls.attended = nil }
    }
}

/// Not now, and when instead. Or never, which the agent is told.
struct NotNowMenu: View {
    let calls: Calls
    let asked: Asked?
    /// The person is done with the call for now.
    let left: () -> Void
    var failed: (String) -> Void = { _ in }

    var body: some View {
        Menu("Not Now") {
            Section("Remind Me") {
                Button("In 15 Minutes") { putOff(.soon) }
                Button("In an Hour") { putOff(.hour) }
                Button("In the Morning") { putOff(.morning) }
            }
            Divider()
            Button("Tell the Agent I Will Not Answer") { act { try await calls.answer($0, with: Saying.setAside.answer, picture: nil) } }
        }
        .menuIndicator(.hidden)
        .disabled(asked?.state != .waiting)
        .help("The agent keeps waiting, and you are reminded later")
    }

    private func putOff(_ later: Later) { act { try await calls.putOff($0, for: later.seconds()) } }

    private func act(_ act: @escaping (Asked) async throws -> Void) {
        guard let asked else { return }
        Task {
            do {
                try await act(asked)
                left()
            } catch {
                failed(message(of: error))
            }
        }
    }
}
