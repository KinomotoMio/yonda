import SwiftUI
import YondaCore

extension View {
    /// Asks the person before something is ended, if this is the window to ask in.
    func asks(for managing: Deeds, in place: ViewerPlace) -> some View { modifier(Asking(managing: managing, place: place)) }

    /// Has a window of the viewer take part in what is said and asked.
    func isWindow(_ place: ViewerPlace, of shown: Shown) -> some View { modifier(InWindow(place: place, shown: shown)) }
}

private struct InWindow: ViewModifier {
    let place: ViewerPlace
    let shown: Shown
    @Environment(\.controlActiveState) private var activity

    func body(content: Content) -> some View {
        content
            .asks(for: shown.session.managing, in: place)
            .background { Color.clear.asks(for: shown.here.managing, in: place) }
            .onAppear { shown.use(place) }
            .onDisappear { shown.gone(place) }
            .onChange(of: activity) { if activity == .key { shown.use(place) } }
    }
}

private struct Asking: ViewModifier {
    let managing: Deeds
    let place: ViewerPlace
    /// What it is about while it goes away.
    @State private var last: Deeds.Question?

    private var question: Deeds.Question? { managing.askedIn == place ? managing.question : nil }

    private var isAsked: Binding<Bool> {
        Binding { question != nil } set: { if !$0, question != nil { managing.answer() } }
    }

    func body(content: Content) -> some View {
        content
            .confirmationDialog(
                Text(verbatim: (question ?? last)?.title(on: managing.name()) ?? ""), isPresented: isAsked, titleVisibility: .visible,
                presenting: question
            ) { question in
                // Not in red, and not what Return does.
                Button(question.yes) { managing.confirm(question) }
                Button("Cancel", role: .cancel) {}.keyboardShortcut(.defaultAction)
            } message: { question in
                Text(verbatim: question.words(on: managing.name()))
            }
            .onChange(of: question) { if let question { last = question } }
    }
}

/// What came of it, for as long as it takes to read, or until the person has done something
/// about it.
struct DeedNote: View {
    let managing: Deeds
    let said: Deeds.Said
    /// Whether a window of the other Mac has one of its own here, which comes forward by itself.
    var isApart: (WindowInfo) -> Bool = { _ in false }
    /// Brings forward the window that any other is shown in.
    var showMain: () -> Void = {}
    @State private var isPointedAt = false

    private struct Reading: Equatable {
        let number: Int
        let isPointedAt: Bool
    }

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "info.circle.fill").foregroundStyle(.secondary)
            Text(verbatim: said.words)
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            if let offer = said.offer {
                Button(title(of: offer)) {
                    managing.take(offer)
                    switch offer {
                    case .force: break
                    case .show(let window), .open(let window): if !isApart(window) { showMain() }
                    }
                }
                    .buttonStyle(.plain)
                    .fontWeight(.semibold)
                    .fixedSize()
                    .padding(.leading, 4)
                Button("Dismiss", systemImage: "xmark", action: managing.dismiss)
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
            }
        }
        .modifier(NoteGlass())
        .onHover { isPointedAt = $0 }
        .task(id: Reading(number: said.number, isPointedAt: isPointedAt)) {
            guard said.offer == nil, !isPointedAt else { return }
            try? await Task.sleep(for: .seconds(6))
            if !Task.isCancelled, managing.said == said { managing.dismiss() }
        }
    }

    private func title(of offer: Deeds.Said.Offer) -> LocalizedStringKey {
        switch offer {
        case .force: "Force Stop"
        case .show: "Show"
        case .open: "Open"
        }
    }
}

/// That the window which is shown is being closed.
struct ActNote: View {
    let act: Deeds.Act

    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(verbatim: act.words)
        }
        .modifier(NoteGlass())
    }
}

private struct NoteGlass: ViewModifier {
    func body(content: Content) -> some View {
        content
            .font(.callout)
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .glassEffect(.regular, in: .rect(cornerRadius: 18))
            .frame(maxWidth: 560)
    }
}

extension Deeds.Act {
    /// While it goes on.
    var words: String {
        switch self {
        case .close: String(localized: "Closing…")
        case .quit: String(localized: "Quitting…")
        }
    }
}
