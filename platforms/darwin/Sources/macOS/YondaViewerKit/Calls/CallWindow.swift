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
    @Environment(\.controlActiveState) private var activity

    private var asked: Asked? { calls.current(at: place) }

    var body: some View {
        VStack(spacing: 0) {
            PageArea(page: page, absence: absence)
            if let asked {
                Divider()
                Reply(calls: calls, page: page, asked: asked, standing: standing)
                    .id(asked.id)
                    .transition(.opacity)
            }
        }
        .animation(.smooth(duration: 0.25), value: asked?.id)
        .frame(minWidth: 560, minHeight: 420)
        .navigationTitle(asked?.project ?? "localhost:\(place.port)")
        .navigationSubtitle(subtitle)
        .toolbar {
            ToolbarItemGroup { PageButtons(page: page, address: asked?.address) }
        }
        .task(id: asked?.id) { await follow() }
        .onChange(of: activity, initial: true) { _, activity in attend(activity == .key) }
        .onDisappear { attend(false) }
    }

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
            try? await Task.sleep(for: .seconds(asked.there == nil ? 2 : 0.5))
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

/// The question, and what the person has to say to it. Under the page, never over it.
private struct Reply: View {
    let calls: Calls
    let page: LivePage
    let asked: Asked
    let standing: Standing
    @State private var words = ""
    @State private var problem: String?
    @State private var sending = false
    @FocusState private var writing: Bool
    @Environment(\.dismiss) private var dismiss

    private var said: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var hasSaidSomething: Bool { !said.isEmpty || page.pointed != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline, spacing: 16) {
                Text(asked.call.question)
                    .font(.title2.weight(.semibold))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if asked.state == .waiting {
                    Button("Set Aside") { send(.setAside) }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help("Tell the agent you have no answer. To answer later, close the window.")
                }
            }
            // Of one height whatever is in it, or the page above would be laid out anew.
            Group {
                if asked.state == .waiting { answering } else { outcome }
            }
            .frame(minHeight: WritingLine<EmptyView>.height)
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, 20)
        .padding(.bottom, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .disabled(sending)
        .animation(.smooth(duration: 0.25), value: asked.state)
        .onChange(of: page.pointed) { _, pointed in
            if pointed != nil { writing = true }
        }
    }

    private var answering: some View {
        WritingLine(isFocused: writing) {
            pointer
            TextField("Answer", text: $words, prompt: Text(prompt), axis: .vertical)
                .textFieldStyle(.plain)
                .labelsHidden()
                .font(.title3)
                .lineLimit(1...4)
                .padding(.vertical, 10)
                .focused($writing)
                .onSubmit { if hasSaidSomething { send(.said) } }
            // Return never approves: only this button does, and only while nothing is said.
            if hasSaidSomething {
                SendButton(title: "Send", isReady: true) { send(.said) }
                    .transition(.blurReplace)
            } else {
                Button("Good as It Is", systemImage: "checkmark") { send(.good) }
                    .buttonStyle(.glass)
                    .controlSize(.large)
                    .fixedSize()
                    .disabled(standing != .same)
                    .transition(.blurReplace)
            }
        }
        .animation(.smooth(duration: 0.2), value: hasSaidSomething)
        .animation(.smooth(duration: 0.2), value: page.pointed)
    }

    private var prompt: LocalizedStringKey {
        if page.pointing { return "Click the part you mean" }
        return page.pointed == nil ? "Say what you think" : "What about it?"
    }

    /// What is pointed at becomes a word in the sentence.
    @ViewBuilder private var pointer: some View {
        if let pointed = page.pointed {
            Button(action: page.forget) {
                HStack(spacing: 5) {
                    Text(pointed.text ?? pointed.element)
                        .lineLimit(1)
                        .frame(maxWidth: 200)
                        .fixedSize()
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .opacity(0.6)
                }
                .font(.title3.weight(.medium))
                .foregroundStyle(Color.call)
                .padding(.horizontal, 12)
                .frame(height: 32)
                .background(Color.call.opacity(0.12), in: .capsule)
            }
            .buttonStyle(.plain)
            .help("Stop pointing at this")
            .accessibilityLabel("Stop pointing at \(pointed.text ?? pointed.element)")
        } else {
            Button(page.pointing ? "Stop Pointing" : "Point", systemImage: "scope") {
                if page.pointing { page.stopPointing() } else { page.startPointing() }
            }
            .labelStyle(.iconOnly)
            .font(.system(size: 17))
            .foregroundStyle(page.pointing ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .frame(width: 32, height: 32)
            .background(page.pointing ? AnyShapeStyle(Color.callFill) : AnyShapeStyle(.clear), in: .circle)
            .contentShape(.circle)
            .buttonStyle(.plain)
            .keyboardShortcut("p", modifiers: [.command, .shift])
            .disabled(standing != .same)
            .help("Point at a part of the page (⇧⌘P)")
        }
    }

    /// What became of the call, for a person who stays to see it.
    private var outcome: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: outcomeSymbol)
                .font(.title3)
                .contentTransition(.symbolEffect(.replace))
            VStack(alignment: .leading, spacing: 3) {
                if !said.isEmpty { Text(said).font(.title3).lineLimit(2) }
                Text(outcomeText).foregroundStyle(.secondary)
            }
        }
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
        case .answered: "Sent. The agent has not read it yet."
        case .taken: "The agent has your answer. If it calls about this page again, the question appears here."
        case .withdrawn: "The agent took the question back."
        case .replaced: "The agent asked again."
        }
    }

    private func send(_ verdict: Verdict) {
        sending = true
        problem = nil
        Task {
            defer { sending = false }
            let shows = verdict != .setAside && standing == .same
            let answer = Answer(
                at: UInt64(Date().timeIntervalSince1970), verdict: verdict, words: said.isEmpty ? nil : said,
                seen: shows ? await page.seen() : nil, pointed: verdict == .said ? page.pointed : nil, picture: nil)
            do {
                try await calls.answer(asked, with: answer, picture: shows ? await page.picture() : nil)
                page.forget()
                if verdict == .setAside { dismiss() }
            } catch {
                problem = String(localized: "Your answer was not sent: \(message(of: error))")
            }
        }
    }
}
