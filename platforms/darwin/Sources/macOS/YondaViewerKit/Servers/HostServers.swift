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
        case failed(String)
    }

    private(set) var state = State.off
    private(set) var hostname: String?
    /// Nil until the host has said what is running, which may be nothing.
    public private(set) var running: [DevServer]?
    /// Called when the host has answered, at first and each time again.
    @ObservationIgnored var onConnected: (() -> Void)?

    @ObservationIgnored private var mirror: (any ServerMirrorProtocol)?
    @ObservationIgnored private var observer: Observer?
    /// Starting waits for the stop before it: ssh lets go of a host's socket only at its end.
    @ObservationIgnored private let work = DispatchQueue(label: "yonda.viewer.servers", qos: .userInitiated)
    @ObservationIgnored private let start: Start

    typealias Start = @Sendable (_ host: String, _ sshArgs: [String], _ remoteYonda: String?, _ observer: any ServerObserver) throws -> any ServerMirrorProtocol

    init(start: @escaping Start = { try ServerMirror.start(host: $0, sshArgs: $1, remoteYonda: $2, observer: $3) }) {
        self.start = start
    }

    func connect(host: String, sshArgs: [String], remoteYonda: String?) {
        disconnect()
        let observer = Observer(servers: self)
        self.observer = observer
        state = .connecting
        work.async { [start] in
            let result = Result { try start(host, sshArgs, remoteYonda, observer) }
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
        case .success(let mirror): self.mirror = mirror
        case .failure(let error): ended(problem: message(of: error))
        }
    }

    /// `andWait` when this process is about to end, which would leave ssh behind.
    func disconnect(andWait: Bool = false) {
        observer?.servers = nil
        observer = nil
        state = .off
        hostname = nil
        running = nil
        guard let mirror else { return }
        self.mirror = nil
        if andWait { work.sync { mirror.stop() } } else { work.async { mirror.stop() } }
    }

    fileprivate func connected(hostname: String?) {
        self.hostname = hostname
        state = .connected
        onConnected?()
    }

    fileprivate func serving(_ servers: [DevServer]) { running = servers }

    fileprivate func interrupted() {
        state = .connecting
        running = nil
    }

    fileprivate func ended(problem: String?) {
        mirror = nil
        observer = nil
        running = nil
        state = problem.map(State.failed) ?? .off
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
        func interrupted() { onMain { $0.interrupted() } }
        func ended(problem: String?) { onMain { $0.ended(problem: problem) } }
    }
}

extension DevServer {
    /// Where a browser on this Mac finds it.
    var address: URL? {
        localPort.flatMap { URL(string: "http://localhost:\($0)") }
    }
}
