import Foundation
import Testing
import YondaCore
@testable import YondaHostKit
@testable import Yonda
@testable import YondaViewerKit

@MainActor
struct ConditionTests {
    /// The two halves may use no code of each other, and this has both.
    @Test func whatTheHostGivesAsAReasonIsKnownToTheViewer() {
        for obstacle in WindowDeeds.Obstacle.allCases {
            #expect(Deeds.reason(obstacle.rawValue) != nil, "\(obstacle)")
        }
    }

    /// What the file says once `key` is `value`, or whatever it says in the end.
    private func said(in state: URL, until key: String, is value: String?) async throws -> [String: Any]? {
        let file = state.appending(path: "running/\(ProcessInfo.processInfo.processIdentifier).json")
        var said: [String: Any]?
        for _ in 0..<300 {
            said = (try? Data(contentsOf: file)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
            if let said, said[key].map({ "\($0)" }) == value { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        return said
    }

    @Test func itSaysHowThingsStandWheneverTheyChangeAndNothingAfterQuitting() async throws {
        let state = FileManager.default.temporaryDirectory.appending(path: "yonda-condition-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: state) }
        let socket = "/tmp/yonda-test-\(UUID().uuidString).sock"
        let other = HostService(source: .testPattern, socketPath: socket)
        let sharing = HostService(source: .testPattern, socketPath: socket)
        defer { other.stop(); sharing.stop() }
        let calls = Calls(desk: CallDesk.open(directory: state.path))
        let condition = Condition(sharing: sharing, calls: calls, report: .opened(directory: state.path))

        condition.start()
        let first = try #require(try await said(in: state, until: "sharing", is: "off"))
        #expect(first["sharing"] as? String == "off")
        #expect(first["seesScreen"] as? Bool == sharing.canSeeScreen)
        #expect(first["controls"] as? Bool == sharing.canControl)
        // Not an application in a bundle, so there is nothing to say of notifications.
        #expect(first["notices"] == nil && first["banner"] == nil && first["announced"] == nil)

        sharing.start()
        #expect(try await said(in: state, until: "sharing", is: "on")?["sharing"] as? String == "on")
        sharing.stop()
        other.start()
        sharing.start()
        #expect(try await said(in: state, until: "sharing", is: "failed")?["sharing"] as? String == "failed")
        calls.announced = .notAllowed
        #expect(try await said(in: state, until: "announced", is: "0")?["announced"] as? Bool == false)

        condition.withdraw()
        sharing.stop()
        try await Task.sleep(for: .milliseconds(100))
        #expect(try FileManager.default.contentsOfDirectory(atPath: state.appending(path: "running").path).isEmpty)
    }
}
