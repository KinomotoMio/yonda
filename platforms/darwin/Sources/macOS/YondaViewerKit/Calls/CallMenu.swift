import SwiftUI
import YondaCore

/// The menu bar item's menu: who waits for the person, and below that what agents did.
public struct CallMenu: View {
    private let calls: Calls

    public init(calls: Calls) {
        self.calls = calls
    }

    public var body: some View {
        if calls.waiting.isEmpty {
            Text(calls.problem.map { "Calls cannot be read: \($0)" } ?? "No calls waiting")
        } else {
            Section("Waiting for You") { ForEach(calls.waiting) { call($0, detail: $0.caller ?? $0.project) } }
        }
        if !calls.later.isEmpty {
            Section("Later") {
                ForEach(calls.later) { asked in call(asked, detail: asked.later.map(Self.time) ?? asked.project) }
            }
        }
        if !calls.told.isEmpty || !calls.news.all.isEmpty {
            Section("From Your Agents") {
                ForEach(calls.told) { call($0, detail: $0.caller ?? $0.project) }
                ForEach(calls.news.all.prefix(6)) { item in
                    Button {
                        Task { await calls.follow(item) }
                    } label: {
                        Text(verbatim: item.title)
                        Text(verbatim: item.status)
                    }
                }
                if calls.news.all.count > 6 { Button("All \(calls.news.all.count)…", action: calls.showHome) }
            }
        }
        if let reason = calls.unannounced { Text(reason) }
    }

    private func call(_ asked: Asked, detail: String) -> some View {
        Button {
            calls.wanted = asked.place
        } label: {
            Text(verbatim: asked.call.question)
            Text(verbatim: detail)
        }
    }

    static func time(_ date: Date) -> String {
        date.formatted(Calendar.current.isDateInToday(date) ? .dateTime.hour().minute() : .dateTime.weekday().hour().minute())
    }
}

/// The menu bar item itself. It is always there, so it is also what opens the window of a
/// call the person chose somewhere that has no window to open one from, such as a
/// notification.
public struct CallMenuLabel: View {
    private let calls: Calls
    private let windowID: String
    @Environment(\.openWindow) private var openWindow

    /// `windowID` is the main window's.
    public init(calls: Calls, windowID: String) {
        self.calls = calls
        self.windowID = windowID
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
            openWindow(id: CallWindow.id(for: place), value: place)
            NSApp.activate()
        }
        .onChange(of: calls.mainOpens) {
            openWindow(id: windowID)
            NSApp.activate()
        }
    }
}
