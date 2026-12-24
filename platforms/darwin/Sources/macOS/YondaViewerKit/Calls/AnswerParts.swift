import SwiftUI

/// What an answer is given with, in the window of a page as in the small one: pieces of glass
/// that belong together.
enum AnswerParts {
    static let height: CGFloat = 44
}

/// As high as what is in it, and no higher than `most`: then it scrolls.
struct Fitting<Content: View>: View {
    let most: CGFloat
    @ViewBuilder let content: Content
    @State private var needed: CGFloat?

    var body: some View {
        ScrollView {
            content.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { needed = $0 }
        }
        .scrollDisabled(needed.map { $0 <= most } ?? true)
        .frame(height: needed.map { min($0, most) })
    }
}

/// Something to say to a call with one click.
struct ChoiceButton: View {
    let title: Text
    var symbol: String?
    var icon: NSImage?
    /// As wide as there is room, for one below the other.
    var fills = false
    let id: String
    let glass: Namespace.ID
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                if let icon { Image(nsImage: icon).resizable().frame(width: 22, height: 22) }
                if let symbol { Image(systemName: symbol) }
                title.multilineTextAlignment(.leading)
            }
            .font(.title3)
            .padding(.horizontal, 18)
            .padding(.vertical, 10)
            .frame(maxWidth: fills ? .infinity : nil, minHeight: AnswerParts.height, alignment: .leading)
            .contentShape(.rect(cornerRadius: AnswerParts.height / 2))
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: .rect(cornerRadius: AnswerParts.height / 2))
        .glassEffectID(id, in: glass)
    }
}

/// Hands on what the person wrote. It is there once there is something to hand on.
struct SendButton: View {
    var title: LocalizedStringKey = "Send"
    var symbol = "arrow.up"
    let glass: Namespace.ID
    let action: () -> Void

    var body: some View {
        Button(title, systemImage: symbol, action: action)
            .labelStyle(.iconOnly)
            .font(.system(size: 18, weight: .semibold))
            .foregroundStyle(.white)
            .frame(width: AnswerParts.height, height: AnswerParts.height)
            .contentShape(.circle)
            .buttonStyle(.plain)
            .glassEffect(.regular.tint(.callFill).interactive(), in: .circle)
            .glassEffectID("send", in: glass)
    }
}
