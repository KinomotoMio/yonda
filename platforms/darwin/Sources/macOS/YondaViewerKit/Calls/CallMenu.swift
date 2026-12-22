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
                ForEach(calls.waiting, id: \.number) { call in
                    Button(call.question) { calls.wanted = call.page.port }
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
            Image(systemName: "rectangle.on.rectangle")
            if !calls.waiting.isEmpty { Text(calls.waiting.count, format: .number) }
        }
        .accessibilityLabel(calls.waiting.isEmpty ? "Yonda" : "Yonda, \(calls.waiting.count) waiting for you")
        .onChange(of: calls.wanted, initial: true) { _, port in
            guard let port else { return }
            calls.wanted = nil
            openWindow(id: CallWindow.id, value: port)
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
                ForEach(calls.waiting, id: \.number) { call in
                    Button {
                        calls.wanted = call.page.port
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(call.question).lineLimit(2)
                            Text(call.project ?? "localhost:\(call.page.port)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .help(call.question)
                }
                if let reason = calls.unannounced {
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }
}
