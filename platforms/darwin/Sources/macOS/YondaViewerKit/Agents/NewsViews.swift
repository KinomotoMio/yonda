import SwiftUI
import YondaCore

/// What agents did and said, in the main window: nothing in it needs the person here.
struct NewsShelf: View {
    let calls: Calls

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("From Your Agents").font(.title2.weight(.semibold))
            // How long ago it was goes on without anything else changing.
            TimelineView(.everyMinute) { _ in
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 300), spacing: 12, alignment: .top)], alignment: .leading, spacing: 12) {
                    ForEach(calls.told) { asked in
                        NewsTile(
                            title: asked.project, status: asked.caller, words: asked.call.question, at: Date(seconds: asked.call.at),
                            icon: nil
                        ) { calls.wanted = asked.place }
                    }
                    ForEach(calls.news.all) { item in
                        NewsTile(
                            title: item.title, status: [item.status, item.host].compactMap(\.self).joined(separator: " · "),
                            words: item.words, at: item.at, icon: Applications.icon(of: Applications.find(bundle: item.notice.app?.bundle))
                        ) { Task { await calls.follow(item) } }
                        .contextMenu {
                            Button("Remove") { calls.news.dismiss(item) }
                            if let name = item.name { Button("Mute \(name)") { calls.news.set(name, muted: true) } }
                        }
                    }
                    ForEach(calls.later) { asked in
                        NewsTile(
                            title: asked.project, status: asked.later.map { String(localized: "Again at \(CallMenu.time($0))") },
                            words: asked.call.question, at: nil, icon: nil, symbol: "clock"
                        ) { calls.wanted = asked.place }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct NewsTile: View {
    let title: String
    let status: String?
    let words: String?
    let at: Date?
    let icon: NSImage?
    var symbol = "text.bubble"
    let open: () -> Void
    @State private var isHovered = false

    var body: some View {
        Button(action: open) {
            HStack(alignment: .top, spacing: 12) {
                Group {
                    if let icon {
                        Image(nsImage: icon).resizable()
                    } else {
                        Image(systemName: symbol).font(.system(size: 18)).foregroundStyle(.secondary)
                    }
                }
                .frame(width: 32, height: 32)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline) {
                        Text(verbatim: title).font(.headline)
                        Spacer(minLength: 8)
                        if let at {
                            Text(at, format: .relative(presentation: .numeric, unitsStyle: .narrow))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .lineLimit(1)
                    if let status { Text(verbatim: status).font(.callout).foregroundStyle(.secondary).lineLimit(1) }
                    if let words {
                        // As high as the others beside it.
                        Text(verbatim: words)
                            .font(.callout)
                            .lineLimit(2, reservesSpace: true)
                            .multilineTextAlignment(.leading)
                            .padding(.top, 2)
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(.primary.opacity(isHovered ? 0.09 : 0.045), in: .rect(cornerRadius: 18, style: .continuous))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .animation(.smooth(duration: 0.15), value: isHovered)
    }
}

/// In settings: of which projects the person hears when an agent stops or waits.
public struct NewsSettings: View {
    private let calls: Calls

    public init(calls: Calls) {
        self.calls = calls
    }

    private var projects: [String] {
        calls.news.projects.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    public var body: some View {
        Form {
            Section {
                if projects.isEmpty {
                    Text("Projects appear here once an agent has worked in them.").foregroundStyle(.secondary)
                }
                ForEach(projects, id: \.self) { project in
                    Toggle(isOn: Binding { !calls.news.muted.contains(project) } set: { calls.news.set(project, muted: !$0) }) {
                        Text(verbatim: project)
                    }
                }
            } header: {
                Text("Tell me when an agent stops or waits")
            } footer: {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Not while you are looking at it yourself. An agent that calls you is always heard.")
                    if let reason = calls.unannounced { Text(reason) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .formStyle(.grouped)
        .frame(width: 520)
        .fixedSize(horizontal: false, vertical: true)
    }
}
