import AppKit
import SwiftUI
import YondaCore

/// What stands between this Mac and the other one, in words for a person, and what they can do
/// about it from here. The core tells the causes apart. Every sentence for one is in this file.
struct Obstacle: Equatable {
    enum Cause: CaseIterable {
        case noSuchName, unreachable, refused, wayBlocked, needsAnswer, hostKey, hostKeyChanged, notInstalled, alreadyConnected
        case notSharing, noControl, noScreen
        case other
    }

    enum Remedy {
        /// The line to write the name in is open, with the name.
        case rename
        case tryAgain, showHow, install
        /// It can only be done on the other Mac.
        case none
    }

    let cause: Cause
    /// The Mac as it is called, and as `ssh` is given it.
    let name: String
    let address: String
    /// In the words of whoever found it, which are not made for a person.
    var said = ""

    /// Nil for a code this version does not know.
    static func cause(of code: String) -> Cause? {
        switch code {
        case "notSharing": .notSharing
        case "noControl": .noControl
        case "noScreen": .noScreen
        default: nil
        }
    }

    static func cause(of trouble: Trouble) -> Cause {
        switch trouble {
        case .noSuchName: .noSuchName
        case .hostKey: .hostKey
        case .hostKeyChanged: .hostKeyChanged
        case .needsAnswer: .needsAnswer
        case .refused: .refused
        case .unreachable: .unreachable
        case .wayBlocked: .wayBlocked
        case .notInstalled: .notInstalled
        case .alreadyConnected: .alreadyConnected
        case .other: .other
        }
    }

    var words: String {
        switch cause {
        case .noSuchName: String(localized: "There is no Mac called “\(name)”.")
        case .unreachable: String(localized: "\(name) does not answer. It may be asleep or on another network.")
        case .refused: String(localized: "\(name) does not accept connections. Switch on Remote Login there.")
        case .wayBlocked: String(localized: "A machine on the way to \(name) does not answer.")
        case .needsAnswer: String(localized: "\(name) does not let this Mac in without a password.")
        case .hostKey, .hostKeyChanged: String(localized: "This Mac cannot confirm that this is \(name).")
        case .notInstalled: String(localized: "Yonda is not installed on \(name).")
        case .alreadyConnected: String(localized: "Another program on this Mac already holds the connection to \(name), such as yonda up in Terminal. End it first.")
        case .notSharing: String(localized: "\(name) is not sharing its windows. Its pages still work.")
        case .noControl: String(localized: "Yonda on \(name) may not click or type yet. Allow it there, under Accessibility.")
        case .noScreen: String(localized: "Yonda on \(name) may not see its screen yet. Allow it there, under Screen Recording.")
        case .other: String(localized: "\(name) could not be reached.")
        }
    }

    var remedy: Remedy {
        switch cause {
        case .noSuchName: .rename
        case .unreachable, .refused, .wayBlocked, .alreadyConnected, .notSharing, .other: .tryAgain
        case .needsAnswer, .hostKey, .hostKeyChanged: .showHow
        case .notInstalled: .install
        case .noControl, .noScreen: .none
        }
    }

    /// What to do in Terminal, where that is where it is done.
    var instructions: String? {
        switch cause {
        case .needsAnswer:
            String(localized: "Run this in Terminal on this Mac. It asks for your password on \(name) once, and then lets this Mac in with its SSH key. If it finds no key, run ssh-keygen first.")
        case .hostKey:
            String(localized: "Connect once in Terminal and compare the key that is shown with the one of \(name). If it is the same, answer yes:")
        case .hostKeyChanged:
            String(localized: "The key of \(name) is not the one it had before. This command in Terminal says more:")
        default: nil
        }
    }

    var warning: String? {
        cause == .hostKeyChanged ? String(localized: "If the Mac was not reinstalled, do not go on.") : nil
    }

    /// The one for Terminal on this Mac.
    var command: String { cause == .needsAnswer ? "ssh-copy-id \(Self.quoted(address))" : ssh }
    private var ssh: String { "ssh \(Self.quoted(address))" }

    /// Run on this Mac, it does over there what the README says to do there.
    var installCommand: String { "\(ssh) 'curl -fsSL https://yonda.dev/install | bash -s -- --app'" }

    /// One word to a shell, whatever is in it.
    static func quoted(_ word: String) -> String {
        let plain = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789@%+=:,./_-")
        if !word.isEmpty, word.unicodeScalars.allSatisfy(plain.contains) { return word }
        return "'\(word.replacingOccurrences(of: "'", with: "'\\''"))'"
    }
}

extension Session {
    func obstacle(_ cause: Obstacle.Cause, said: String = "") -> Obstacle {
        Obstacle(cause: cause, name: hostLabel, address: host, said: said)
    }

    private func obstacle(_ failure: ServerFailure) -> Obstacle { obstacle(Obstacle.cause(of: failure.trouble), said: failure.said) }

    /// Nil where the failure says it itself, as that of a connection that was lost does.
    func obstacle(_ failure: ConnectionFailure) -> Obstacle? {
        if let cause = failure.code.flatMap(Obstacle.cause(of:)) { return obstacle(cause) }
        return failure.trouble.map { obstacle(Obstacle.cause(of: $0), said: failure.message) }
    }

    /// Why the host is not connected. There are two connections to it that fail, mostly for the same
    /// reason, and one may know more.
    var obstacle: Obstacle? {
        let ofWindows = first.connectionFailure.flatMap(obstacle(_:))
        guard case .failed(let failure) = servers.state else { return ofWindows }
        let ofServers = obstacle(failure)
        return ofServers.cause == .other ? ofWindows ?? ofServers : ofServers
    }

    /// Why it was not reached the last time, while it is tried again by itself.
    var unreached: Obstacle? { servers.state == .connecting ? servers.unreached.map(obstacle(_:)) : nil }

    /// While it is connected to, at first or once more.
    var connectingWords: String {
        switch unreached?.cause {
        // A name that was good before is unknown where there is no network.
        case .unreachable, .noSuchName: String(localized: "\(hostLabel) does not answer. Trying again…")
        default: String(localized: "Connecting to \(hostLabel)…")
        }
    }

    /// What there is to say beside that, because a person can do something about it. Of a Mac that was
    /// connected only what does not pass by itself: one that starts again refuses for a moment too.
    var unreachedNote: Obstacle? {
        let lasting: [Obstacle.Cause] = [.needsAnswer, .hostKey, .hostKeyChanged, .notInstalled]
        let said = servers.outage.isOn ? lasting : lasting + [.refused, .wayBlocked]
        return unreached.flatMap { said.contains($0.cause) ? $0 : nil }
    }
}

/// The sentence with what can be done about it, in a row, and under it what was said by whoever found
/// it, for those who ask.
struct ObstacleRow: View {
    let obstacle: Obstacle
    /// Nil where it is tried again by itself.
    var tryAgain: (() -> Void)?
    /// Glass is not put on glass: there what can be pressed is only written stronger.
    var isOnGlass = true
    @State private var showsDetails = false
    @State private var showsHow = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 16) {
                Text(verbatim: obstacle.words)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .foregroundStyle(isOnGlass ? .primary : .secondary)
                if !obstacle.said.isEmpty {
                    Button("Details") { showsDetails.toggle() }
                        .foregroundStyle(.secondary)
                        .fixedSize()
                }
                if isOnGlass { remedy.fontWeight(.semibold).fixedSize() } else { remedy.buttonStyle(.glass).fixedSize() }
            }
            if showsDetails {
                Text(verbatim: obstacle.said)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .buttonStyle(.plain)
        .font(.callout)
        .animation(.smooth(duration: 0.25), value: showsDetails)
    }

    @ViewBuilder private var remedy: some View {
        switch obstacle.remedy {
        case .tryAgain: if let tryAgain { Button("Try Again", action: tryAgain) }
        case .showHow:
            Button("Show How") { showsHow = true }
                .popover(isPresented: $showsHow, arrowEdge: .top) { HowTo(obstacle: obstacle) }
        case .install:
            CopyButton(title: "Copy Install Command", text: obstacle.installCommand)
                .help("Run it in Terminal on this Mac. It installs Yonda on \(obstacle.name).")
        case .rename, .none: EmptyView()
        }
    }
}

/// What to do in Terminal. Yonda neither runs it nor switches the check off that asks for it.
struct HowTo: View {
    let obstacle: Obstacle

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let instructions = obstacle.instructions { Text(verbatim: instructions) }
            HStack(spacing: 12) {
                Text(verbatim: obstacle.command)
                    .font(.callout.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                CopyButton(title: "Copy", text: obstacle.command).buttonStyle(.plain).fontWeight(.semibold).fixedSize()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(.primary.opacity(0.06), in: .rect(cornerRadius: 10, style: .continuous))
            if let warning = obstacle.warning { Text(verbatim: warning).fontWeight(.semibold) }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(18)
        .frame(width: 340)
    }
}

/// Puts a line on the clipboard, and says for a moment that it did.
private struct CopyButton: View {
    let title: LocalizedStringKey
    let text: String
    @State private var copied = false

    var body: some View {
        Button(copied ? "Copied" : title) {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(2))
                copied = false
            }
        }
        .contentTransition(.opacity)
        .animation(.smooth(duration: 0.2), value: copied)
    }
}
