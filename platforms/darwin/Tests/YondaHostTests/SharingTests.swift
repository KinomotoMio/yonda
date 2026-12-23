import Foundation
import Testing
import YondaHostKit

@MainActor
@Suite struct SharingTests {
    @Test func aSecondServiceCannotReplaceTheFirst() {
        let path = "/tmp/yonda-test-\(UUID().uuidString).sock"
        let first = HostService(source: .testPattern, socketPath: path)
        let second = HostService(source: .testPattern, socketPath: path)
        defer { first.stop(); second.stop() }

        first.start()
        first.start()
        #expect(first.isSharing)
        #expect(first.socketPath == path)
        #expect(first.problem == nil)
        second.start()
        #expect(!second.isSharing)
        #expect(second.socketPath == nil)
        #expect(second.problem != nil)
        #expect(first.isSharing)

        first.stop()
        #expect(!first.isSharing)
        #expect(first.socketPath == nil)
        second.start()
        #expect(second.isSharing)
        #expect(second.problem == nil)
        second.stop()
        #expect(!FileManager.default.fileExists(atPath: path))
    }

    @Test func switchedOffItNoLongerSaysWhyItFailed() {
        let path = "/tmp/yonda-test-\(UUID().uuidString).sock"
        let first = HostService(source: .testPattern, socketPath: path)
        let second = HostService(source: .testPattern, socketPath: path)
        defer { first.stop() }

        first.start()
        second.start()
        #expect(second.problem != nil)
        second.stop()
        #expect(second.problem == nil)
        #expect(first.isSharing)
    }
}
