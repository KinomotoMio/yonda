import AppKit
import SwiftUI
import YondaCore

/// Where the window begins: all that is running, as it looks now. What somebody asks about
/// comes first, and is the only thing in colour.
struct Home: View {
    @Bindable var session: Session
    /// Nil where this app takes no calls from agents on this Mac.
    let calls: Calls?
    let shown: Shown
    let openApart: (PageKey) -> Void
    let turnOut: (WindowInfo) -> Void
    @Environment(\.controlActiveState) private var activity

    private var here: ServersHere { shown.here }
    private var stills: Stills { shown.stills }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 40) {
                if let calls, !calls.waiting.isEmpty { waiting(calls) }
                if session.isKnown {
                    HostPages(session: session, shown: shown, openApart: openApart, except: called(on: session.hostLabel))
                    HostWindows(session: session, turnOut: turnOut)
                }
                if let calls, hasNews(calls) { NewsShelf(calls: calls) }
                if calls != nil, !pagesHere.isEmpty { thisMac }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 28)
            .padding(.top, 8)
            .padding(.bottom, 110)
        }
        .scrollEdgeEffectStyle(.soft, for: .all)
        .scrollsBelowToolbar()
        .overlay { if let emptiness { Nothing(emptiness: emptiness) } }
        .overlay(alignment: .bottom) {
            if session.servers.outage.isMissed || !session.isKnown { HostLine(session: session).transition(.opacity) }
        }
        .animation(.smooth(duration: 0.35), value: session.servers.outage.isMissed)
        .frostedWindow()
        .task {
            guard calls != nil else { return }
            await here.watch(every: .seconds(3))
        }
        .onChange(of: wanted, initial: true) { stills.want(wanted) }
        .onChange(of: activity) { if activity == .key { stills.want(wanted) } }
        .onDisappear(perform: stills.rest)
    }

    private func waiting(_ calls: Calls) -> some View {
        let pages = calls.waiting.filter { $0.port != nil }
        let asks = calls.waiting.filter { $0.port == nil }
        return VStack(alignment: .leading, spacing: 16) {
            Text("Waiting for You").font(.title2.weight(.semibold))
            if !asks.isEmpty {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 340), spacing: 24, alignment: .top)], alignment: .leading, spacing: 24) {
                    ForEach(asks) { asked in AskCard(asked: asked) { calls.show(asked) } }
                }
                .padding(.bottom, pages.isEmpty ? 0 : 12)
            }
            Shelf(nil, isLarge: true, count: pages.count) {
                ForEach(pages) { asked in
                    let (name, branch) = DevServer.parts(of: asked.project)
                    PageCard(
                        title: name, branch: branch, detail: asked.host, address: asked.address,
                        still: still(of: asked), question: asked.call.question, caller: asked.caller,
                        isAlone: pages.count == 1
                    ) { calls.show(asked) }
                }
            } note: {
                if let reason = calls.unannounced { Text(reason) }
            }
        }
    }

    private func hasNews(_ calls: Calls) -> Bool { !(calls.told.isEmpty && calls.later.isEmpty && calls.news.all.isEmpty) }

    private var thisMac: some View {
        Running(
            title: Text("This Mac"), host: nil, servers: pagesHere, shown: shown, open: shown.show(here:), openApart: openApart,
            accessory: { AgentLine().buttonStyle(.borderless).foregroundStyle(.secondary) })
    }

    private var pagesHere: [DevServer] {
        let called = called(on: nil)
        return (here.running ?? []).filter { !called.contains($0.port) }
    }

    /// The ports of the pages somebody asks about, which are shown for that already.
    private func called(on host: String?) -> Set<UInt16> {
        Set((calls?.waiting ?? []).filter { $0.host == host }.compactMap(\.port))
    }

    /// The page it is about, where it is found here.
    private func place(of asked: Asked) -> Stills.Place? {
        guard let port = asked.port, let address = asked.address else { return nil }
        return .init(page: shown.key(port: port, on: asked.host == nil ? nil : shown.there), address: address)
    }

    /// Without a way to its page, how that looked last.
    private func still(of asked: Asked) -> Stills.Still? {
        if let place = place(of: asked) { return stills.stills[place] }
        guard asked.isOutOfReach, let port = asked.port else { return nil }
        return stills.last(of: shown.key(port: port, on: shown.there))
    }

    private var wanted: [Stills.Place] {
        let called = (calls?.waiting ?? []).compactMap(place)
        // One of a Mac that cannot be reached stays as it is.
        let there = session.phase == .connected && !session.servers.outage.isOn ? session.servers.running ?? [] : []
        // Loading one that is being stopped would hold it up.
        let running = there.filter { !session.managing.isStopping($0) }.compactMap { shown.place(of: $0, on: shown.there) }
            + (calls == nil ? [] : pagesHere.filter { !here.managing.isStopping($0) }).compactMap { shown.place(of: $0, on: nil) }
        return called + running.filter { !called.contains($0) }
    }

    enum Emptiness: Equatable {
        case nothingRuns
        /// This app looks at another Mac only, and is told of none.
        case noMac
    }

    /// What there is to say in the place of everything. That nothing runs is said only of what
    /// was looked at, and `here` is how many run on this Mac, if that is known.
    static func emptiness(phase: ConnectionPhase, takesCalls: Bool, here: Int?, waits: Bool) -> Emptiness? {
        guard phase == .idle, !waits else { return nil }
        guard takesCalls else { return .noMac }
        return here == 0 ? .nothingRuns : nil
    }

    private var emptiness: Emptiness? {
        Self.emptiness(
            phase: session.phase, takesCalls: calls != nil, here: here.running?.count, waits: calls.map { !$0.waiting.isEmpty || hasNews($0) } ?? false)
    }
}

/// All that runs on one Mac: the pages as they look, and in small what answers without one.
struct Running<Accessory: View, Note: View>: View {
    let title: Text
    /// The Mac, or nil for this one.
    let host: String?
    let servers: [DevServer]
    let shown: Shown
    let open: (UInt16) -> Void
    let openApart: (PageKey) -> Void
    @ViewBuilder var accessory: Accessory
    @ViewBuilder var note: Note

    init(
        title: Text, host: String?, servers: [DevServer], shown: Shown, open: @escaping (UInt16) -> Void, openApart: @escaping (PageKey) -> Void,
        @ViewBuilder accessory: () -> Accessory = { EmptyView() }, @ViewBuilder note: () -> Note = { EmptyView() }
    ) {
        self.title = title
        self.host = host
        self.servers = servers
        self.shown = shown
        self.open = open
        self.openApart = openApart
        self.accessory = accessory()
        self.note = note()
    }

    /// The Mac cannot be reached: what is shown is as it was, and only a page that is here
    /// already can be opened.
    private var outage: Outage? { host == nil ? nil : shown.session.servers.outage }
    private var isStale: Bool { outage?.isOn ?? false }
    private func canOpen(_ server: DevServer) -> Bool { !isStale || shown.pages.has(PageKey(server, on: host)) }

    private var managing: Deeds { host == nil ? shown.here.managing : shown.session.managing }
    private func still(_ server: DevServer) -> Stills.Still? { shown.place(of: server, on: host).flatMap { shown.stills.stills[$0] } }

    private func isApart(_ server: DevServer) -> Bool { shown.apart.contains(PageKey(server, on: host)) }

    private func click(_ server: DevServer) {
        guard canOpen(server) else { return }
        let page = PageKey(server, on: host)
        if shown.opensApart(page, with: NSApp.currentEvent?.modifierFlags ?? []) { openApart(page) } else { open(server.port) }
    }

    private func turnOut(_ server: DevServer) -> (() -> Void)? {
        isApart(server) || !canOpen(server) ? nil : { openApart(PageKey(server, on: host)) }
    }

    var body: some View {
        let pages = servers.filter { still($0) != .notAPage }
        let others = servers.filter { still($0) == .notAPage }
        Shelf(title, isLarge: false, count: pages.count) {
            ForEach(pages, id: \.port) { server in
                PageCard(
                    server: server, still: still(server), managing: managing, isApart: isApart(server), openApart: turnOut(server)
                ) { click(server) }
                .allowsHitTesting(canOpen(server))
                .outOfReach(outage?.isMissed ?? false)
            }
        } accessory: {
            accessory
        } note: {
            if !others.isEmpty {
                Tiles {
                    ForEach(others, id: \.port) { server in
                        let entries = PageEntries(server: server, managing: managing, open: { click(server) }, openApart: turnOut(server))
                        Tile(
                            title: server.name, detail: "localhost:\(server.portHere)", note: server.portNote(on: managing.name()),
                            underWay: managing.isStopping(server) ? String(localized: "Stopping…") : nil,
                            hasMore: entries.entries.count > 1, isApart: isApart(server), action: { click(server) }
                        ) {
                            Image(systemName: "curlybraces").font(.system(size: 17)).foregroundStyle(.secondary)
                        } entries: {
                            entries
                        }
                        .allowsHitTesting(canOpen(server))
                        .outOfReach(outage?.isMissed ?? false)
                    }
                }
            }
            note
        }
        .animation(.smooth(duration: 0.35), value: others.count)
    }
}

extension Shown {
    /// Where its picture is kept, if there is a way to it.
    func place(of server: DevServer, on host: String?) -> Stills.Place? {
        server.address.map { .init(page: PageKey(server, on: host), address: $0) }
    }
}

/// Small things in rows, for what has no picture.
struct Tiles<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 230), spacing: 12)], alignment: .leading, spacing: 12) { content }
    }
}

struct Tile<Icon: View, Entries: View>: View {
    let title: String
    let detail: String?
    /// What more there is to say of it, for whoever rests the pointer on it.
    var note: String?
    /// What is being done to it, if anything. It cannot be opened meanwhile.
    let underWay: String?
    /// There is more to do with it than to open it.
    let hasMore: Bool
    /// It has a window of its own.
    var isApart = false
    let action: () -> Void
    @ViewBuilder let icon: Icon
    @ViewBuilder let entries: Entries
    @State private var isHovered = false

    private var showsMore: Bool { isHovered && hasMore && underWay == nil }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                icon.frame(width: 34, height: 34).opacity(underWay == nil ? 1 : 0.5)
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: title).font(.body).foregroundStyle(.primary).opacity(underWay == nil ? 1 : 0.5)
                    if let underWay {
                        UnderWay(words: underWay).font(.caption).foregroundStyle(.secondary)
                    } else if detail != nil || isApart {
                        HStack(spacing: 5) {
                            if isApart { ApartMark() }
                            if let detail { Text(verbatim: detail) }
                        }
                        .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                .lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(10)
            // What is written gives way to the dots.
            .padding(.trailing, showsMore ? 28 : 0)
            .background(.primary.opacity(isHovered && underWay == nil ? 0.09 : 0.045), in: .rect(cornerRadius: 16, style: .continuous))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .allowsHitTesting(underWay == nil)
        .accessibilityActions { entries }
        .overlay(alignment: .trailing) {
            if hasMore, underWay == nil {
                // Only unseen without the pointer: taken away, its menu would close.
                MoreMenu { entries }
                    .buttonStyle(.plain)
                    .font(.system(size: 14))
                    .frame(width: 26, height: 26)
                    .contentShape(.circle)
                    .padding(.trailing, 8)
                    .opacity(isHovered ? 1 : 0)
                    .allowsHitTesting(isHovered)
                    .accessibilityHidden(true)
            }
        }
        .contextMenu { entries }
        .onHover { isHovered = $0 }
        .animation(.smooth(duration: 0.15), value: isHovered)
        .help([title, note].compactMap(\.self).joined(separator: "\n"))
    }
}

/// A heading and what is under it, in as many columns as do it justice.
struct Shelf<Cards: View, Accessory: View, Note: View>: View {
    let title: Text?
    let isLarge: Bool
    let count: Int
    let cards: Cards
    let accessory: Accessory
    let note: Note
    @State private var width: CGFloat = 0

    init(
        _ title: Text?, isLarge: Bool, count: Int, @ViewBuilder cards: () -> Cards,
        @ViewBuilder accessory: () -> Accessory = { EmptyView() }, @ViewBuilder note: () -> Note = { EmptyView() }
    ) {
        self.title = title
        self.isLarge = isLarge
        self.count = count
        self.cards = cards()
        self.accessory = accessory()
        self.note = note()
    }

    private var columns: [GridItem] {
        let fit = max(1, Int((width + 24) / ((isLarge ? 420 : 270) + 24)))
        // Few of them are larger.
        let used = min(fit, max(count, isLarge ? 1 : 2))
        return Array(repeating: GridItem(.flexible(), spacing: 24, alignment: .top), count: used)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let title {
                HStack(alignment: .firstTextBaseline) {
                    title.font(.title2.weight(.semibold))
                    Spacer()
                    accessory
                }
            }
            if count > 0 { LazyVGrid(columns: columns, alignment: .leading, spacing: 28) { cards } }
            note.font(.callout).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}

/// A call without a page: what the agent needs, lit from behind like a page that is asked about.
struct AskCard: View {
    let asked: Asked
    let open: () -> Void
    @State private var isHovered = false

    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: 22, style: .continuous) }

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    Circle().fill(Color.call).frame(width: 9, height: 9)
                    Text(verbatim: [asked.caller ?? asked.project, asked.host].compactMap(\.self).joined(separator: " · ")).lineLimit(1)
                }
                .font(.callout)
                .foregroundStyle(.primary.opacity(0.75))
                Text(verbatim: asked.call.question)
                    .font(.title3.weight(.semibold))
                    .lineLimit(3)
                    .multilineTextAlignment(.leading)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .glassEffect(.regular.interactive(), in: shape)
        .background { shape.fill(Color.call).padding(6).blur(radius: 22).opacity(isHovered ? 0.5 : 0.32) }
        .onHover { isHovered = $0 }
        .animation(.smooth(duration: 0.2), value: isHovered)
    }
}

/// One page, as it looks, with its name under it.
struct PageCard: View {
    let title: String
    let branch: String?
    let detail: String?
    let address: URL?
    let still: Stills.Still?
    var question: String?
    var caller: String?
    /// It has the window's width to itself, and shows the upper part of the page.
    var isAlone = false
    let open: () -> Void
    /// Where it is found on this Mac, when that is not plain.
    var note: Text?
    /// What is being done to it, if anything. It cannot be opened meanwhile.
    var underWay: String?
    var stop: (() -> Void)?
    var openApart: (() -> Void)?
    /// It has a window of its own.
    var isApart = false
    /// Whether a browser would find it.
    var isReached = true

    @State private var isHovered = false

    private static let radius: CGFloat = 18
    private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: Self.radius, style: .continuous) }

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 12) {
                picture
                caption
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .allowsHitTesting(underWay == nil)
        .accessibilityActions { entries }
        .overlay(alignment: .topTrailing) {
            if entries.entries.count > 1, underWay == nil {
                // Only unseen without the pointer: taken away, its menu would close.
                MoreMenu { entries }
                    .font(.system(size: 15, weight: .medium))
                    .buttonStyle(.plain)
                    .frame(width: 34, height: 34)
                    .contentShape(.circle)
                    .glassEffect(.regular.interactive(), in: .circle)
                    .padding(10)
                    .opacity(isHovered ? 1 : 0)
                    .allowsHitTesting(isHovered)
                    .accessibilityHidden(true)
            }
        }
        .help(note ?? Text(verbatim: address?.absoluteString ?? ""))
        .onHover { isHovered = $0 }
        .animation(.smooth(duration: 0.2), value: isHovered)
        .contextMenu { entries }
    }

    private var entries: PageEntries { PageEntries(address: address, open: underWay == nil ? open : nil, openApart: underWay == nil ? openApart : nil, isReached: isReached, stop: stop) }

    private var picture: some View {
        Color.clear
            .aspectRatio(isAlone ? 2.2 : Stills.size.width / Stills.size.height, contentMode: .fit)
            .overlay(alignment: .top) {
                if case .picture(let picture) = still {
                    Image(nsImage: picture)
                        .resizable()
                        .aspectRatio(contentMode: .fill)
                        .transition(.opacity)
                } else {
                    Rectangle()
                        .fill(.background)
                        .overlay {
                            Text(verbatim: address.map { "\($0.host() ?? ""):\($0.port ?? 80)" } ?? "")
                                .font(.title3.monospacedDigit())
                                .foregroundStyle(.tertiary)
                        }
                }
            }
            .animation(.smooth(duration: 0.35), value: still)
            .clipShape(shape)
            .overlay { shape.strokeBorder(.primary.opacity(0.1), lineWidth: 0.5) }
            .overlay(alignment: .bottomLeading) { if let question { asking(question) } }
            .background {
                // Lit from behind by whoever is asking.
                if question != nil {
                    shape.fill(Color.call).padding(6).blur(radius: 26).opacity(isHovered ? 0.6 : 0.42)
                }
            }
            .opacity(underWay == nil ? 1 : 0.5)
            .shadow(color: .black.opacity(isHovered ? 0.2 : 0.1), radius: isHovered ? 20 : 12, y: isHovered ? 10 : 5)
            .scaleEffect(isHovered ? 1.012 : 1)
    }

    private func asking(_ question: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Circle().fill(Color.call).frame(width: 9, height: 9)
            VStack(alignment: .leading, spacing: 2) {
                if let caller {
                    Text(caller)
                        .font(.callout)
                        .foregroundStyle(.primary.opacity(0.75))
                        .lineLimit(1)
                }
                Text(question)
                    .font(.title3.weight(.semibold))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 12)
        .glassEffect(.regular, in: .rect(cornerRadius: 22))
        .padding(14)
    }

    private var caption: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title).font(.headline).lineLimit(1).opacity(underWay == nil ? 1 : 0.5)
            if let branch {
                Text("\(Image(systemName: "arrow.triangle.branch")) \(branch)")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 0)
            if let underWay {
                UnderWay(words: underWay).font(.subheadline).foregroundStyle(.secondary).fixedSize()
            } else if let detail {
                HStack(spacing: 6) {
                    if isApart { ApartMark() }
                    Text(verbatim: detail)
                }
                .font(.subheadline.monospacedDigit())
                .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 4)
    }
}

extension PageCard {
    init(server: DevServer, still: Stills.Still?, managing: Deeds, isApart: Bool, openApart: (() -> Void)?, open: @escaping () -> Void) {
        self.init(
            title: server.name, branch: server.branch, detail: server.ports, address: server.address, still: still, open: open)
        self.isApart = isApart
        self.openApart = openApart
        if managing.isStopping(server) { underWay = String(localized: "Stopping…") }
        isReached = managing.isReached()
        if managing.canStop(server), isReached { stop = { managing.askToStop(server) } }
        note = server.address == nil ? Text("This Mac has no free port for it") : server.portNote(on: managing.name()).map { Text(verbatim: $0) }
    }
}

/// Beside a page or a window that has a window of its own here.
private struct ApartMark: View {
    var body: some View {
        Image(systemName: "macwindow")
            .help("Open in its own window")
            .accessibilityLabel("Open in its own window")
    }
}

/// What makes an agent call: a line to give it. Works on this Mac with nothing to connect to.
struct AgentLine: View {
    @State private var copied = false

    static let line = String(localized: "When you need me and I am not here, run `yonda call --help`, then call me and wait.")

    var body: some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(Self.line, forType: .string)
            copied = true
            Task {
                try? await Task.sleep(for: .seconds(2))
                copied = false
            }
        } label: {
            Label(copied ? "Copied" : "Copy the Line for Your Agent", systemImage: copied ? "checkmark" : "doc.on.doc")
                .contentTransition(.symbolEffect(.replace))
        }
        .help(Self.line)
    }
}

/// Nothing runs, and nobody asks.
private struct Nothing: View {
    let emptiness: Home.Emptiness

    var body: some View {
        VStack(spacing: 22) {
            MarkView().frame(height: 84)
            VStack(spacing: 6) {
                if emptiness == .nothingRuns { Text("Nothing Is Running").font(.title2.weight(.semibold)) }
                Text(emptiness == .nothingRuns ? "A page an agent serves on this Mac appears here." : "Connect to a Mac to see what is running there.")
                    .foregroundStyle(.secondary)
            }
            if emptiness == .nothingRuns { AgentLine().buttonStyle(.bordered).buttonBorderShape(.capsule).controlSize(.large) }
        }
        .multilineTextAlignment(.center)
        .padding(.bottom, 60)
    }
}
