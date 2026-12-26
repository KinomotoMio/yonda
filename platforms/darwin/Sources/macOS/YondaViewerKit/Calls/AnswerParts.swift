import SwiftUI

/// What an answer is given with, in the window of a page as in the small one: pieces of glass
/// that belong together.
enum AnswerParts {
    static let height: CGFloat = 44
}

/// Who called and what they asked. Details such as a page's context or a sending
/// error belong to the same piece of glass.
struct QuestionBubble<Details: View>: View {
    let asked: Asked
    let glass: Namespace.ID
    @ViewBuilder let details: Details

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if asked.caller != nil || asked.call.onPicture != nil {
                HStack(spacing: 5) {
                    if asked.call.onPicture != nil {
                        Image(systemName: "circle").fontWeight(.bold).foregroundStyle(.blue)
                            .accessibilityLabel("Blue mark")
                    }
                    Text(asked.caller ?? asked.agent)
                }
                .font(.callout)
                .foregroundStyle(.primary.opacity(0.75))
                .lineLimit(1)
                .padding(.bottom, -3)
            }
            Text(asked.call.question)
                .font(.title3.weight(.semibold))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            details
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .glassEffect(.regular, in: .rect(cornerRadius: 22))
        .glassEffectID("question", in: glass)
    }
}

/// A place in the page or picture sits beside what the person says about it.
struct AnswerField<Point: View>: View {
    @Binding var words: String
    @FocusState.Binding var writing: Bool
    let prompt: LocalizedStringKey
    let hasPoint: Bool
    let glass: Namespace.ID
    var submit: () -> Void = {}
    @ViewBuilder let point: Point

    var body: some View {
        HStack(spacing: 8) {
            point
            TextField("Answer", text: $words, prompt: Text(prompt).foregroundStyle(.primary.opacity(0.6)), axis: .vertical)
                .textFieldStyle(.plain)
                .labelsHidden()
                .accessibilityLabel("Answer")
                .font(.title3)
                .lineLimit(1...4)
                .focused($writing)
                .onSubmit(submit)
        }
        .padding(.leading, hasPoint ? 6 : 18)
        .padding(.trailing, 18)
        .padding(.vertical, 6)
        .frame(minHeight: AnswerParts.height)
        .contentShape(.rect)
        .onTapGesture { writing = true }
        .glassEffect(.regular, in: .rect(cornerRadius: AnswerParts.height / 2))
        .glassEffectID("line", in: glass)
    }
}

/// One click takes the reference out of the answer, keeping the words.
struct AnswerPoint: View {
    let title: Text
    let forget: () -> Void

    var body: some View {
        Button(action: forget) {
            HStack(spacing: 5) {
                title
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
    }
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
