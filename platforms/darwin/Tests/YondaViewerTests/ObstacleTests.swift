import AppKit
import SwiftUI
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// What is said when the other Mac cannot be had, and what is offered to do about it.
@MainActor
@Suite struct ObstacleTests {
    private func obstacle(_ cause: Obstacle.Cause, name: String = "studio", said: String = "") -> Obstacle {
        Obstacle(cause: cause, name: name, address: name, said: said)
    }

    @Test func eachCauseHasASentenceOfItsOwnInBothLanguages() throws {
        let package = URL(filePath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let chinese = try #require(NSDictionary(contentsOf: package.appending(path: "Localization/zh-Hans.lproj/Localizable.strings")) as? [String: String])
        // With the placeholder for a name the sentence is its own key.
        let all = Obstacle.Cause.allCases.map { obstacle($0, name: "%@") }
        for one in all {
            for phrase in [one.words, one.instructions, one.warning].compactMap(\.self) {
                #expect(chinese[phrase]?.isEmpty == false, "\(phrase)")
            }
        }
        // To whoever is asked to trust it a changed key looks like a new one. Only the advice differs.
        #expect(Set(all.map(\.words)).count == all.count - 1)
    }

    /// As the settings there call it, which is also how Yonda's own say it.
    @Test func aPermissionIsCalledWhatItIsCalledThere() throws {
        let package = URL(filePath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let chinese = try #require(NSDictionary(contentsOf: package.appending(path: "Localization/zh-Hans.lproj/Localizable.strings")) as? [String: String])
        for (cause, name) in [(Obstacle.Cause.noScreen, "Screen & System Audio Recording"), (.noControl, "Accessibility")] {
            let words = obstacle(cause, name: "%@").words
            #expect(words.contains(name))
            #expect(chinese[words]?.contains(try #require(chinese[name])) == true)
        }
    }

    @Test func whatIsOfferedFitsTheCause() {
        for (cause, remedy): (Obstacle.Cause, Obstacle.Remedy) in [
            (.noSuchName, .rename), (.unreachable, .tryAgain), (.refused, .tryAgain), (.wayBlocked, .tryAgain), (.needsAnswer, .showHow),
            (.hostKey, .showHow), (.hostKeyChanged, .showHow), (.notInstalled, .showHow), (.alreadyConnected, .tryAgain), (.notSharing, .tryAgain),
            (.noControl, .none), (.noScreen, .none), (.other, .tryAgain),
        ] {
            #expect(obstacle(cause).remedy == remedy)
            #expect((obstacle(cause).instructions != nil) == (remedy == .showHow))
            #expect((obstacle(cause).warning != nil) == (cause == .hostKeyChanged))
        }
        #expect(Obstacle.cause(of: "somethingNew") == nil)
    }

    @Test func whatIsCopiedIsOneCommandWhateverTheNameIs() {
        #expect(obstacle(.hostKey, name: "ann@10.0.0.9").command == "ssh ann@10.0.0.9")
        #expect(obstacle(.hostKey, name: "a b; rm x").command == "ssh 'a b; rm x'")
        #expect(obstacle(.hostKey, name: "it's").command == #"ssh 'it'\''s'"#)
        // The other only tells whether it works, and asks for the password that is in the way.
        #expect(obstacle(.needsAnswer, name: "ann@10.0.0.9").command == "ssh-copy-id ann@10.0.0.9")
        #expect(obstacle(.needsAnswer, name: "a b; rm x").command == "ssh-copy-id 'a b; rm x'")
        #expect(obstacle(.notInstalled).command == "ssh studio 'curl -fsSL https://yonda.dev/install | bash -s -- --app'")
    }

    /// A row in the narrowest window, in which nothing may be cut off.
    @Test func eachRowFitsANarrowWindow() {
        for cause in Obstacle.Cause.allCases {
            let row = ObstacleRow(obstacle: obstacle(cause, name: "studio-in-the-back-room", said: "ssh: it did not work"), tryAgain: {})
            let size = NSHostingController(rootView: row).sizeThatFits(in: CGSize(width: 460 - 76, height: 1000))
            #expect(size.width <= 460 - 76 && size.height > 10 && size.height < 120, "\(cause) \(size)")
        }
    }

    // MARK: Which of them is said

    private func session(_ mirrors: TestMirrors) async throws -> (Session, Listener, any ServerObserver) {
        let session = Session(
            arguments: Arguments(["--host", "studio"]), servers: mirrors.servers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        let listener = try #require(session.first.beginConnection())
        listener.events.resume()
        session.servers.connect(host: "studio", sshArgs: [], remoteYonda: nil, isKnown: true)
        return (session, listener, try await mirrors.latest(1).observer)
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<400 where !done() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(done())
    }

    @Test func ofTwoConnectionsThatFailTheOneThatKnowsMoreIsBelieved() async throws {
        let (session, listener, observer) = try await session(TestMirrors())
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "Operation timed out", trouble: .unreachable))
        observer.ended(problem: ServerFailure(trouble: .other, said: "closed"))
        try await until { session.phase == .idle }
        #expect(session.obstacle?.cause == .unreachable && session.obstacle?.said == "Operation timed out")
        #expect(session.problem == "studio does not answer. It may be asleep or on another network.")
        session.disconnect()

        let (other, its, observing) = try await self.session(TestMirrors())
        its.disconnected(failure: ConnectionFailure(kind: .transport, message: "x", trouble: .other))
        observing.ended(problem: ServerFailure(trouble: .needsAnswer, said: "Permission denied (publickey)."))
        try await until { other.phase == .idle }
        #expect(other.obstacle?.cause == .needsAnswer && other.obstacle?.said == "Permission denied (publickey).")
        other.disconnect()
    }

    @Test func aMacWithoutSharingSaysSoBesideItsPages() async throws {
        let (session, listener, observer) = try await session(TestMirrors())
        observer.connected(hostname: "studio")
        listener.disconnected(failure: ConnectionFailure(kind: .refused, message: "not made for here", code: "notSharing"))
        try await until { session.windowsProblem != nil && session.phase == .connected }
        #expect(session.windowsProblem == "studio is not sharing its windows. Its pages still work.")
        #expect(session.windowsObstacle?.said == "", "there is no more to it")
        session.disconnect()

        // Its pages are there, so it can be reached.
        let (other, its, observing) = try await self.session(TestMirrors())
        observing.connected(hostname: "studio")
        its.disconnected(failure: ConnectionFailure(kind: .transport, message: "x", trouble: .other))
        try await until { other.windowsProblem != nil && other.phase == .connected }
        #expect(other.windowsProblem == "Its windows are not connected.")
        other.disconnect()
    }

    @Test func whileItIsTriedAgainThatIsSaid() async throws {
        let (session, listener, observer) = try await session(TestMirrors())
        #expect(session.connectingWords == "Connecting to studio…" && session.unreached == nil)
        listener.disconnected(failure: ConnectionFailure(kind: .transport, message: "no name", trouble: .noSuchName))
        // Known before, so the name is good and the network is not there.
        observer.unreached(problem: ServerFailure(trouble: .noSuchName, said: "no name"))
        try await until { session.unreached != nil }
        #expect(session.phase == .connecting)
        #expect(session.connectingWords == "studio does not answer. Trying again…" && session.unreachedNote == nil)
        // There is something to be done about this one meanwhile.
        observer.unreached(problem: ServerFailure(trouble: .refused, said: "Connection refused"))
        try await until { session.unreachedNote?.cause == .refused }
        #expect(session.connectingWords == "Connecting to studio…")
        observer.connected(hostname: "studio")
        try await until { session.phase == .connected }
        #expect(session.unreached == nil)
        session.disconnect()
    }

    @Test func aKeyThatChangesLaterIsSaidWhileItIsTriedAgain() async throws {
        let (session, listener, observer) = try await session(TestMirrors())
        listener.disconnected(failure: ConnectionFailure(kind: .refused, message: "not sharing", code: "notSharing"))
        observer.connected(hostname: "studio")
        observer.serving(servers: [])
        try await until { session.servers.running != nil }
        session.servers.outage.patience = 0
        observer.interrupted()
        try await until { session.servers.outage.isMissed }
        #expect(session.unreachedNote == nil)
        // A Mac that starts again does that for a while.
        observer.unreached(problem: ServerFailure(trouble: .refused, said: "Connection refused"))
        try await until { session.unreached?.cause == .refused }
        #expect(session.unreachedNote == nil)
        for (trouble, cause) in [(Trouble.hostKeyChanged, Obstacle.Cause.hostKeyChanged), (.needsAnswer, .needsAnswer), (.notInstalled, .notInstalled)] {
            observer.unreached(problem: ServerFailure(trouble: trouble, said: "said"))
            try await until { session.unreachedNote?.cause == cause }
        }
        #expect(session.servers.outage.isOn && session.phase == .connecting, "it goes on")
        // On the way home the address may be nobody's, and then it is that Mac's again.
        observer.unreached(problem: ServerFailure(trouble: .unreachable, said: "Operation timed out"))
        try await until { session.unreachedNote == nil }
        observer.connected(hostname: "studio")
        try await until { session.phase == .connected }
        #expect(session.unreached == nil)
        session.disconnect()
    }
}
