import SwiftUI
import YondaCore

/// The calls in the menu bar item's menu.
public struct CallMenu: View {
    private let calls: Calls

    public init(calls: Calls) {
        self.calls = calls
    }

    public var body: some View {
        if calls.waiting.isEmpty {
            Text(calls.problem.map { "Calls cannot be read: \($0)" } ?? "No calls waiting")
        } else {
            Section("Waiting for You") {
                ForEach(calls.waiting) { asked in
                    Button(asked.call.question) { calls.wanted = asked.place }
                }
            }
        }
        if let reason = calls.unannounced { Text(reason) }
    }
}

/// The menu bar item itself. It is always there, so it is also what opens the window of a
/// call the person chose somewhere that has no window to open one from, such as a
/// notification.
public struct CallMenuLabel: View {
    private let calls: Calls
    @Environment(\.openWindow) private var openWindow

    public init(calls: Calls) {
        self.calls = calls
    }

    public var body: some View {
        HStack {
            Image(nsImage: Mark.template)
            if !calls.waiting.isEmpty { Text(calls.waiting.count, format: .number) }
        }
        .accessibilityLabel(calls.waiting.isEmpty ? "Yonda" : "Yonda, \(calls.waiting.count) waiting for you")
        .onChange(of: calls.wanted, initial: true) { _, place in
            guard let place else { return }
            calls.wanted = nil
            openWindow(id: CallWindow.id, value: place)
            NSApp.activate()
        }
    }
}

/// The calls at the top of the viewer's sidebar, while there are any.
struct WaitingCalls: View {
    let calls: Calls

    var body: some View {
        if !calls.waiting.isEmpty {
            Section("Waiting for You") {
                ForEach(calls.waiting) { asked in
                    Button {
                        calls.wanted = asked.place
                    } label: {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Circle()
                                .fill(Color.call)
                                .frame(width: 8, height: 8)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(asked.call.question)
                                    .fontWeight(.semibold)
                                    .lineLimit(3)
                                Text(verbatim: asked.host.map { String(localized: "\(asked.project) on \($0)") } ?? asked.project)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                        }
                        .padding(.vertical, 3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .help(asked.call.question)
                }
                if let reason = calls.unannounced {
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .wrapsInSidebar()
                }
            }
        }
    }
}
