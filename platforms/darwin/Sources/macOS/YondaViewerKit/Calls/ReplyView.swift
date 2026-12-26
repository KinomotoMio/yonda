import AppKit
import SwiftUI
import YondaCore
import YondaSupport

/// The question, and what the person has to say to it: glass that floats over the page, which
/// goes on beneath it.
struct ReplyView: View {
    let calls: Calls
    let pages: CallPages
    let asked: Asked
    @State private var words: String
    @State private var frozen: FrozenWindow?
    /// The places the person is shown, and what they say to each.
    @State private var walk: Walk
    @State private var problem: String?
    @State private var sending = false
    /// What stands in the field went to the agent from here.
    @State private var hasSent = false
    /// What they chose, to be seen once it is sent.
    @State private var chosen: String?
    @State private var isAboutOpen = false
    @State private var isAboutCut = false
    @FocusState private var writing: Bool
    @Namespace private var glass
    @Environment(\.dismiss) private var dismiss

    private static let height = AnswerParts.height
    static let width: CGFloat = 720

    /// The person is with the page: only the question stays, or what they have begun to say to
    /// it, small and where the page has nothing to use, until they come back.
    @State private var isSmall = false
    private var mayBeSmall: Bool { asked.state == .waiting && !page.pointing && problem == nil }
    private var isAside: Bool { isSmall && mayBeSmall }
    /// Unless the page has made room for it already.
    private var isInTheWay: Bool { page.isBusyBelow && !page.marking.isUnderReply }
    /// That a place is not in the page takes a while to be known, and is said here only.
    private var hasToTell: Bool { standing == .same && (sight == .looking || sight == .missing) }

    init(calls: Calls, pages: CallPages, asked: Asked) {
        (self.calls, self.pages, self.asked) = (calls, pages, asked)
        let begun = calls.begun(for: asked)
        _words = State(initialValue: begun?.words ?? "")
        _walk = State(initialValue: begun?.walk ?? Walk(asked.call))
    }

    private var call: Call { asked.call }
    private var page: LivePage { pages.page }
    private var standing: Standing { pages.standing }
    private var said: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var hasSaidSomething: Bool { !said.isEmpty || page.pointed != nil }

    var body: some View {
        // Near enough to each other, the pieces of glass run together, and part again.
        GlassEffectContainer(spacing: 10) {
            if isAside {
                small
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    question
                    if asked.state == .waiting {
                        if walk.count > 1 || !call.versions.isEmpty || isOutOfSight { ways }
                        choices
                        answering
                    } else {
                        outcome
                    }
                }
                .frame(maxWidth: Self.width, alignment: .leading)
            }
        }
        .onHover { isOver in
            // Where it covers something to use, it is there only for as long as it is wanted.
            if isOver { isSmall = false } else if isInTheWay, !writing, !hasSaidSomething { isSmall = true }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: isAside ? place : .center)
        .disabled(sending)
        .windowReply($frozen, calls: calls, words: words)
        .animation(.smooth(duration: 0.35), value: isSmall)
        .animation(.smooth(duration: 0.35), value: page.room)
        .animation(.smooth(duration: 0.3), value: asked.state)
        .animation(.smooth(duration: 0.3), value: hasSaidSomething)
        .animation(.smooth(duration: 0.3), value: page.pointed)
        .animation(.smooth(duration: 0.3), value: page.pointing)
        .animation(.smooth(duration: 0.3), value: walk)
        .animation(.smooth(duration: 0.3), value: page.marking.sights)
        .animation(.smooth(duration: 0.25), value: isAboutOpen)
        .onChange(of: pages.uses) { isSmall = mayBeSmall }
        .task(id: page.isBusyBelow && !hasToTell) {
            // Seen first, like the bar at the top.
            guard page.isBusyBelow, !hasToTell, (try? await Task.sleep(for: BarPresence.introduction)) != nil else { return }
            if isInTheWay, !writing, !hasSaidSomething { isSmall = mayBeSmall }
        }
        .onChange(of: page.marking.isUnderReply) { _, hasRoom in
            if hasRoom { isSmall = false }
        }
        .onChange(of: sight) { _, sight in
            if sight == .missing { isSmall = false }
        }
        .onChange(of: page.pointed) { _, pointed in
            if pointed != nil { writing = true }
        }
        .onAppear {
            pages.go(to: walk.place, smoothly: false)
            // Asked again while they were writing, they go on writing.
            if calls.adopt(asked), !words.isEmpty { goOnWriting() }
        }
        .onChange(of: walk.step) { pages.go(to: walk.place) }
        // Kept for when the window is closed and opened again.
        .onChange(of: words) { keep() }
        .onChange(of: walk) { keep() }
        .task(id: calls.unsent[asked.id]) {
            guard let unsent = calls.unsent[asked.id] else { return }
            problem = unsent
            if words.isEmpty { words = calls.pageReplies[asked.id] ?? "" }
        }
    }

    /// A field that gets the keyboard has all of its words selected, and the next key would
    /// replace them.
    private func goOnWriting() {
        writing = true
        Task {
            try? await Task.sleep(for: .milliseconds(50))
            guard writing, let editor = page.view.window?.firstResponder as? NSTextView, editor.string == words else { return }
            editor.setSelectedRange(NSRange(location: editor.string.utf16.count, length: 0))
        }
    }

    private var place: Alignment {
        switch page.room {
        case .left: .leading
        case .middle: .center
        case .right: .trailing
        }
    }

    private var small: some View {
        Button {
            isSmall = false
            writing = true
        } label: {
            HStack(spacing: 10) {
                Circle().fill(Color.call).frame(width: 8, height: 8)
                Text(said.isEmpty ? page.pointed.map { $0.text ?? $0.element } ?? call.question : said)
                    .font(.body.weight(.medium))
                    .lineLimit(1)
                    .frame(maxWidth: LivePage.smallReply.width - 90)
                    .fixedSize()
            }
            .padding(.horizontal, 16)
            .frame(height: 36)
            .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .capsule)
        .glassEffectID("question", in: glass)
    }

    // MARK: The question

    private var question: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let caller = asked.caller {
                Text(caller)
                    .font(.callout)
                    .foregroundStyle(.primary.opacity(0.75))
                    .lineLimit(1)
                    .padding(.bottom, -3)
            }
            Text(call.question)
                .font(.title3.weight(.semibold))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            if let about = call.about { background(about) }
            if asked.state == .waiting { trouble }
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .glassEffect(.regular, in: .rect(cornerRadius: 22))
        .glassEffectID("question", in: glass)
    }

    /// Two lines of it, not to hide the page. The rest is a click away.
    private func background(_ about: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if isAboutOpen {
                Fitting(most: 180) {
                    Text(about).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                Text(about)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                    .background {
                        // As high as all of it would be.
                        ViewThatFits(in: .vertical) {
                            Text(about).fixedSize(horizontal: false, vertical: true).onAppear { isAboutCut = false }
                            Color.clear.onAppear { isAboutCut = true }
                        }
                        .hidden()
                    }
            }
            if isAboutCut || isAboutOpen {
                Button(isAboutOpen ? "Less" : "More") { isAboutOpen.toggle() }
                    .buttonStyle(.plain)
                    .fontWeight(.medium)
            }
        }
        .font(.body)
        .foregroundStyle(.primary.opacity(0.75))
    }

    private var sight: Marking.Sight? { walk.place.map(page.marking.sight(of:)) }
    private var isOutOfSight: Bool { sight == .outOfSight }

    /// A place that is not in the page has nothing around it, so what the agent says to it is
    /// here.
    @ViewBuilder private var trouble: some View {
        if standing == .same, let index = walk.place, sight == .missing || sight == .gone {
            VStack(alignment: .leading, spacing: 3) {
                if let note = call.marks[safe: index]?.note { Text(verbatim: note) }
                Label(
                    sight == .gone ? "What this is about is no longer on the page." : "What this is about was not found on the page.",
                    systemImage: "viewfinder")
                    .font(.callout)
                    .foregroundStyle(.primary.opacity(0.75))
            }
            .padding(.top, 2)
        }
    }

    // MARK: Where to look

    /// From place to place, and from version to version.
    private var ways: some View {
        HStack(spacing: 10) {
            if walk.count > 1 { steps }
            if !call.versions.isEmpty { versions }
            if isOutOfSight {
                Button("Back to It", systemImage: "viewfinder") { pages.go(to: walk.place) }
                    .padding(.horizontal, 14)
                    .frame(height: 36)
                    .contentShape(.capsule)
                    .buttonStyle(.plain)
                    .glassEffect(.regular.interactive(), in: .capsule)
                    .glassEffectID("back", in: glass)
                    .help("Scroll to what this is about")
            }
        }
        .font(.body.weight(.medium))
    }

    private var steps: some View {
        HStack(spacing: 2) {
            arrow("Previous Place", "chevron.left", by: -1)
            ForEach(0..<walk.count, id: \.self) { index in
                Button { go(to: index) } label: { number(index) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Place \(index + 1) of \(walk.count)")
                    .accessibilityValue(call.marks[index].note ?? "")
                    .accessibilityAddTraits(index == walk.step ? .isSelected : [])
            }
            arrow("Next Place", "chevron.right", by: 1)
        }
        .padding(.horizontal, 4)
        .frame(height: 36)
        .glassEffect(.regular, in: .capsule)
        .glassEffectID("steps", in: glass)
    }

    /// As it is in the page; with a sign once it is answered.
    private func number(_ index: Int) -> some View {
        let isHere = index == walk.step
        return Group {
            if walk.remarks[index] != nil, !isHere {
                Image(systemName: "checkmark").font(.system(size: 11, weight: .bold))
            } else {
                Text(verbatim: String(index + 1)).font(.system(size: 13, weight: .semibold)).monospacedDigit()
            }
        }
        .foregroundStyle(isHere ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
        .frame(width: 24, height: 24)
        .background(isHere ? AnyShapeStyle(Color.callFill) : AnyShapeStyle(.primary.opacity(0.12)), in: .circle)
        .padding(.horizontal, 3)
        .frame(height: 36)
        .contentShape(.rect)
    }

    private func arrow(_ title: LocalizedStringKey, _ symbol: String, by steps: Int) -> some View {
        Button(title, systemImage: symbol) { go(to: walk.step + steps) }
            .labelStyle(.iconOnly)
            .font(.system(size: 13, weight: .semibold))
            .frame(width: 28, height: 36)
            .contentShape(.rect)
            .buttonStyle(.plain)
            .opacity(walk.canGo(by: steps) ? 1 : 0.3)
            .disabled(!walk.canGo(by: steps))
            .keyboardShortcut(steps < 0 ? "[" : "]", modifiers: .command)
            .help(title)
    }

    private var versions: some View {
        HStack(spacing: 2) {
            ForEach(Array(call.versions.enumerated()), id: \.offset) { index, version in
                let isHere = index == pages.front
                Button { pages.turn(to: index) } label: {
                    Text(verbatim: version.name)
                        .lineLimit(1)
                        .padding(.horizontal, 14)
                        .frame(height: 28)
                        .background(.primary.opacity(isHere ? 0.16 : 0), in: .capsule)
                        .opacity(isHere ? 1 : 0.75)
                        .contentShape(.capsule)
                }
                .buttonStyle(.plain)
                .keyboardShortcut(KeyEquivalent(Character(String(index + 1))))
                .accessibilityAddTraits(isHere ? .isSelected : [])
                .help(Text(verbatim: "\(version.name)  ⌘\(index + 1)"))
            }
        }
        .padding(.horizontal, 4)
        .frame(height: 36)
        .glassEffect(.regular, in: .capsule)
        .glassEffectID("versions", in: glass)
    }

    private func go(to step: Int) {
        // Clicked again, it leads back there.
        guard step != walk.step else { return pages.go(to: walk.place) }
        walk.go(to: step, leaving: words, pointed: page.pointed)
        turned()
    }

    /// The field belongs to another place now.
    private func turned() {
        guard walk.asksEach else { return }
        page.forget()
        words = walk.words
    }

    // MARK: Answering

    /// Beside each other, or below where there is no room for that.
    @ViewBuilder private var choices: some View {
        if call.window != nil || !call.options.isEmpty || call.wants != .answer {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { choices(fill: false) }
                VStack(alignment: .leading, spacing: 10) { choices(fill: true) }
            }
        }
    }

    @ViewBuilder private func choices(fill: Bool) -> some View {
        if let window = call.window {
            ChoiceButton(title: Text("Open \(window)"), icon: Applications.icon(of: window, for: asked), fills: fill, id: "window", glass: glass) {
                Task {
                    do { try await calls.openWindow(of: asked) } catch { problem = message(of: error) }
                }
            }
            WindowReplyButton(calls: calls, asked: asked, frame: $frozen)
        }
        ForEach(Array(call.options.enumerated()), id: \.offset) { index, option in
            ChoiceButton(title: Text(verbatim: option), fills: fill, id: "option \(index)", glass: glass) { send(.chose(option, words)) }
                .keyboardShortcut(KeyEquivalent(Character(String(index + 1))))
        }
        switch call.wants {
        case .hands:
            ChoiceButton(title: Text("Done"), symbol: "checkmark", fills: fill, id: "done", glass: glass) { send(.done(words)) }
            ChoiceButton(title: Text("Cannot Be Done"), fills: fill, id: "cannot", glass: glass) { send(.cannot(words)) }
        case .nothing:
            ChoiceButton(title: Text("Got It"), symbol: "checkmark", fills: fill, id: "noted", glass: glass) { send(.done(words)) }
        case .answer:
            EmptyView()
        }
    }

    private var answering: some View {
        HStack(alignment: .bottom, spacing: 10) {
            Button(page.pointing ? "Stop Pointing" : "Point", systemImage: "scope") {
                if page.pointing { page.stopPointing() } else { page.startPointing() }
            }
            .labelStyle(.iconOnly)
            .font(.system(size: 18))
            .foregroundStyle(page.pointing ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .frame(width: Self.height, height: Self.height)
            .contentShape(.circle)
            .buttonStyle(.plain)
            .glassEffect(.regular.tint(page.pointing ? .callFill : nil).interactive(), in: .circle)
            .glassEffectID("point", in: glass)
            .keyboardShortcut("p", modifiers: [.command, .shift])
            .disabled(standing != .same)
            .help("Point at a part of the page (⇧⌘P)")

            HStack(spacing: 8) {
                pointed
                TextField("Answer", text: $words, prompt: Text(prompt).foregroundStyle(.primary.opacity(0.6)), axis: .vertical)
                    .textFieldStyle(.plain)
                    .labelsHidden()
                    .accessibilityLabel("Answer")
                    .font(.title3)
                    .lineLimit(1...4)
                    .focused($writing)
                    .onSubmit(submit)
            }
            .padding(.leading, page.pointed == nil ? 18 : 6)
            .padding(.trailing, 18)
            .padding(.vertical, 6)
            .frame(minHeight: Self.height)
            .contentShape(.rect)
            .onTapGesture { writing = true }
            .glassEffect(.regular, in: .rect(cornerRadius: Self.height / 2))
            .glassEffectID("line", in: glass)

            // Return never approves: only a button does.
            if walk.isAtEnd {
                if hasSaidSomething || !walk.remarks.isEmpty { SendButton(glass: glass, action: submit) }
            } else if hasSaidSomething {
                if walk.asksEach {
                    SendButton(title: "Next Place", symbol: "arrow.right", glass: glass, action: submit)
                } else {
                    SendButton(glass: glass, action: submit)
                }
            } else if sight == .missing {
                // Nobody can say of what they did not see that it is good.
                if walk.asksEach { approval(Text("Go On"), symbol: "arrow.right") { go(to: walk.step + 1) } }
            } else if isApprovable {
                approval(Text("Good as It Is")) { if walk.asksEach { say(nil) } else { send(.done()) } }
            }
            if let version = call.versions[safe: pages.front]?.name {
                approval(Text("Choose “\(version)”")) { send(.chose(version, words)) }
            }
        }
    }

    private func approval(_ title: Text, symbol: String = "checkmark", action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: symbol)
                title.lineLimit(1).truncationMode(.middle)
            }
            .font(.title3)
            .padding(.horizontal, 18)
            .frame(maxWidth: 260)
            .fixedSize()
            .frame(height: Self.height)
            .contentShape(.capsule)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .capsule)
        .glassEffectID("approval", in: glass)
        .disabled(standing != .same)
    }

    /// Where there is something to pick, or to do, good as it is says nothing.
    private var isApprovable: Bool { call.wants == .answer && call.options.isEmpty && call.versions.isEmpty }

    /// What is pointed at becomes a word in the sentence.
    @ViewBuilder private var pointed: some View {
        if let pointed = page.pointed {
            Button(action: page.forget) {
                HStack(spacing: 5) {
                    Text(pointed.text ?? pointed.element)
                        .lineLimit(1)
                        .frame(maxWidth: 200)
                        .fixedSize()
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .opacity(0.7)
                }
                .font(.title3.weight(.medium))
                .foregroundStyle(.white)
                .padding(.horizontal, 12)
                .frame(height: 32)
                .background(Color.callFill, in: .capsule)
            }
            .buttonStyle(.plain)
            .transition(.scale(0.6, anchor: .leading).combined(with: .opacity))
            .help("Stop pointing at this")
            .accessibilityLabel("Stop pointing at \(pointed.text ?? pointed.element)")
        }
    }

    private var prompt: LocalizedStringKey {
        if page.pointing { return "Click the part you mean" }
        if page.pointed != nil { return "What about it?" }
        if walk.isAtEnd { return "Anything else?" }
        switch call.wants {
        case .hands: return "Or say what is in the way"
        case .nothing: return "Or say something to it"
        case .answer: return call.options.isEmpty ? "Say what you think" : "Or something else"
        }
    }

    // MARK: What became of it

    /// For a person who stays to see it.
    private var outcome: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: outcomeSymbol)
                .font(.title3)
                .contentTransition(.symbolEffect(.replace))
            VStack(alignment: .leading, spacing: 3) {
                if let chosen { Text(verbatim: chosen).font(.title3) }
                if hasSent, !said.isEmpty { Text(said).font(.title3).lineLimit(2) }
                Text(outcomeText).foregroundStyle(.primary.opacity(0.75))
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .glassEffect(.regular, in: .rect(cornerRadius: 22))
        .glassEffectID("line", in: glass)
    }

    private var outcomeSymbol: String {
        switch asked.state {
        case .waiting, .answered: asked.onlyTells ? "checkmark" : "paperplane"
        case .taken: "checkmark.circle.fill"
        case .withdrawn: "arrow.uturn.backward"
        case .replaced: "arrow.clockwise"
        }
    }

    private var outcomeText: LocalizedStringKey {
        switch asked.state {
        case .waiting: ""
        case .answered where asked.onlyTells && hasSent && !said.isEmpty:
            "Sent. If \(asked.agentWithin) has stopped, it reads this once you go on with it."
        case .answered where asked.onlyTells, .taken where asked.onlyTells: "Seen"
        case .answered: "Sent. \(agent) has not read it yet."
        case .taken: "\(agent) has your answer. If it calls about this page again, the question appears here."
        case .withdrawn: "\(agent) took the question back."
        case .replaced: "\(agent) asked again."
        }
    }

    private var agent: String { asked.agent }

    // MARK: Sending

    /// What Return does, and the arrow.
    private func submit() {
        if walk.isAtEnd {
            guard hasSaidSomething || !walk.remarks.isEmpty else { return }
            send(walk.answer(said, missing: missing))
        } else if hasSaidSomething {
            if walk.asksEach { say(words) } else { send(.said(words)) }
        }
    }

    /// To the place the person is at. Nil for good as it is.
    private func say(_ words: String?) {
        walk.say(words, pointed: page.pointed)
        turned()
    }

    private var missing: Set<Int> { pages.missing(of: call.marks.count) }

    private func keep() { calls.begun[asked.id] = asked.state == .waiting ? .init(asked: asked, words: words, walk: walk) : nil }

    private func send(_ saying: Saying) { send(saying.answer) }

    private func send(_ answer: Answer) {
        sending = true
        hasSent = true
        problem = nil
        Task {
            defer { sending = false }
            let shows = standing == .same
            var answer = answer
            answer.missing = missing.sorted().map { UInt32($0 + 1) }
            answer.seen = shows ? await page.seen() : nil
            answer.pointed = answer.verdict == .said ? page.pointed : nil
            do {
                try await calls.answer(asked, with: answer, picture: shows ? await page.picture() : nil)
                chosen = answer.chosen
                calls.begun[asked.id] = nil
                page.forget()
                guard asked.onlyTells else { return }
                // Long enough to be seen. There is nothing more to do here.
                try? await Task.sleep(for: .seconds(said.isEmpty ? 1 : 3))
                dismiss()
            } catch {
                hasSent = false
                problem = String(localized: "Your answer was not sent: \(message(of: error))")
            }
        }
    }
}
