import AppKit
import Foundation
import Observation
import YondaCore
import YondaSupport

/// The host's dev servers, each at an address on this Mac for as long as this is connected.
/// Needs nothing of the host but `ssh` and Yonda's command: no permission, no sharing. Lives
/// on the main thread.
@Observable
public final class HostServers {
    enum State: Equatable {
        case off
        /// At first, or again after the connection was lost.
        case connecting
        case connected
        case failed(ServerFailure)
    }

    private(set) var state = State.off
    @ObservationIgnored var onRecipient: ((Bool?) -> Void)?
    @ObservationIgnored private var lastInteraction: Date?
    @ObservationIgnored private lazy var identity: (String, String) = {
        let defaults = UserDefaults.standard
        let key = "notificationViewerID"
        let id = defaults.string(forKey: key) ?? UUID().uuidString
        defaults.set(id, forKey: key)
        return (id, String((Host.current().localizedName ?? "Mac").prefix(50)))
    }()

    func interacted() { lastInteraction = Date() }

    /// Only elapsed time, never the input or the name of the application being used.
    @ObservationIgnored var acceptsAlerts = true

    func reportActivity() {
        // Standalone viewers can mirror servers but do not run the notification desk.
        guard onRecipient != nil, let mirror else { return }
        let idle = [CGEventType.keyDown, .mouseMoved, .leftMouseDown, .rightMouseDown, .scrollWheel]
            .map { CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) }.min() ?? 0
        let (device, label) = identity
        mirror.reportActivity(activity: ViewerActivity(
            device: device, label: label, available: acceptsAlerts && !screenIsLocked(),
            idle: UInt64(min(86400, max(0, idle))),
            interaction: lastInteraction.map { UInt64(min(86400, max(0, -$0.timeIntervalSinceNow))) }))
    }
    /// Why the last attempt to reach the host failed, while it is tried again.
    private(set) var unreached: ServerFailure?
    private(set) var hostname: String?
    /// Nil until the host has said what is running, which may be nothing. While it cannot be
    /// reached this is what it said last.
    public private(set) var running: [DevServer]? {
        didSet { onServing?(running) }
    }
    /// Told what is running each time the host says it, or nil once that is not known.
    @ObservationIgnored var onServing: (([DevServer]?) -> Void)?
    /// Called when the host has answered, at first and each time again.
    @ObservationIgnored var onConnected: (() -> Void)?
    /// Lasts from the loss of the connection until the host has said again what is running.
    let outage = Outage()
    /// Called when the connection has ended and is not made again.
    @ObservationIgnored var onEnded: (() -> Void)?
    /// Told what agents on the host ask, and whether their pages are out of reach, whenever
    /// either changes.
    @ObservationIgnored var onCalls: ((_ calls: [HostCall], _ areOutOfReach: Bool) -> Void)?
    /// Told which agents on the host stopped or wait in their conversations, whenever that
    /// changes. All of them each time.
    @ObservationIgnored var onNotices: (([Notice]) -> Void)?
    @ObservationIgnored private var notices: [Notice] = [] {
        didSet { if notices != oldValue { onNotices?(notices) } }
    }
    @ObservationIgnored private var calls = (all: [HostCall](), areOutOfReach: false) {
        didSet { if calls != oldValue { onCalls?(calls.all, calls.areOutOfReach) } }
    }
    /// For how many seconds after what is running the calls are waited for: a host that has none
    /// says nothing of them.
    @ObservationIgnored var waitsForCalls = 5.0

    @ObservationIgnored private var mirror: (any ServerMirrorProtocol)?
    @ObservationIgnored private var observer: Observer?
    /// Starting waits for the stop before it: ssh lets go of a host's socket only at its end.
    @ObservationIgnored private let work = DispatchQueue(label: "yonda.viewer.servers", qos: .userInitiated)
    @ObservationIgnored private let start: Start

    typealias Start = @Sendable (_ host: String, _ sshArgs: [String], _ remoteYonda: String?, _ isKnown: Bool, _ observer: any ServerObserver) throws -> any ServerMirrorProtocol

    init(start: @escaping Start = { try ServerMirror.start(host: $0, sshArgs: $1, remoteYonda: $2, known: $3, observer: $4) }) {
        self.start = start
    }

    /// One that `isKnown` was reached before, and is tried again until it answers.
    func connect(host: String, sshArgs: [String], remoteYonda: String?, isKnown: Bool = false) {
        disconnect()
        let observer = Observer(servers: self)
        self.observer = observer
        state = .connecting
        work.async { [start] in
            let result = Result { try start(host, sshArgs, remoteYonda, isKnown, observer) }
            DispatchQueue.main.async { self.started(result, for: observer) }
        }
    }

    private func started(_ result: Result<any ServerMirrorProtocol, Error>, for observer: Observer) {
        guard observer === self.observer else {
            // Given up on while it was being started.
            if case .success(let mirror) = result { work.async { mirror.stop() } }
            return
        }
        switch result {
        case .success(let mirror):
            self.mirror = mirror
            reportActivity()
        case .failure(let error): ended(problem: ServerFailure(trouble: .other, said: message(of: error)))
        }
    }

    /// `andWait` when this process is about to end, which would leave ssh behind.
    func disconnect(andWait: Bool = false) {
        observer?.servers = nil
        observer = nil
        state = .off
        lastInteraction = nil
        unreached = nil
        hostname = nil
        forget()
        guard let mirror else { return }
        self.mirror = nil
        if andWait { work.sync { mirror.stop() } } else { work.async { mirror.stop() } }
    }

    func picture(_ number: UInt32) async throws -> Data {
        guard let mirror, state == .connected else {
            throw YondaError.Failed(message: String(localized: "The other Mac cannot be reached right now."))
        }
        return try await Task.detached { try mirror.picture(number: number) }.value
    }

    /// Hands an answer over to the host, for the agent that called.
    func answer(_ number: UInt32, with answer: Answer, picture: Data?) async throws {
        guard let mirror, state == .connected else {
            throw YondaError.Failed(message: String(localized: "The other Mac cannot be reached right now."))
        }
        try await Task.detached { try mirror.answer(number: number, answer: answer, picture: picture) }.value
    }

    /// The person says not now to an agent on the host.
    func putOff(_ number: UInt32, for seconds: UInt64) async throws {
        guard let mirror, state == .connected else {
            throw YondaError.Failed(message: String(localized: "The other Mac cannot be reached right now."))
        }
        try await Task.detached { try mirror.putOff(number: number, seconds: seconds) }.value
    }

    /// Stops a server of the host, the very process that was seen. Takes up to about seven
    /// seconds. Any other error than `NotReached` leaves open what came of it.
    func stop(_ server: DevServer, forced: Bool) async throws -> Stopped {
        guard let mirror, state == .connected, let started = server.started else { throw Deeds.NotReached() }
        return try await Self.waiting { try mirror.stopServer(port: server.port, pid: server.pid, started: started, forced: forced) }
    }

    /// Waits for what blocks, on a thread that nothing else needs.
    static func waiting<Value: Sendable>(for work: @escaping @Sendable () throws -> Value) async throws -> Value {
        try await withCheckedThrowingContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async { done.resume(with: Result(catching: work)) }
        }
    }

    fileprivate func connected(hostname: String?) {
        self.hostname = hostname
        unreached = nil
        state = .connected
        onConnected?()
    }

    fileprivate func serving(_ servers: [DevServer]) {
        outage.end()
        running = servers
        guard calls.areOutOfReach else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + waitsForCalls) { [weak self] in
            if let self, calls.areOutOfReach, !outage.isOn { calls = ([], false) }
        }
    }

    fileprivate func calling(_ calls: [HostCall]) { self.calls = (calls, false) }

    /// They stand while the connection is interrupted: a moment without a network is no news.
    fileprivate func noticing(_ notices: [Notice]) { self.notices = notices }

    /// Nobody has said that anything stopped, so all of it stands.
    fileprivate func interrupted() {
        onRecipient?(nil)
        state = .connecting
        // Without a list there is nothing to stand.
        if running != nil { outage.begin() }
        // They still wait, and there is no way to their pages.
        let cut = calls.all.map { HostCall(
                call: $0.call, state: $0.state, later: $0.later, standing: $0.standing, localPort: nil,
                versions: $0.versions.map { VersionPlace(standing: $0.standing, localPort: nil) }) }
        calls = (cut, true)
    }

    fileprivate func unreached(_ problem: ServerFailure) { unreached = problem }

    private func forget() {
        outage.end()
        running = nil
        calls = ([], false)
        notices = []
    }

    fileprivate func ended(problem: ServerFailure?) {
        mirror = nil
        observer = nil
        unreached = nil
        forget()
        state = problem.map(State.failed) ?? .off
        onEnded?()
    }

    /// Passes on, in order and on the main thread, what the mirror says on its own.
    private final class Observer: ServerObserver, @unchecked Sendable {
        /// Read and written on the main thread only.
        weak var servers: HostServers?

        init(servers: HostServers) { self.servers = servers }

        private func onMain(_ update: @escaping (HostServers) -> Void) {
            DispatchQueue.main.async { if let servers = self.servers { update(servers) } }
        }

        func connected(hostname: String?) { onMain { $0.connected(hostname: hostname) } }
        func serving(servers: [DevServer]) { onMain { $0.serving(servers) } }
        func calling(calls: [HostCall]) { onMain { $0.calling(calls) } }
        func recipient(selected: Bool?) { onMain { $0.onRecipient?(selected) } }
        func noticing(notices: [Notice]) { onMain { $0.noticing(notices) } }
        func interrupted() { onMain { $0.interrupted() } }
        func unreached(problem: ServerFailure) { onMain { $0.unreached(problem) } }
        func ended(problem: ServerFailure?) { onMain { $0.ended(problem: problem) } }
    }
}

extension DevServer {
    /// Where a browser on this Mac finds it.
    var address: URL? {
        localPort.flatMap { URL(string: "http://localhost:\($0)") }
    }
}
