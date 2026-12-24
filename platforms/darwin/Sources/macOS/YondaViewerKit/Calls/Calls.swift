import Foundation
import Observation
import YondaCore
import YondaSupport

/// Where the page of a call is served. Each has a window of its own.
struct CallPlace: Hashable, Codable, Sendable {
    /// The Mac it is served on, if that is another one.
    var host: String?
    var port: UInt16
}

/// A call as the person has it before them.
struct Asked: Equatable, Identifiable, Sendable {
    /// The Mac it was made on, if that is another one.
    var host: String?
    var call: Call
    var state: CallState
    /// For a call made elsewhere, what is known of its page there and where it is here.
    var there: There?

    struct There: Equatable, Sendable {
        var standing: Standing
        var localPort: UInt16?
    }

    var id: String { "\(host ?? "")/\(call.number)" }
    /// Zero for a call without a page, which is not shown yet.
    var port: UInt16 { call.page?.port ?? 0 }
    var place: CallPlace { CallPlace(host: host, port: port) }
    /// What to call it by, briefly.
    var project: String { call.project ?? "localhost:\(port)" }
    /// Who is asking and what for, as far as they said.
    var caller: String? {
        let known = [call.caller?.agent, call.caller?.task].compactMap(\.self)
        return known.isEmpty ? nil : known.joined(separator: " · ")
    }

    /// Where the page is opened on this Mac; nil while there is no way to it.
    var address: URL? {
        guard let page = call.page else { return nil }
        guard let there else { return LivePage.address(of: page) }
        return there.localPort.flatMap { LivePage.address(of: Page(port: $0, connectHost: "localhost", path: page.path)) }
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
    /// Why calls cannot be read, if they cannot.
    private(set) var problem: String?
    /// Why the person gets no notification of a call, if they get none.
    var unannounced: String?
    /// What became of the notification of the latest call; nil while there was none.
    public internal(set) var announced: Announcement?
    /// The place whose call is to be shown, set when the person follows a notification.
    var wanted: CallPlace?
    /// The place whose window the person is working in. Its calls appear there, unannounced.
    @ObservationIgnored var attended: CallPlace?

    @ObservationIgnored let desk: any CallDeskProtocol
    @ObservationIgnored private var servers: HostServers?
    @ObservationIgnored private var here: [Asked] = []
    @ObservationIgnored private var elsewhere: [Asked] = []
    @ObservationIgnored private var notices: (any CallNotices)?
    @ObservationIgnored private var known: Set<Asked.ID> = []
    @ObservationIgnored private var watch: Task<Void, Never>?

    public convenience init() {
        self.init(desk: CallDesk.open(directory: nil))
        notices = SystemNotices(calls: self)
    }

    init(desk: any CallDeskProtocol, notices: (any CallNotices)? = nil) {
        self.desk = desk
        self.notices = notices
    }

    /// The calls nobody has answered, in the order they were made.
    var waiting: [Asked] {
        all.reversed().filter { $0.state == .waiting }
    }

    /// What the window for `place` is about: the call that has waited longest there or, when
    /// none waits, the latest one, so that the person sees what became of their answer.
    func current(at place: CallPlace) -> Asked? {
        let there = all.filter { $0.place == place }
        return there.last { $0.state == .waiting } ?? there.first
    }

    public func start() {
        guard watch == nil else { return }
        watch = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.look()
                try? await Task.sleep(for: .seconds(1), tolerance: .milliseconds(500))
            }
        }
    }

    /// Hears of the calls made on the Mac that `session` is connected to.
    public func follow(_ session: Session) {
        follow(session.servers) { [weak session] in session?.hostLabel ?? "" }
    }

    func follow(_ servers: HostServers, label: @escaping () -> String) {
        self.servers = servers
        servers.onCalls = { [weak self] calls in
            let host = label()
            self?.elsewhere = calls.filter { $0.call.page != nil }.map {
                Asked(host: host, call: $0.call, state: $0.state, there: .init(standing: $0.standing, localPort: $0.localPort))
            }
            self?.settle()
        }
    }

    func look() async {
        let desk = desk
        do {
            let found = try await Task.detached { try desk.progress() }.value
            problem = nil
            here = found.filter { $0.call.page != nil }.map { Asked(call: $0.call, state: $0.state) }
            settle()
        } catch {
            problem = message(of: error)
        }
    }

    private func settle() {
        let found = (here + elsewhere).sorted { $0.call.at > $1.call.at }
        if found != all { all = found }
        let waiting = waiting
        for asked in waiting where known.insert(asked.id).inserted && asked.place != attended {
            notices?.announce(asked)
        }
        let over = known.subtracting(waiting.map(\.id))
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
    }

    func standing(of asked: Asked) async -> Standing {
        if let there = asked.there { return there.standing == .same && there.localPort == nil ? .gone : there.standing }
        let desk = desk
        return await Task.detached { desk.standing(call: asked.call) }.value
    }
}
