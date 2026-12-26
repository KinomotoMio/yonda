import Foundation
import Observation
import YondaCore
import YondaSupport

/// What a call's window is for. Calls to one port in a conversation share a window, and a call without a page
/// has one to itself.
struct CallPlace: Hashable, Codable, Sendable {
    enum About: Hashable, Codable, Sendable {
        /// The port its page is served on.
        case page(UInt16)
        /// The number of the call.
        case call(UInt32)
        /// A shared still opens in the same sized window as a page, even from a notification.
        case picture(UInt32)
    }

    /// The Mac it was made on, if that is another one.
    var host: String?
    var about: About

    var agent: String?
    var session: String?

    init(host: String? = nil, port: UInt16, agent: String? = nil, session: String? = nil) {
        (self.host, about, self.agent, self.session) = (host, .page(port), agent, session)
    }
    init(host: String? = nil, number: UInt32, picture: Bool = false) {
        (self.host, about) = (host, picture ? .picture(number) : .call(number))
    }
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
        /// As that Mac said last.
        var standing: Standing
        var localPort: UInt16?
        /// That Mac cannot be reached, so there is no way to the page for now.
        var isOutOfReach = false
    }

    var isOutOfReach: Bool { there?.isOutOfReach ?? false }

    var id: String { "\(host ?? "")/\(call.number)" }
    /// Nil for a call without a page.
    var port: UInt16? { call.page?.port }
    var place: CallPlace {
        guard let port else { return CallPlace(host: host, number: call.number, picture: call.onPicture != nil) }
        return CallPlace(host: host, port: port, agent: call.caller?.agent, session: call.caller?.session)
    }
    /// It only tells something. Nobody waits for an answer.
    var onlyTells: Bool { call.wants == .nothing }
    /// What to call it by, briefly.
    var project: String {
        call.project ?? port.map { "localhost:\($0)" } ?? call.caller?.agent ?? String(localized: "The agent")
    }
    var agent: String { call.caller?.agent ?? String(localized: "The agent") }
    /// The same within a sentence.
    var agentWithin: String { call.caller?.agent ?? String(localized: "the agent") }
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

    /// Whether an agent that makes this call no longer waits for an answer to `other`: it asks
    /// about the same page again.
    func isAgain(_ other: Asked) -> Bool {
        guard let page = call.page, let before = other.call.page else { return false }
        return place == other.place && call.number > other.call.number && page.path == before.path
    }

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
    private(set) var wanted: CallPlace?
    /// Of the calls about one page, the one the person followed: it is shown though another has
    /// waited longer.
    private var picked: [CallPlace: Asked.ID] = [:]
    /// Goes up when the main window is to be in front, and when it is to show all that there is.
    private(set) var mainOpens = 0
    private(set) var homeVisits = 0
    /// Why what the person said without a window did not arrive.
    var unsent: [Asked.ID: String] = [:]
    /// What the person began to write in a window that is closed.
    @ObservationIgnored var drafts: [CallPlace: String] = [:]
    /// A failed notification reply belongs only to the question it answered.
    @ObservationIgnored var pageReplies: [Asked.ID: String] = [:]
    /// What they began to say to a page, or to the places in it.
    struct Begun: Equatable {
        var asked: Asked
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
    /// Only the full app composes local capture with the viewer.
    @ObservationIgnored package var localWindows: (@MainActor (String) async throws -> [WindowSource])?
    /// A preview outlives its source toolbar if the stream goes away. Only an opaque
    /// identifier is given to the window system, never the captured pixels.
    var previews: [UUID: WindowPreview] = [:]
    @ObservationIgnored private var here: [Asked] = []
    @ObservationIgnored private var elsewhere: [Asked] = []
    @ObservationIgnored private var notices: (any CallNotices)?
    @ObservationIgnored private var known: Set<Asked.ID> = []
    @ObservationIgnored private var announcedHere: Set<Asked.ID> = []
    @ObservationIgnored private var local = true
    @ObservationIgnored private var remote: Bool? = true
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
            if let id = picked[place], let asked = there.first(where: { $0.id == id }), asked.state == .waiting { return asked }
            return there.last { $0.state == .waiting && !putOff.contains($0.id) } ?? there.last { $0.state == .waiting } ?? there.first
        case .call(let number), .picture(let number):
            let there = all.filter { $0.host == place.host && $0.call.page == nil }
            var found = there.first { $0.call.number == number }
            while case .replaced(let by) = found?.state, let next = there.first(where: { $0.call.number == by }), by > found!.call.number {
                found = next
            }
            return found
        }
    }

    /// Opens the window of a call, with that call in it.
    func show(_ asked: Asked) { show(asked.id, at: asked.place) }

    /// The same for one that may not have been heard of yet.
    func show(_ id: Asked.ID, at place: CallPlace) {
        if case .page = place.about { picked[place] = id }
        wanted = place
    }

    /// Whoever opens the window takes the wish with them.
    func takeWanted() -> CallPlace? {
        defer { wanted = nil }
        return wanted
    }

    /// What the person has begun to say to a call, or had to the one it replaces.
    func begun(for asked: Asked) -> Begun? {
        if let own = begun[asked.id] { return own }
        guard let before = replaced(by: asked) else { return nil }
        let walk = Walk(asked.call)
        let isSameWalk = before.asked.call.marks == asked.call.marks && before.walk.asksEach == walk.asksEach
        return Begun(asked: asked, words: before.words, walk: isSameWalk ? before.walk : walk)
    }

    /// Keeps that with the call it now belongs to. Whether there was any.
    func adopt(_ asked: Asked) -> Bool {
        guard begun[asked.id] == nil, let mine = begun(for: asked) else { return false }
        begun = begun.filter { !asked.isAgain($0.value.asked) || isWaiting($0.key) }
        begun[asked.id] = mine
        return true
    }

    private func replaced(by asked: Asked) -> Begun? {
        begun.values.filter { asked.isAgain($0.asked) && !isWaiting($0.asked.id) }.max { $0.asked.call.number < $1.asked.call.number }
    }

    private func isWaiting(_ id: Asked.ID) -> Bool { all.contains { $0.id == id && $0.state == .waiting } }

    package func setAlertsAllowed(_ allowed: Bool) {
        servers?.acceptsAlerts = allowed
    }

    public func start() {
        guard watch == nil else { return }
        watch = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                self.servers?.reportActivity()
                self.select(local: await Task.detached { notifyHere() }.value, remote: self.remote)
                await self.look()
                await self.news.look()
                try? await Task.sleep(for: .seconds(1), tolerance: .milliseconds(500))
            }
        }
    }

    /// Whether the other Mac cannot be reached for long enough to be spoken of.
    var isMissed: Bool { servers?.outage.isMissed ?? false }

    /// Hears of the calls made on the Mac that `session` is connected to, and of what else its
    /// agents wait for.
    public func follow(_ session: Session) {
        self.session = session
        follow(session.servers) { [weak session] in session?.hostLabel ?? "" }
        news.follow(session)
    }

    func follow(_ servers: HostServers, label: @escaping () -> String) {
        self.servers = servers
        servers.onRecipient = { [weak self] selected in
            guard let self else { return }
            self.select(local: self.local, remote: selected)
        }
        servers.onCalls = { [weak self] calls, areOutOfReach in
            let host = label()
            self?.elsewhere = calls.map {
                Asked(
                    host: host, call: $0.call, state: $0.state, later: $0.later.map(Date.init(seconds:)),
                    there: .init(standing: $0.standing, localPort: $0.localPort, isOutOfReach: areOutOfReach),
                    versionsThere: $0.versions.map { .init(standing: $0.standing, localPort: $0.localPort, isOutOfReach: areOutOfReach) })
            }
            self?.settle()
        }
    }

    func select(local: Bool, remote: Bool?) {
        guard self.local != local || self.remote != remote else { return }
        self.local = local
        self.remote = remote
        news.select(local: local, remote: remote)
        settle()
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
        let before = all
        if found != all { all = found }
        // What they had begun to say goes with a question that was taken back or answered.
        for asked in all where begun[asked.id] != nil {
            if [.answered, .taken, .withdrawn].contains(asked.state) { begun[asked.id] = nil }
        }
        // Asked again about its page, the call the person followed goes on as the new one.
        for (place, id) in picked where !isWaiting(id) {
            guard let old = before.first(where: { $0.id == id }) else { continue }
            picked[place] = all.first { $0.state == .waiting && $0.isAgain(old) }?.id
        }
        let now = now()
        let off = Set(all.filter { $0.state == .waiting && ($0.later ?? .distantPast) > now }.map(\.id))
        if off != putOff { putOff = off }
        // Every window can answer. Only the selected device asks macOS for a banner.
        // Moving back to a device does not ring it twice for the same question.
        let due = due
        known.formIntersection(due.map(\.id))
        let audible = due.filter { $0.host == nil ? local : remote == true }
        for asked in audible where known.insert(asked.id).inserted && asked.place != attended {
            announcedHere.insert(asked.id)
            notices?.announce(asked)
        }
        let over = announcedHere.subtracting(audible.map(\.id))
        if !over.isEmpty {
            announcedHere.subtract(over)
            notices?.takeBack(Array(over))
        }
    }

    /// A call list carries a reference. Only opening its window fetches the bytes.
    func picture(for asked: Asked) async throws -> Data {
        let number = asked.call.number
        if asked.host != nil {
            guard let servers, session?.hostLabel == asked.host else {
                throw YondaError.Failed(message: String(localized: "The other Mac cannot be reached right now."))
            }
            return try await servers.picture(number)
        }
        let desk = desk
        return try await Task.detached { try desk.picture(number: number) }.value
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
        pageReplies[asked.id] = nil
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
            if let words = saying.words {
                if case .page = place.about { pageReplies[id] = words } else { drafts[place] = words }
            }
            show(id, at: place)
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
            if session?.seek(.init(name: app.name, bundle: app.bundle, project: item.name)) != false { mainOpens += 1 }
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
            if session?.seek(.init(name: name)) != false { mainOpens += 1 }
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
            return places.map { $0.standing == .same && $0.localPort == nil && !$0.isOutOfReach ? .gone : $0.standing }
        }
        return await Task.detached {
            asked.call.versions.isEmpty ? [desk.standing(call: asked.call)] : desk.standings(call: asked.call)
        }.value
    }
}
