import Foundation
import Observation
import YondaCore
import YondaSupport

/// What a call's window is for. Calls about one page share a window, and a call without a page
/// has one to itself.
struct CallPlace: Hashable, Codable, Sendable {
    enum About: Hashable, Codable, Sendable {
        /// The port its page is served on.
        case page(UInt16)
        /// The number of the call.
        case call(UInt32)
    }

    /// The Mac it was made on, if that is another one.
    var host: String?
    var about: About

    init(host: String? = nil, port: UInt16) { (self.host, about) = (host, .page(port)) }
    init(host: String? = nil, number: UInt32) { (self.host, about) = (host, .call(number)) }
}

/// A call as the person has it before them.
struct Asked: Equatable, Identifiable, Sendable {
    /// The Mac it was made on, if that is another one.
    var host: String?
    var call: Call
    var state: CallState
    /// When the person wants to be told of it again, having said not now.
    var later: Date?
    /// For a call made elsewhere, what is known of its page there and where it is here.
    var there: There?
    /// The same of each of its versions.
    var versionsThere: [There] = []

    struct There: Equatable, Sendable {
        var standing: Standing
        var localPort: UInt16?
    }

    var id: String { "\(host ?? "")/\(call.number)" }
    /// Nil for a call without a page.
    var port: UInt16? { call.page?.port }
    var place: CallPlace { port.map { CallPlace(host: host, port: $0) } ?? CallPlace(host: host, number: call.number) }
    /// It only tells something. Nobody waits for an answer.
    var onlyTells: Bool { call.wants == .nothing }
    /// What to call it by, briefly.
    var project: String {
        call.project ?? port.map { "localhost:\($0)" } ?? call.caller?.agent ?? String(localized: "The agent")
    }
    var agent: String { call.caller?.agent ?? String(localized: "The agent") }
    /// Who is asking and what for, as far as they said.
    var caller: String? {
        let known = [call.caller?.agent, call.caller?.task].compactMap(\.self)
        return known.isEmpty ? nil : known.joined(separator: " · ")
    }

    /// A page to show for it.
    struct Shown: Equatable, Sendable {
        var page: Page
        var project: String?
        /// Where it is opened on this Mac; nil while there is no way to it.
        var address: URL?
    }

    var address: URL? { pages.first?.address }

    /// The page it is about, or all the versions of it to choose from.
    var pages: [Shown] {
        func shown(_ page: Page, _ project: String?, _ place: There?) -> Shown {
            let here = there == nil ? page : place?.localPort.map { Page(port: $0, connectHost: "localhost", path: page.path) }
            return Shown(page: page, project: project, address: here.flatMap(LivePage.address(of:)))
        }
        if call.versions.isEmpty { return call.page.map { [shown($0, call.project, there)] } ?? [] }
        return call.versions.enumerated().map { shown($1.page, $1.project, versionsThere[safe: $0]) }
    }
}

/// What macOS did with the notification of a call.
public enum Announcement: Sendable {
    case taken, notTaken
    /// It was not given one, because Yonda may not notify.
    case notAllowed

    /// Whether macOS took it, or nil if that no longer tells anything: once notifications are
    /// allowed, what they were refused for before is over.
    public func wasTaken(isAllowedNow: Bool) -> Bool? {
        switch self {
        case .taken: true
        case .notTaken: false
        case .notAllowed: isAllowedNow ? nil : false
        }
    }
}

/// Telling the person about calls when they are not looking at Yonda.
@MainActor
protocol CallNotices: AnyObject {
    func announce(_ asked: Asked)
    func takeBack(_ calls: [Asked.ID])
}

/// What agents are asking the person: those on this Mac, and those on the one it is
/// connected to. Here they are files that the agents' commands write, so this looks at them
/// once a second. The other Mac tells of its own.
@MainActor
@Observable
public final class Calls {
    /// The calls of the last week, the latest first.
    private(set) var all: [Asked] = []
    /// Those the person does not want to hear of for now.
    private(set) var putOff: Set<Asked.ID> = []
    /// Why calls cannot be read, if they cannot.
    private(set) var problem: String?
    /// Why the person gets no notification of a call, if they get none.
    var unannounced: String?
    /// What became of the notification of the latest call; nil while there was none.
    public internal(set) var announced: Announcement?
    /// The place whose call is to be shown, set when the person follows a notification.
    var wanted: CallPlace?
    /// Goes up when the main window is to be in front, and when it is to show all that there is.
    private(set) var mainOpens = 0
    private(set) var homeVisits = 0
    /// Why what the person said without a window did not arrive.
    var unsent: [Asked.ID: String] = [:]
    /// What the person began to write in a window that is closed.
    @ObservationIgnored var drafts: [CallPlace: String] = [:]
    /// What they began to say to a page, or to the places in it.
    struct Begun: Equatable {
        var words = ""
        var walk: Walk
    }
    @ObservationIgnored var begun: [Asked.ID: Begun] = [:]
    /// The place whose window the person is working in. Its calls appear there, unannounced.
    @ObservationIgnored var attended: CallPlace?
    /// That agents stopped or wait in their own conversations, which expects no answer here.
    let news: AgentNews

    @ObservationIgnored let desk: any CallDeskProtocol
    @ObservationIgnored private var servers: HostServers?
    @ObservationIgnored private(set) weak var session: Session?
    @ObservationIgnored private var here: [Asked] = []
    @ObservationIgnored private var elsewhere: [Asked] = []
    @ObservationIgnored private var notices: (any CallNotices)?
    @ObservationIgnored private var known: Set<Asked.ID> = []
    /// For a Mac that could not be told that the person said not now.
    @ObservationIgnored private var delays: [Asked.ID: Date] = [:]
    @ObservationIgnored private var watch: Task<Void, Never>?
    @ObservationIgnored private let now: () -> Date

    public convenience init() {
        self.init(desk: CallDesk.open(directory: nil), news: AgentNews(desk: NoticeDesk.open(directory: nil)))
        let system = SystemNotices(calls: self)
        notices = system
        news.notices = system
    }

    init(desk: any CallDeskProtocol, news: AgentNews? = nil, notices: (any CallNotices)? = nil, now: @escaping () -> Date = { Date() }) {
        self.desk = desk
        self.news = news ?? AgentNews(desk: nil)
        self.notices = notices
        self.now = now
    }

    /// The calls that need the person now, in the order they were made.
    var waiting: [Asked] { due.filter { !$0.onlyTells } }
    /// What agents only wanted the person to know, until they have seen it.
    var told: [Asked] { due.filter(\.onlyTells) }
    /// The calls the person put off, the next first.
    var later: [Asked] {
        all.filter { putOff.contains($0.id) }.sorted { ($0.later ?? .distantPast) < ($1.later ?? .distantPast) }
    }
    private var due: [Asked] { all.reversed().filter { $0.state == .waiting && !putOff.contains($0.id) } }

    /// What the window for `place` is about. For a page it is the call that has waited longest
    /// there or, when none waits, the latest one, so that the person sees what became of their
    /// answer. For a call without a page it is that one, or the one that took its place.
    func current(at place: CallPlace) -> Asked? {
        switch place.about {
        case .page:
            let there = all.filter { $0.place == place }
            return there.last { $0.state == .waiting && !putOff.contains($0.id) } ?? there.last { $0.state == .waiting } ?? there.first
        case .call(let number):
            let there = all.filter { $0.host == place.host && $0.call.page == nil }
            var found = there.first { $0.call.number == number }
            while case .replaced(let by) = found?.state, let next = there.first(where: { $0.call.number == by }), by > found!.call.number {
                found = next
            }
            return found
        }
    }

    public func start() {
        guard watch == nil else { return }
        watch = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.look()
                await self.news.look()
                try? await Task.sleep(for: .seconds(1), tolerance: .milliseconds(500))
            }
        }
    }

    /// Hears of the calls made on the Mac that `session` is connected to, and of what else its
    /// agents wait for.
    public func follow(_ session: Session) {
        self.session = session
        follow(session.servers) { [weak session] in session?.hostLabel ?? "" }
        news.follow(session)
    }

    func follow(_ servers: HostServers, label: @escaping () -> String) {
        self.servers = servers
        servers.onCalls = { [weak self] calls in
            let host = label()
            self?.elsewhere = calls.map {
                Asked(
                    host: host, call: $0.call, state: $0.state, later: $0.later.map(Date.init(seconds:)),
                    there: .init(standing: $0.standing, localPort: $0.localPort),
                    versionsThere: $0.versions.map { .init(standing: $0.standing, localPort: $0.localPort) })
            }
            self?.settle()
        }
    }

    func look() async {
        let desk = desk
        do {
            let found = try await Task.detached { try desk.progress() }.value
            if problem != nil { problem = nil }
            here = found.map { Asked(call: $0.call, state: $0.state, later: $0.later.map(Date.init(seconds:))) }
        } catch {
            problem = message(of: error)
        }
        settle()
    }

    private func settle() {
        let found = (here + elsewhere).map { asked in
            guard let delay = delays[asked.id] else { return asked }
            var asked = asked
            asked.later = max(asked.later ?? delay, delay)
            return asked
        }.sorted { $0.call.at > $1.call.at }
        if found != all { all = found }
        let now = now()
        let off = Set(all.filter { $0.state == .waiting && ($0.later ?? .distantPast) > now }.map(\.id))
        if off != putOff { putOff = off }
        let due = due
        for asked in due where known.insert(asked.id).inserted && asked.place != attended {
            notices?.announce(asked)
        }
        let over = known.subtracting(due.map(\.id))
        if !over.isEmpty {
            known.subtract(over)
            notices?.takeBack(Array(over))
        }
    }

    func answer(_ asked: Asked, with answer: Answer, picture: Data?) async throws {
        let number = asked.call.number
        if asked.host != nil {
            guard let servers else { throw YondaError.Failed(message: "not connected") }
            try await servers.answer(number, with: answer, picture: picture)
        } else {
            let desk = desk
            try await Task.detached { try desk.answer(number: number, answer: answer, picture: picture) }.value
            await look()
        }
        unsent[asked.id] = nil
    }

    /// Not now: the call stays, and the person is told of it again after so many seconds.
    func putOff(_ asked: Asked, for seconds: UInt64) async throws {
        let number = asked.call.number
        if asked.host != nil {
            // Yonda there may be too old to be told, or out of reach. This Mac remembers it.
            delays[asked.id] = now().addingTimeInterval(TimeInterval(seconds))
            settle()
            try? await servers?.putOff(number, for: seconds)
        } else {
            let desk = desk
            _ = try await Task.detached { try desk.putOff(number: number, seconds: seconds) }.value
            await look()
        }
    }

    /// The call a notification was about. The app may have been started by it, and hear of the
    /// calls of the other Mac only once it is connected.
    func find(_ id: Asked.ID, patience: Duration = .seconds(20)) async -> Asked? {
        let limit = ContinuousClock.now.advanced(by: patience)
        while true {
            if let found = all.first(where: { $0.id == id }) { return found }
            if ContinuousClock.now >= limit { return nil }
            await look()
            try? await Task.sleep(for: .milliseconds(250))
        }
    }

    /// Hands on what the person said in a notification. If it does not arrive they see so, with
    /// their words, in the window of the call.
    func hand(_ saying: Saying, to id: Asked.ID, at place: CallPlace, patience: Duration = .seconds(20)) async {
        do {
            guard let asked = await find(id, patience: patience) else {
                throw YondaError.Failed(message: String(localized: "The other Mac cannot be reached right now."))
            }
            try await answer(asked, with: saying.answer, picture: nil)
        } catch {
            unsent[id] = String(localized: "Your answer was not sent: \(message(of: error))")
            if let words = saying.words { drafts[place] = words }
            wanted = place
        }
    }

    func showHome() {
        homeVisits += 1
        mainOpens += 1
    }

    /// Opens the window an agent stopped or waits in: here, or on the other Mac.
    func follow(_ item: AgentNotice) async {
        let app = item.notice.app
        if item.host != nil, let app {
            // Once the person is with that window, they have seen it.
            session?.seek(.init(name: app.name, bundle: app.bundle, project: item.name))
            mainOpens += 1
        } else if item.host == nil, let place = Applications.find(bundle: app?.bundle, pid: app?.pid), (try? await Applications.open(place)) != nil {
            news.dismiss(item)
        } else {
            // Where it runs is not known. What it said is there to read.
            showHome()
        }
    }

    /// Opens the window an agent asks the person to do something in.
    func openWindow(of asked: Asked) async throws {
        guard let name = asked.call.window else { return }
        if asked.host != nil {
            session?.seek(.init(name: name))
            mainOpens += 1
        } else if let app = Applications.find(named: name) {
            try await Applications.open(app)
        } else {
            throw YondaError.Failed(message: String(localized: "There is no app called \(name) on this Mac."))
        }
    }

    /// Whether each of its pages is still there to try, in their order.
    func standings(of asked: Asked) async -> [Standing] {
        let desk = desk
        if let there = asked.there {
            let places = asked.call.versions.isEmpty ? [there] : asked.versionsThere
            return places.map { $0.standing == .same && $0.localPort == nil ? .gone : $0.standing }
        }
        return await Task.detached {
            asked.call.versions.isEmpty ? [desk.standing(call: asked.call)] : desk.standings(call: asked.call)
        }.value
    }
}
