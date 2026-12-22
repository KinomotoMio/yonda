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
        WindowGroup("Call", id: Self.id, for: UInt16.self) { $port in
            if let port { CallView(port: port, calls: calls) }
        }
        .defaultSize(width: 1100, height: 780)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }
}

struct CallView: View {
    let port: UInt16
    let calls: Calls
    @State private var page = LivePage()
    @State private var standing = Standing.same
    /// The call the page was last loaded for.
    @State private var shown: UInt32?
    @Environment(\.controlActiveState) private var activity

    private var progress: CallProgress? { calls.current(at: port) }

    var body: some View {
        VStack(spacing: 0) {
            PageArea(page: page, call: progress?.call, standing: standing)
            Divider()
            if let progress {
                Reply(calls: calls, page: page, progress: progress, standing: standing)
                    .id(progress.call.number)
                    .transition(.opacity)
            }
        }
        .animation(.smooth(duration: 0.25), value: progress?.call.number)
        .frame(minWidth: 560, minHeight: 420)
        .navigationTitle(progress?.call.project ?? "localhost:\(port)")
        .navigationSubtitle(progress.map { $0.call.page.path == "/" ? "" : $0.call.page.path } ?? "")
        .toolbar {
            ToolbarItemGroup {
                Button("Reload", systemImage: "arrow.clockwise", action: page.reload)
                    .keyboardShortcut("r")
                    .help("Load the page again")
                Button("Open in Browser", systemImage: "safari", action: openInBrowser)
                    .help("Open the page in your browser. You can still answer here.")
            }
        }
        .task(id: progress?.call.number) { await follow() }
        .onChange(of: activity, initial: true) { _, activity in attend(activity == .key) }
        .onDisappear { attend(false) }
    }

    /// Loads the page for each new call, and again once its server is back.
    private func follow() async {
        guard let call = progress?.call else { return }
        while !Task.isCancelled {
            let now = await calls.standing(of: call)
            guard !Task.isCancelled else { return }
            let isBack = standing != .same && now == .same
            if standing != now { standing = now }
            if now == .same, shown != call.number || isBack, let address = LivePage.address(of: call.page) {
                shown = call.number
                page.open(address)
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private func attend(_ here: Bool) {
        if here { calls.attended = port } else if calls.attended == port { calls.attended = nil }
    }

    private func openInBrowser() {
        let address = page.view.web.url ?? progress.flatMap { LivePage.address(of: $0.call.page) }
        if let address { NSWorkspace.shared.open(address) }
    }
}

private struct PageArea: View {
    let page: LivePage
    let call: Call?
    let standing: Standing

    var body: some View {
        ZStack {
            WebArea(view: page.view)
                .opacity(standing == .same && page.problem == nil ? 1 : 0)
            switch standing {
            case .gone:
                ContentUnavailableView(
                    "This Page Has Stopped", systemImage: "moon.zzz",
                    description: Text("Nothing is served on port \(port) any more. It appears here as soon as it is back."))
            case .another(let project):
                ContentUnavailableView(
                    "Another Project Is Here Now", systemImage: "arrow.triangle.swap",
                    description: Text("Port \(port) now serves \(project ?? "something else"). You were called about \(call?.project ?? "another page")."))
            case .same:
                if let problem = page.problem {
                    ContentUnavailableView {
                        Label("The Page Did Not Open", systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(problem)
                    } actions: {
                        Button("Try Again", action: page.reload)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// Without the separator a number gets in running text.
    private var port: String { call.map { String($0.page.port) } ?? "" }
}

private struct WebArea: NSViewRepresentable {
    let view: PointableWebView

    func makeNSView(context: Context) -> PointableWebView { view }
    func updateNSView(_ nsView: PointableWebView, context: Context) {}
}

/// The question, and what the person has to say to it. Under the page, never over it.
private struct Reply: View {
    let calls: Calls
    let page: LivePage
    let progress: CallProgress
    let standing: Standing
    @State private var words = ""
    @State private var problem: String?
    @State private var sending = false
    @FocusState private var writing: Bool
    @Environment(\.dismiss) private var dismiss

    private var said: String { words.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var hasSaidSomething: Bool { !said.isEmpty || page.pointed != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .firstTextBaseline, spacing: 16) {
                Text(progress.call.question)
                    .font(.title3.weight(.medium))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if progress.state == .waiting {
                    Button("Set Aside") { send(.setAside) }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help("Tell the agent you have no answer. To answer later, close the window.")
                }
            }
            // Of one height whatever is in it, or the page above would be laid out anew.
            Group {
                if progress.state == .waiting {
                    answering
                } else {
                    Text(outcome).foregroundStyle(.secondary)
                }
            }
            .frame(minHeight: 34)
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .disabled(sending)
        .onChange(of: page.pointed) { _, pointed in
            if pointed != nil { writing = true }
        }
    }

    private var answering: some View {
        HStack(spacing: 8) {
            pointer
            TextField("Answer", text: $words, prompt: Text(page.pointed == nil ? "Say what you think" : "What about it?"), axis: .vertical)
                .textFieldStyle(.roundedBorder)
                .labelsHidden()
                .lineLimit(1...4)
                .focused($writing)
                .onSubmit { if hasSaidSomething { send(.said) } }
            // Return never approves: only this button does, and only while nothing is said.
            Button(hasSaidSomething ? "Send" : "Good as It Is") { send(hasSaidSomething ? .said : .good) }
                .buttonStyle(.glassProminent)
                .fixedSize()
                .disabled(standing != .same && !hasSaidSomething)
        }
        .controlSize(.large)
    }

    @ViewBuilder private var pointer: some View {
        if let pointed = page.pointed {
            Button(action: page.forget) {
                HStack(spacing: 6) {
                    Text(pointed.text ?? pointed.element)
                        .lineLimit(1)
                        .frame(maxWidth: 160)
                        .fixedSize()
                    Image(systemName: "xmark")
                        .imageScale(.small)
                        .foregroundStyle(.secondary)
                }
            }
            .buttonStyle(.glass)
            .help("Stop pointing at this")
            .accessibilityLabel("Stop pointing at \(pointed.text ?? pointed.element)")
        } else {
            Button(page.pointing ? "Cancel" : "Point", systemImage: page.pointing ? "xmark" : "scope") {
                if page.pointing { page.stopPointing() } else { page.startPointing() }
            }
            .buttonStyle(.glass)
            .keyboardShortcut("p", modifiers: [.command, .shift])
            .disabled(standing != .same)
            .help("Click the part of the page you mean")
        }
    }

    /// What became of the call, for a person who stays to see it.
    private var outcome: String {
        switch progress.state {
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
                try await calls.answer(progress.call, with: answer, picture: shows ? await page.picture() : nil)
                page.forget()
                if verdict == .setAside { dismiss() }
            } catch {
                problem = "Your answer was not sent: \(message(of: error))"
            }
        }
    }
}
