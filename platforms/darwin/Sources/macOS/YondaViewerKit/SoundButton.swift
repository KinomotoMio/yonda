import SwiftUI

/// Whether what plays on the other Mac is heard here, over the picture it belongs to. The
/// symbol alone says which: it is on as a rule, and what is always lit says nothing.
struct SoundButton: View {
    let session: Session
    let window: RemoteWindow

    var body: some View {
        Toggle(isOn: Binding { isOn } set: { session.play(sound: $0) }) {
            Label {
                Text("Sound")
            } icon: {
                // As wide either way, or what is beside it would move.
                Image(systemName: "speaker.wave.2").hidden()
                    .overlay { Image(systemName: isOn ? "speaker.wave.2" : "speaker.slash").contentTransition(.symbolEffect(.replace)) }
            }
        }
        .toggleStyle(Plain())
        .disabled(problem != nil)
        .help(help)
    }

    private var problem: String? {
        if case .impossible(let reason) = window.sound { reason } else { nil }
    }

    private var isOn: Bool { window.sound == .on }

    private var help: String {
        if let problem { return String(localized: "The sound of \(session.hostLabel) cannot be heard: \(problem)") }
        return String(localized: "Hear what plays on \(session.hostLabel)")
    }

    /// A toolbar button that does not light up while it is on.
    private struct Plain: ToggleStyle {
        func makeBody(configuration: Configuration) -> some View {
            Button { configuration.isOn.toggle() } label: { configuration.label }
                .accessibilityAddTraits(.isToggle)
                .accessibilityValue(configuration.isOn ? Text("On") : Text("Off"))
        }
    }
}
