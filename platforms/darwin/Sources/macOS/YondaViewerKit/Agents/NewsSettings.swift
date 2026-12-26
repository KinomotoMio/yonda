import SwiftUI
import YondaCore
import YondaSupport

/// The first section belongs to the Mac running the agent. The second filters
/// ordinary banners on this device, whether the agent runs here or elsewhere.
public struct NewsSettings: View {
    private let calls: Calls
    @State private var options = alertSettings()
    @State private var viewers: [AlertViewer] = []
    @State private var problem: String?
    @State private var managing = false

    public init(calls: Calls) { self.calls = calls }

    private var destination: String { options.destination.isEmpty ? "auto" : options.destination }

    private func save(_ change: (inout AlertSettings) -> Void) {
        var next = options
        change(&next)
        do {
            try saveAlertSettings(settings: next)
            options = next
            viewers = Self.devices(alertViewers())
            problem = nil
        } catch {
            problem = message(of: error)
        }
    }

    private static func devices(_ active: [AlertViewer]) -> [AlertViewer] {
        var ids = Set<String>()
        return active.sorted {
            if $0.selected != $1.selected { return $0.selected }
            return $0.label.localizedStandardCompare($1.label) == .orderedAscending
        }.filter { ids.insert($0.device).inserted }
    }

    @ViewBuilder private var explanation: some View {
        switch destination {
        case "auto":
            if let device = viewers.first(where: \.selected) {
                Text("Alerts currently go to \(device.label).")
            } else {
                Text("Alerts follow you when you connect remotely. For now, they appear on this Mac.")
            }
        case "all":
            Text("This Mac and each connected viewer can show alerts.")
        case "local":
            Text("Alerts stay on this Mac even during remote use.")
        default:
            if viewers.contains(where: { $0.device == destination && $0.available }) {
                Text("If this device becomes unavailable, alerts return to this Mac.")
            } else {
                Text("This device is unavailable. Alerts are going to this Mac.")
            }
        }
    }

    public var body: some View {
        @Bindable var news = calls.news
        Form {
            Section {
                Picker(selection: Binding(get: { options.reminders }, set: { value in
                    save { $0.reminders = value }
                })) {
                    Text("Always").tag(Reminders.always)
                    Text("Only when connected remotely").tag(Reminders.remote)
                    Text("Never").tag(Reminders.never)
                } label: {
                    Label("Remind agents to call", systemImage: "bubble.left.and.text.bubble.right")
                }
                Picker(selection: Binding(get: { destination }, set: { value in
                    save {
                        $0.destination = value
                        $0.label = viewers.first { $0.device == value }?.label ?? ""
                    }
                })) {
                    Text("Follow me").tag("auto")
                    Text("This Mac").tag("local")
                    Text("All devices").tag("all")
                    if !viewers.isEmpty || !options.label.isEmpty { Divider() }
                    ForEach(viewers, id: \.device) { viewer in
                        Text(verbatim: viewer.label).tag(viewer.device)
                    }
                    if !options.label.isEmpty && !viewers.contains(where: { $0.device == destination }) {
                        Text(verbatim: options.label).tag(destination)
                    }
                } label: {
                    Label("Send alerts to", systemImage: "macbook.and.ipad")
                }
                .lineLimit(1)
            } header: {
                Text("Agents on this Mac")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    explanation
                    if let problem { Text(verbatim: problem).foregroundStyle(.red) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            Section {
                Toggle(isOn: $news.waits) {
                    Label("Waiting for my response", systemImage: "hand.raised")
                }
                Toggle(isOn: $news.stops) {
                    Label("Agent stopped", systemImage: "stop.circle")
                }
                Button { managing = true } label: {
                    HStack {
                        Label("Muted projects", systemImage: "bell.slash").fixedSize()
                        Spacer(minLength: 16)
                        Group {
                            if news.muted.isEmpty { Text("None") }
                            else { Text(verbatim: news.muted.sorted().formatted(.list(type: .and))) }
                        }
                        .foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                        Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            } header: {
                Text("Status alerts on this Mac")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    Text("These settings don’t silence direct calls.")
                    if let reason = calls.unannounced { Text(verbatim: reason) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .fixedSize(horizontal: false, vertical: true)
        .sheet(isPresented: $managing) { MutedProjects(news: news) }
        .task {
            options = alertSettings()
            while !Task.isCancelled {
                let active = await Task.detached { alertViewers() }.value
                let devices = Self.devices(active)
                if devices != viewers { viewers = devices }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }
}

extension AgentNews {
    func matchingProjects(_ query: String) -> [String] {
        let word = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return muted.union(projects).filter { word.isEmpty || $0.localizedStandardContains(word) }
            .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }
}

private struct MutedProjects: View {
    let news: AgentNews
    @Environment(\.dismiss) private var dismiss
    @State private var search = ""

    private func rows(_ names: [String], muted: Bool) -> some View {
        ForEach(names, id: \.self) { name in
            Button {
                withAnimation(.smooth(duration: 0.18)) { news.set(name, muted: !muted) }
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: muted ? "bell.slash.fill" : "folder")
                        .foregroundStyle(.secondary).frame(width: 18)
                    Text(verbatim: name).lineLimit(1).truncationMode(.middle).help(name)
                    Spacer()
                    if muted { Text("Unmute").foregroundStyle(.tint) }
                    else { Text("Mute").foregroundStyle(.secondary) }
                }
                .contentShape(Rectangle())
                .padding(.vertical, 5)
            }
            .buttonStyle(.plain)
        }
    }

    var body: some View {
        let projects = news.matchingProjects(search)
        let quiet = projects.filter(news.muted.contains)
        let others = projects.filter { !news.muted.contains($0) }
        VStack(alignment: .leading, spacing: 14) {
            Text("Muted projects").font(.title3.bold())
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Search projects", text: $search).textFieldStyle(.plain)
                if !search.isEmpty {
                    Button { search = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel("Clear search")
                }
            }
            .padding(8)
            .background(.quaternary, in: .rect(cornerRadius: 9))
            List {
                if !quiet.isEmpty {
                    Section("Muted") { rows(quiet, muted: true) }
                }
                if !others.isEmpty {
                    Section("Projects") { rows(others, muted: false) }
                }
            }
            .listStyle(.inset)
            .clipShape(.rect(cornerRadius: 10))
            .overlay {
                if projects.isEmpty {
                    if news.projects.isEmpty && news.muted.isEmpty {
                        Text("Projects appear here after their first alert.").foregroundStyle(.secondary)
                    } else {
                        ContentUnavailableView.search(text: search)
                    }
                }
            }
            HStack {
                Button("Unmute all") {
                    for name in news.muted { news.set(name, muted: false) }
                }
                .disabled(news.muted.isEmpty)
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 400, height: 430)
    }
}
