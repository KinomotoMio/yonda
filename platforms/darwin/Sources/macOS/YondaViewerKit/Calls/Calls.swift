import Foundation
import Observation
import YondaCore
import YondaSupport

/// Telling the person about calls when they are not looking at Yonda.
@MainActor
protocol CallNotices: AnyObject {
    func announce(_ call: Call)
    func takeBack(_ numbers: [UInt32])
}

/// What agents on this machine are asking the person. They are files that the agents'
/// commands write, so this looks at them once a second and says what changed.
@MainActor
@Observable
public final class Calls {
    /// The calls of the last week, the latest first.
    private(set) var all: [CallProgress] = []
    /// Why calls cannot be read, if they cannot.
    private(set) var problem: String?
    /// Why the person gets no notification of a call, if they get none.
    var unannounced: String?
    /// The port whose call is to be shown, set when the person follows a notification.
    var wanted: UInt16?
    /// The port whose window the person is working in. Its calls appear there, unannounced.
    @ObservationIgnored var attended: UInt16?

    @ObservationIgnored let desk: any CallDeskProtocol
    @ObservationIgnored private var notices: (any CallNotices)?
    @ObservationIgnored private var announced: Set<UInt32> = []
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
    var waiting: [Call] {
        all.reversed().filter { $0.state == .waiting }.map(\.call)
    }

    /// What the window for `port` is about: the call that has waited longest there or, when
    /// none waits, the latest one, so that the person sees what became of their answer.
    func current(at port: UInt16) -> CallProgress? {
        let here = all.filter { $0.call.page.port == port }
        return here.last { $0.state == .waiting } ?? here.first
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

    func look() async {
        let desk = desk
        do {
            let found = try await Task.detached { try desk.progress() }.value
            problem = nil
            if found != all { all = found }
        } catch {
            problem = message(of: error)
            return
        }
        let waiting = waiting
        for call in waiting where announced.insert(call.number).inserted && call.page.port != attended {
            notices?.announce(call)
        }
        let over = announced.subtracting(waiting.map(\.number))
        if !over.isEmpty {
            announced.subtract(over)
            notices?.takeBack(Array(over))
        }
    }

    func answer(_ call: Call, with answer: Answer, picture: Data?) async throws {
        let desk = desk
        try await Task.detached { try desk.answer(number: call.number, answer: answer, picture: picture) }.value
        await look()
    }

    func standing(of call: Call) async -> Standing {
        let desk = desk
        return await Task.detached { desk.standing(call: call) }.value
    }
}
