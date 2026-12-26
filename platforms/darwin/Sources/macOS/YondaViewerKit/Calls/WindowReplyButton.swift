import SwiftUI
import YondaSupport

/// In the call the question is known, so choose a window. In the viewer the window
/// is known, so choose a question. Nothing is captured before an explicit action.
struct WindowReplyButton: View {
    let calls: Calls
    var window: RemoteWindow?
    var asked: Asked?
    var words: String?
    var sent: (() async -> Void)?
    @Environment(\.openWindow) private var openWindow
    @State private var working = false
    @State private var sources: [WindowSource] = []
    @State private var problem: String?

    var body: some View {
        Group {
            if let window {
                let questions = calls.questions(for: window)
                if let one = questions.first {
                    if questions.count == 1 {
                        Button("Point in Window", systemImage: "scope") { freeze(one, in: window) }
                            .help("Freeze this window and point out a place to the agent")
                    } else {
                        Menu("Point in Window", systemImage: "scope") {
                            ForEach(questions) { question in
                                Button {
                                    freeze(question, in: window)
                                } label: {
                                    Text(verbatim: "\(question.caller ?? question.project) · #\(question.call.number)  \(question.call.question)")
                                }
                            }
                        }
                        .help("Choose which question to answer with this window")
                    }
                }
            } else if let asked, !asked.onlyTells {
                Button { choose(asked) } label: {
                    Label("Point in Window", systemImage: "scope")
                        .font(.title3)
                        .padding(.horizontal, 16)
                        .frame(minHeight: AnswerParts.height)
                        .contentShape(.capsule)
                }
                .buttonStyle(.plain)
                .glassEffect(.regular.interactive(), in: .capsule)
                .help("Preview a picture of the requested window before sending it")
            }
        }
        .disabled(working)
        .confirmationDialog("Choose a Window", isPresented: .init(get: { !sources.isEmpty }, set: { if !$0 { sources = [] } })) {
            if let asked {
                ForEach(sources) { source in
                    Button { take(source, for: asked) } label: {
                        let alike = sources.filter { $0.title == source.title }
                        if alike.count > 1, let index = alike.firstIndex(where: { $0.id == source.id }) {
                            Text(verbatim: "\(source.title) (\(index + 1)/\(alike.count))")
                        } else {
                            Text(verbatim: source.title)
                        }
                    }
                }
            }
        }
        .alert("Could Not Capture Window", isPresented: .init(get: { problem != nil }, set: { if !$0 { problem = nil } })) {
            Button("OK") { problem = nil }
        } message: {
            if let problem { Text(verbatim: problem) }
        }
    }

    private func choose(_ question: Asked) {
        if resume(question) { return }
        working = true
        Task.immediate {
            defer { working = false }
            do {
                let found = try await calls.sources(for: question)
                if found.isEmpty {
                    problem = question.host == nil
                        ? String(localized: "Open a window of the requested app first.")
                        : String(localized: "Open the requested window in Yonda and wait for its picture.")
                } else if found.count == 1 {
                    try await capture(found[0], for: question)
                } else {
                    sources = found
                }
            } catch { problem = message(of: error) }
        }
    }

    private func freeze(_ question: Asked, in window: RemoteWindow) {
        if resume(question) { return }
        guard let source = calls.source(for: question, in: window) else {
            problem = String(localized: "That window is no longer available.")
            return
        }
        take(source, for: question)
    }

    private func take(_ source: WindowSource, for question: Asked) {
        working = true
        // Read the displayed video buffer before a queued decoder callback can replace it.
        Task.immediate {
            defer { working = false }
            do { try await capture(source, for: question) } catch { problem = message(of: error) }
        }
    }

    /// A second click brings back the person's work, even when it came from another
    /// entry point. Closing that window lets them take a fresh picture.
    private func resume(_ question: Asked) -> Bool {
        guard let id = calls.preview(for: question) else { return false }
        openWindow(id: CallWindow.preview, value: id)
        return true
    }

    private func capture(_ source: WindowSource, for question: Asked) async throws {
        let destination = question.host == nil ? nil : calls.session?.host
        let image = try await source.take()
        let still = FrozenWindow(asked: question, title: source.title, image: image, destination: destination)
        guard calls.canAnswer(still) else {
            problem = String(localized: "This question is no longer available. The picture was not sent.")
            return
        }
        if resume(question) { return }
        calls.previews[still.id] = WindowPreview(frame: still, words: words ?? calls.drafts[question.place] ?? "", sent: sent)
        openWindow(id: CallWindow.preview, value: still.id)
    }
}
