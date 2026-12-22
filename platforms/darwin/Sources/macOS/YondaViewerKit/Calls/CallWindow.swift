import AppKit
import SwiftUI
import YondaCore
import YondaSupport

/// A window for each page the person was called to: the page, running, and under it the
/// question and their answer. When the agent asks again about the same page, the question
/// changes in the window that is already open.
public struct CallWindow: Scene {
    static let id = "call"
    private let calls: Calls

    public init(calls: Calls) {
        self.calls = calls
    }

    public var body: some Scene {
        WindowGroup("Call", id: Self.id, for: CallPlace.self) { $place in
            if let place { CallView(place: place, calls: calls) }
        }
        .defaultSize(width: 1100, height: 780)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }
}

struct CallView: View {
    let place: CallPlace
    let calls: Calls
    @State private var page = LivePage()
    @State private var standing = Standing.same
    /// The call the page was last loaded for.
    @State private var shown: UInt32?
    /// Where it was then. After a reconnection the page may be at another port here.
    @State private var opened: URL?
    /// The page keeps clear of this much at the bottom, and shows through the glass there.
    @State private var replyHeight: CGFloat = 0
    @Environment(\.controlActiveState) private var activity
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var systemScheme

    private var asked: Asked? { calls.current(at: place) }

    var body: some View {
        PageArea(page: page, absence: absence, coveredBelow: page.scrolls || page.isBusyBelow ? replyHeight : 0)
            .overlay(alignment: .bottom) {
                if let asked {
                    Reply(calls: calls, page: page, asked: asked, standing: standing)
                        .id(asked.id)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                            // As high as it has been: the page is not to jump whenever it shrinks.
                            replyHeight = max(replyHeight, height)
                            page.floating = replyHeight
                        }
                        // The page is as light or dark as it is, and glass has to go with that.
                        .environment(\.colorScheme, scheme(page.isDarkBelow))
                        .transition(.blurReplace)
                }
            }
            .preferredColorScheme(page.isDarkAbove.map(scheme))
        .animation(.smooth(duration: 0.25), value: asked?.id)
        .frame(minWidth: 560, minHeight: 420)
        .navigationTitle(title)
        .navigationSubtitle(subtitle)
        .toolbar(removing: .title)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .toolbar {
            ToolbarItem(placement: .navigation) { WindowTitle(title: title, subtitle: subtitle) }
            ToolbarSpacer(.flexible)
            ToolbarItemGroup { PageButtons(page: page, address: asked?.address) }
            ToolbarSpacer(.fixed)
            ToolbarItem {
                Button("Set Aside") { setAside() }
                    .disabled(asked?.state != .waiting)
                    .help("Tell the agent you have no answer. To answer later, close the window.")
            }
        }
        .task(id: asked?.id) { await follow() }
        .onChange(of: activity, initial: true) { _, activity in attend(activity == .key) }
        .onDisappear { attend(false) }
    }

    private func scheme(_ isDark: Bool?) -> ColorScheme {
        isDark.map { $0 ? .dark : .light } ?? systemScheme
    }

    private var title: String { asked?.project ?? "localhost:\(place.port)" }

    /// The part of the site, and whose it is when that is not plain.
    private var subtitle: String {
        let path = asked.flatMap { $0.call.page.path == "/" ? nil : $0.call.page.path }
        guard let path, let host = place.host else { return path ?? place.host ?? "" }
        return String(localized: "\(path) on \(host)")
    }

    /// Loads the page for each new call, and again once its server is back.
    private func follow() async {
        while !Task.isCancelled, let asked {
            let now = await calls.standing(of: asked)
            guard !Task.isCancelled else { return }
            let isBack = standing != .same && now == .same
            if standing != now { standing = now }
            if now == .same, let address = asked.address, shown != asked.call.number || isBack || opened != address {
                (shown, opened) = (asked.call.number, address)
                page.open(address)
            }
            if now == .same { await page.measure() }
            try? await Task.sleep(for: .seconds(asked.there == nil ? 2 : 0.5))
        }
    }

    private func setAside() {
        guard let asked else { return }
        let answer = Answer(
            at: UInt64(Date().timeIntervalSince1970), verdict: .setAside, words: nil, seen: nil, pointed: nil, picture: nil)
        Task {
            try? await calls.answer(asked, with: answer, picture: nil)
            dismiss()
        }
    }

    private func attend(_ here: Bool) {
        if here { calls.attended = place } else if calls.attended == place { calls.attended = nil }
    }

    private var absence: PageArea.Absence? {
        let port = place.host.map { String(localized: "\(String(place.port)) of \($0)") } ?? String(place.port)
        switch standing {
        case .same: return nil
        case .gone:
            return .init(
                title: "This Page Has Stopped", symbol: "moon.zzz",
                reason: "Nothing is served on port \(port) any more. It appears here as soon as it is back.")
        case .another(let project):
            return .init(
                title: "Another Project Is Here Now", symbol: "arrow.triangle.swap",
                reason: "Port \(port) now serves \(project ?? String(localized: "something else")). You were called about \(asked?.call.project ?? String(localized: "another page")).")
        }
    }
}

/// The question, and what the person has to say to it: glass that floats over the page, which
/// goes on beneath it.
private struct Reply: View {
    let calls: Calls
    let page: LivePage
    let asked: Asked
    let standing: Standing
    @State private var words = ""
    @State private var problem: String?
    @State private var sending = false
    @FocusState private var writing: Bool
    @Namespace private var glass

    private static let height: CGFloat = 44

    /// The person is with the page: only the question stays, small, until they come back.
    @State private var isSmall = false
    private var mayBeSmall: Bool { asked.state == .waiting && !hasSaidSomething && !page.pointing && problem == nil }

    private var said: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var hasSaidSomething: Bool { !said.isEmpty || page.pointed != nil }

    var body: some View {
        // Near enough to each other, the pieces of glass run together, and part again.
        GlassEffectContainer(spacing: 10) {
            if isSmall && mayBeSmall {
                small
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    question
                    if asked.state == .waiting { answering } else { outcome }
                }
                .frame(maxWidth: 720, alignment: .leading)
            }
        }
        .onHover { if $0 { isSmall = false } }
        .padding(20)
        .disabled(sending)
        .animation(.smooth(duration: 0.35), value: isSmall)
        .animation(.smooth(duration: 0.3), value: asked.state)
        .animation(.smooth(duration: 0.3), value: hasSaidSomething)
        .animation(.smooth(duration: 0.3), value: page.pointed)
        .animation(.smooth(duration: 0.3), value: page.pointing)
        .onChange(of: page.uses) { isSmall = mayBeSmall }
        .onChange(of: page.pointed) { _, pointed in
            if pointed != nil { writing = true }
        }
    }

    private var small: some View {
        Button {
            isSmall = false
            writing = true
        } label: {
            HStack(spacing: 10) {
                Circle().fill(Color.call).frame(width: 8, height: 8)
                Text(asked.call.question)
                    .font(.body.weight(.medium))
                    .lineLimit(1)
                    .frame(maxWidth: 360)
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

    private var question: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let caller = asked.caller {
                Text(caller)
                    .font(.callout)
                    .foregroundStyle(.primary.opacity(0.75))
                    .lineLimit(1)
                    .padding(.bottom, -3)
            }
            Text(asked.call.question)
                .font(.title3.weight(.semibold))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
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
                    .font(.title3)
                    .lineLimit(1...4)
                    .focused($writing)
                    .onSubmit { if hasSaidSomething { send(.said) } }
            }
            .padding(.leading, page.pointed == nil ? 18 : 6)
            .padding(.trailing, 18)
            .padding(.vertical, 6)
            .frame(minHeight: Self.height)
            .contentShape(.rect)
            .onTapGesture { writing = true }
            .glassEffect(.regular, in: .rect(cornerRadius: Self.height / 2))
            .glassEffectID("line", in: glass)

            // Return never approves: only this button does, and only while nothing is said.
            if hasSaidSomething {
                Button("Send", systemImage: "arrow.up") { send(.said) }
                    .labelStyle(.iconOnly)
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: Self.height, height: Self.height)
                    .contentShape(.circle)
                    .buttonStyle(.plain)
                    .glassEffect(.regular.tint(.callFill).interactive(), in: .circle)
                    .glassEffectID("send", in: glass)
            } else {
                Button("Good as It Is", systemImage: "checkmark") { send(.good) }
                    .font(.title3)
                    .padding(.horizontal, 18)
                    .frame(height: Self.height)
                    .contentShape(.capsule)
                    .buttonStyle(.plain)
                    .glassEffect(.regular.interactive(), in: .capsule)
                    .glassEffectID("send", in: glass)
                    .disabled(standing != .same)
            }
        }
    }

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
        return page.pointed == nil ? "Say what you think" : "What about it?"
    }

    /// What became of the call, for a person who stays to see it.
    private var outcome: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: outcomeSymbol)
                .font(.title3)
                .contentTransition(.symbolEffect(.replace))
            VStack(alignment: .leading, spacing: 3) {
                if !said.isEmpty { Text(said).font(.title3).lineLimit(2) }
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
        case .waiting, .answered: "paperplane"
        case .taken: "checkmark.circle.fill"
        case .withdrawn: "arrow.uturn.backward"
        case .replaced: "arrow.clockwise"
        }
    }

    private var outcomeText: LocalizedStringKey {
        switch asked.state {
        case .waiting: ""
        case .answered: "Sent. \(agent) has not read it yet."
        case .taken: "\(agent) has your answer. If it calls about this page again, the question appears here."
        case .withdrawn: "\(agent) took the question back."
        case .replaced: "\(agent) asked again."
        }
    }

    private var agent: String { asked.call.caller?.agent ?? String(localized: "The agent") }

    private func send(_ verdict: Verdict) {
        sending = true
        problem = nil
        Task {
            defer { sending = false }
            let shows = standing == .same
            let answer = Answer(
                at: UInt64(Date().timeIntervalSince1970), verdict: verdict, words: said.isEmpty ? nil : said,
                seen: shows ? await page.seen() : nil, pointed: verdict == .said ? page.pointed : nil, picture: nil)
            do {
                try await calls.answer(asked, with: answer, picture: shows ? await page.picture() : nil)
                page.forget()
            } catch {
                problem = String(localized: "Your answer was not sent: \(message(of: error))")
            }
        }
    }
}
