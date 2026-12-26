import Foundation
import Observation
import YondaCore
import YondaSupport

/// That an agent stopped, or waits in its own conversation, as the person has it before them.
/// It expects nothing, and is answered where the agent asked.
struct AgentNotice: Equatable, Identifiable, Sendable {
    /// The Mac it comes from, if that is another one.
    var host: String?
    var notice: Notice

    var id: String { "\(host ?? "")/\(notice.id)" }
    /// The conversation. A later notice of it takes the place of this one.
    var conversation: String { "\(host ?? "")/\(notice.session)" }
    /// The project, without its branch: what the person mutes.
    var name: String? { notice.project.map { DevServer.parts(of: $0).name } }
    var title: String { notice.project ?? notice.app?.name ?? notice.agent ?? String(localized: "The agent") }

    /// What the agent does now, in a few words.
    var status: String {
        let agent = notice.agent ?? String(localized: "The agent")
        return switch notice.about {
        case .stopped: String(localized: "\(agent) stopped")
        case .asks: String(localized: "\(agent) asks you something")
        case .permission: String(localized: "\(agent) waits for your permission")
        case .unknown: String(localized: "\(agent) has news")
        }
    }
    /// The agent goes no further without the person.
    var isHeldUp: Bool { notice.about == .asks || notice.about == .permission }
    var at: Date { min(Date(seconds: notice.at), Date()) }

    /// Its words in one paragraph, with what there is to choose from.
    var words: String? {
        let words = notice.words?.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        let options = notice.options.isEmpty ? nil : notice.options.joined(separator: " / ")
        let all = [words, options].compactMap(\.self)
        return all.isEmpty ? nil : all.joined(separator: "\n")
    }
}

/// Telling the person of agents when they are not looking there.
@MainActor
protocol NewsNotices: AnyObject {
    /// One, or several that came at about the same time and are told as one.
    func announce(_ news: [AgentNotice])
    func takeBack(news identifiers: [String])
    /// Takes back what an earlier run of the app has left there of this Mac's agents.
    func keepOnly(news identifiers: Set<String>)
}

/// Which agents stopped or wait, here and on the Mac this is connected to, and which of it the
/// person is told.
///
/// They hear of everything once. Not of what they see for themselves, nor of a project they
/// have muted; and what comes within a few seconds comes as one.
@MainActor
@Observable
public final class AgentNews {
    /// What the person has not seen yet, the latest first.
    private(set) var all: [AgentNotice] = []
    /// The projects agents were heard of from, the latest last, and of those the ones nothing is told of.
    private(set) var projects: [String]
    private(set) var muted: Set<String>
    var stops: Bool { didSet { defaults.set(stops, forKey: "notifyStops"); settle() } }
    var waits: Bool { didSet { defaults.set(waits, forKey: "notifyWaits"); settle() } }
    @ObservationIgnored private var local = true
    @ObservationIgnored private var remote: Bool? = true

    func select(local: Bool, remote: Bool?) {
        self.local = local
        self.remote = remote
        settle()
    }

    private func receives(_ item: AgentNotice) -> Bool {
        (item.host == nil ? local : remote == true) && (item.isHeldUp ? waits : stops)
    }

    @ObservationIgnored var notices: (any NewsNotices)?
    /// The application in front of the person, on this Mac or among the windows of the other.
    @ObservationIgnored var inFront: @MainActor (_ host: String?) -> String? = { _ in nil }

    /// How long to wait for others, in seconds.
    static let together: TimeInterval = 3
    /// For how long somebody has to be with an agent's window to have seen what it says. They
    /// may only be passing through.
    static let glance: TimeInterval = 3

    @ObservationIgnored private let desk: (any NoticeDeskProtocol)?
    @ObservationIgnored private let defaults: UserDefaults
    /// Whether somebody can have what is on this screen before them.
    @ObservationIgnored private let isAtTheScreen: () -> Bool
    @ObservationIgnored private let now: () -> Date
    @ObservationIgnored private var here: [AgentNotice] = []
    @ObservationIgnored private var elsewhere: [AgentNotice] = []
    /// Kept when the app quits: whoever opens it again has heard of these, and has seen those.
    @ObservationIgnored private var told: Remembered
    @ObservationIgnored private var seen: Remembered
    @ObservationIgnored private var with: [AgentNotice.ID: Date] = [:]
    @ObservationIgnored private var gatheredAt: Date?
    /// The system's notifications that are out, and what each tells of.
    @ObservationIgnored private var out: [String: Set<AgentNotice.ID>] = [:]
    @ObservationIgnored private var hasLooked = false

    init(
        desk: (any NoticeDeskProtocol)?, defaults: UserDefaults = .standard, isAtTheScreen: @escaping () -> Bool = personIsAtTheScreen,
        now: @escaping () -> Date = { Date() }
    ) {
        self.desk = desk
        self.defaults = defaults
        self.isAtTheScreen = isAtTheScreen
        self.now = now
        stops = defaults.object(forKey: "notifyStops") as? Bool ?? true
        waits = defaults.object(forKey: "notifyWaits") as? Bool ?? true
        projects = defaults.stringArray(forKey: Self.projectsKey) ?? []
        muted = Set(defaults.stringArray(forKey: Self.mutedKey) ?? [])
        told = Remembered(key: "toldNotices", defaults: defaults)
        seen = Remembered(key: "seenNotices", defaults: defaults)
    }

    private static let projectsKey = "noticeProjects"
    private static let mutedKey = "mutedProjects"

    func follow(_ servers: HostServers, label: @escaping () -> String) {
        servers.onNotices = { [weak self] notices in
            let host = label()
            self?.elsewhere = notices.map { AgentNotice(host: host, notice: $0) }
            self?.settle()
        }
    }

    func follow(_ session: Session) {
        follow(session.servers) { [weak session] in session?.hostLabel ?? "" }
        inFront = { [weak session] host in
            host == nil ? Applications.inFront : session?.applicationInHand
        }
    }

    func look() async {
        guard let desk else { return }
        do {
            here = try await Task.detached { try desk.standing() }.value.map { AgentNotice(notice: $0) }
        } catch {
            debugLog("notices: \(message(of: error))")
        }
        settle()
        if !hasLooked {
            hasLooked = true
            notices?.keepOnly(news: Set(here.filter { receives($0) && told.has($0.id) && !seen.has($0.id) }.map(Self.identifier)))
            for item in all where receives(item) && told.has(item.id) { out[Self.identifier(of: item)] = [item.id] }
        }
    }

    private func settle() {
        let now = now()
        let standing = (here + elsewhere).filter { !seen.has($0.id) }
        remember(standing)
        if !standing.isEmpty { notice(standing, at: now) }
        with = with.filter { entry in standing.contains { $0.id == entry.key } }

        let shown = standing.filter { !seen.has($0.id) && !isMuted($0) }.sorted { $0.notice.at > $1.notice.at }
        if shown != all { all = shown }

        let audible = shown.filter(receives)
        // Never replay old status banners after a handoff or a settings change.
        // While negotiating, wait for the host to decide before marking anything quiet.
        for item in shown where !receives(item) && (item.host == nil || remote != nil) && !told.has(item.id) {
            told.add(item.id)
        }
        let news = audible.filter { !told.has($0.id) }
        if news.isEmpty {
            gatheredAt = nil
        } else if let gatheredAt, now.timeIntervalSince(gatheredAt) >= Self.together {
            self.gatheredAt = nil
            tell(news)
        } else if gatheredAt == nil {
            gatheredAt = now
        }

        let left = Set(audible.map(\.id))
        let over = out.filter { $0.value.isDisjoint(with: left) }.map(\.key)
        if !over.isEmpty {
            for identifier in over { out[identifier] = nil }
            notices?.takeBack(news: over)
        }
    }

    /// Notes what the person sees for themselves.
    private func notice(_ standing: [AgentNotice], at now: Date) {
        let isAtTheScreen = self.isAtTheScreen()
        let front = Dictionary(Set(standing.map(\.host)).map { ($0, inFront($0)) }, uniquingKeysWith: { first, _ in first })
        for item in standing {
            guard noticeIsSeen(notice: item.notice, inFront: front[item.host] ?? nil, isAtTheScreen: isAtTheScreen) else {
                with[item.id] = nil
                continue
            }
            let since = with[item.id] ?? now
            with[item.id] = since
            // It happened before their eyes, or they have come to look.
            if !told.has(item.id) || now.timeIntervalSince(since) >= Self.glance { seen.add(item.id) }
        }
        // Heard of again when the project is no longer muted, it would be no news.
        for item in standing where isMuted(item) && !told.has(item.id) { told.add(item.id) }
    }

    private func tell(_ news: [AgentNotice]) {
        for item in news { told.add(item.id) }
        out[Self.identifier(of: news)] = Set(news.map(\.id))
        notices?.announce(news)
    }

    /// What the system knows the notification by. Of one conversation there is only the latest.
    static func identifier(of news: [AgentNotice]) -> String {
        news.count == 1 ? identifier(of: news[0]) : "notices/\(news.first?.id ?? "")"
    }
    static func identifier(of item: AgentNotice) -> String { "notice/\(item.conversation)" }

    /// The person has seen it, or would rather not.
    func dismiss(_ item: AgentNotice) {
        seen.add(item.id)
        settle()
    }

    func item(_ id: AgentNotice.ID) -> AgentNotice? { (here + elsewhere).first { $0.id == id } }

    private func isMuted(_ item: AgentNotice) -> Bool { item.name.map(muted.contains) ?? false }

    /// Tells nothing of what stops or waits in a project, or does so again. Calls still come.
    func set(_ project: String, muted isMuted: Bool) {
        if isMuted { muted.insert(project) } else { muted.remove(project) }
        defaults.set(muted.sorted(), forKey: Self.mutedKey)
        remember(project)
        settle()
    }

    private func remember(_ standing: [AgentNotice]) {
        for name in Set(standing.compactMap(\.name)) { remember(name) }
    }

    private func remember(_ project: String) {
        guard !projects.contains(project) else { return }
        // Those that are muted are kept: how else would they be heard of again?
        let quiet = projects.filter { !muted.contains($0) }
        projects = projects.filter(muted.contains) + quiet.suffix(39) + [project]
        defaults.set(projects, forKey: Self.projectsKey)
    }
}

/// The last few of a kind, kept when the app quits.
private struct Remembered {
    let key: String
    let defaults: UserDefaults
    private var all: [String]

    init(key: String, defaults: UserDefaults) {
        self.key = key
        self.defaults = defaults
        all = defaults.stringArray(forKey: key) ?? []
    }

    func has(_ id: String) -> Bool { all.contains(id) }

    mutating func add(_ id: String) {
        guard !has(id) else { return }
        all = all.suffix(299) + [id]
        defaults.set(all, forKey: key)
    }
}

extension Date {
    init(seconds: UInt64) { self.init(timeIntervalSince1970: TimeInterval(seconds)) }
}
