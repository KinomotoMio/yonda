import AppKit
import Testing
import YondaCore
import YondaSupport
@testable import YondaViewerKit

/// `make check-all` supplies a throwaway SSH server and a generated test
/// picture. A normal Swift test run never tries to reach a user's machine.
@MainActor
@Suite(.enabled(if: ProcessInfo.processInfo.environment["YONDA_TEST_SSH_CONFIG"] != nil))
struct SessionLoopbackTests {
    private func awaitEvent(_ event: String, _ session: Session, until done: () -> Bool) async throws {
        let limit = ContinuousClock.now.advanced(by: .seconds(12))
        while !done() {
            if ContinuousClock.now >= limit {
                throw YondaError.Failed(message: "Waiting for \(event), phase \(session.phase), problem \(session.problem ?? "none")")
            }
            try await Task.sleep(for: .milliseconds(40))
        }
    }

    /// The host here is this same machine, so the port wanted is always in use, and `yonda up`
    /// holds the next one.
    @Test func openAPageServedOnTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let port = try #require(env["YONDA_TEST_SERVER_PORT"].flatMap(UInt16.init))
        let session = Session(arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]))
        defer { session.disconnect(andWait: true) }
        func served() -> DevServer? { session.servers.running?.first { $0.port == port } }

        // The second time straight after the first: ssh has let go of the host by then.
        for _ in 1...2 {
            session.connect()
            try await awaitEvent("the server", session) { served() != nil }
            let server = try #require(served())
            #expect(server.localPort == port + 20_000)
            let page = try #require(server.address).appending(path: "marker.txt")
            let (text, _) = try await URLSession.shared.data(from: page)
            #expect(String(decoding: text, as: UTF8.self).hasPrefix("yonda-ok"))

            session.disconnect(andWait: true)
            #expect(session.phase == .idle)
            await #expect(throws: URLError.self) { try await URLSession(configuration: .ephemeral).data(from: page) }
        }
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["YONDA_TEST_KEPT_PORT"] != nil))
    func stopAServerOfTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_GUARDED"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let port = try #require(env["YONDA_TEST_KEPT_PORT"].flatMap(UInt16.init))
        let session = Session(arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]))
        defer { session.disconnect(andWait: true) }
        func served() -> DevServer? { session.servers.running?.first { $0.port == port } }
        session.connect()
        try await awaitEvent("the server", session) { served() != nil }
        let (server, deeds) = (try #require(served()), session.managing)
        deeds.askToStop(server)
        #expect(deeds.question == .stop(server, forced: false))
        deeds.confirm(try #require(deeds.question))
        #expect(deeds.isStopping(server))
        try await awaitEvent("the server to stop, said \(deeds.said?.words ?? "nothing")", session) { session.servers.running != nil && served() == nil }
        try await awaitEvent("an answer", session) { !deeds.isStopping(server) }
        #expect(deeds.said == nil)
        #expect(session.servers.running?.isEmpty == false, "the other one runs on")
    }

    @Test func closeAWindowOfTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let session = Session(
            arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]),
            servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        defer { session.disconnect() }
        let deeds = session.managing
        session.connect()
        func window(_ title: String) -> WindowInfo? { session.windows.first { $0.title == title } }
        try await awaitEvent("the windows", session) { window("With an agent") != nil }
        #expect(deeds.acts(on: try #require(window("Test pattern"))).isEmpty)
        for (title, words) in [("Asks first", "Asks first asks something first."), ("Stays", "“Stays” is still open.")] {
            let window = try #require(window(title))
            deeds.close(window)
            try await awaitEvent("an answer about \(title)", session) { deeds.act(on: window) == nil }
            #expect(deeds.said?.words == words)
            deeds.dismiss()
        }
        let agents = try #require(window("With an agent"))
        session.open(agents.id)
        try await awaitEvent("its picture", session) { session.first.openWindow == agents.id && session.first.video.layer?.contents != nil }
        deeds.close(agents)
        try await awaitEvent("the question", session) { deeds.question != nil }
        #expect(deeds.question == .close(agents, agents: ["Codex"]))
        deeds.confirm(try #require(deeds.question))
        try await awaitEvent("the window to close", session) { session.first.openWindow == nil && window("With an agent") == nil }
        #expect(session.problem == nil && deeds.said == nil && deeds.act(on: agents) == nil)
        #expect(session.phase == .connected)
    }

    /// Each over a connection of its own, through the one ssh has to the host.
    @Test func showTwoWindowsOfTheHostAtOnce() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let session = Session(
            arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]),
            servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer(), anotherPlayer: { TestPlayer() })
        defer { session.disconnect() }
        session.connect()
        func window(_ title: String) -> WindowInfo? { session.windows.first { $0.title == title } }
        try await awaitEvent("the windows", session) { window("Stays") != nil }
        let (one, two) = (try #require(window("Test pattern")), try #require(window("Stays")))
        session.open(one.id)
        let place = try #require(session.turnOut(two)), other = try #require(session.other(at: place))
        try await awaitEvent("both pictures", session) {
            session.first.openWindow == one.id && session.first.video.layer?.contents != nil && other.standing == .shown && other.video.layer?.contents != nil
        }
        #expect(session.first.isHeard && other.isHeard)
        session.end(other)
        #expect(session.first.openWindow == one.id && other.video.layer?.contents == nil)

        // The one in the main window moves out, and that one is there for another.
        let moved = try #require(session.turnOut(one).flatMap(session.other(at:)))
        try await awaitEvent("the picture that moved", session) { moved.standing == .shown && moved.video.layer?.contents != nil && session.first.openWindow == nil }
        session.open(two.id)
        try await awaitEvent("the other in its place", session) { session.first.openWindow == two.id && session.first.video.layer?.contents != nil }
        #expect(moved.standing == .shown && session.problem == nil)
    }

    /// An agent on the host runs the command and waits. The person answers over here.
    @Test func answerACallMadeOnTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let port = try #require(env["YONDA_TEST_SERVER_PORT"].flatMap(UInt16.init))
        let session = Session(arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]))
        defer { session.disconnect(andWait: true) }
        let nobody = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let calls = Calls(desk: CallDesk.open(directory: nobody.path))
        calls.follow(session)
        session.connect()

        let agent = Process()
        agent.executableURL = URL(filePath: helper)
        agent.arguments = ["call", "\(port)/marker.txt", "够快吗？", "--no-open", "--json"]
        agent.environment = env.filter { $0.key != "YONDA_HOME" }.merging(["HOME": try #require(env["YONDA_TEST_HOST_HOME"])]) { $1 }
        let output = Pipe()
        agent.standardOutput = output
        try agent.run()
        defer { agent.terminate() }

        try await awaitEvent("the call", session) { calls.waiting.first?.address != nil }
        let asked = try #require(calls.waiting.first)
        #expect(asked.call.question == "够快吗？")
        #expect(asked.host == session.hostLabel)
        #expect(await calls.standings(of: asked) == [.same])
        let (page, _) = try await URLSession.shared.data(from: #require(asked.address))
        #expect(String(decoding: page, as: UTF8.self).hasPrefix("yonda-ok"))

        // As large as a real picture of a page, and not text.
        let picture = Data((0..<600_000).map { UInt8(truncatingIfNeeded: $0 &* 31) })
        let answer = Answer(at: 1, verdict: .said, words: "再快一点", seen: nil, pointed: nil, picture: nil)
        try await calls.answer(asked, with: answer, picture: picture)
        let printed = try await Task.detached { try output.fileHandleForReading.readToEnd() }.value ?? Data()
        let heard = try #require(JSONSerialization.jsonObject(with: printed) as? [String: Any])
        let given = try #require(heard["answer"] as? [String: Any])
        #expect(given["words"] as? String == "再快一点")
        #expect(try Data(contentsOf: URL(filePath: #require(given["picture"] as? String))) == picture)
        try await awaitEvent("the agent to have it", session) { calls.waiting.isEmpty && calls.all.first?.state == .taken }
        await #expect(throws: YondaError.self) { try await calls.answer(asked, with: answer, picture: nil) }
    }

    @Test func aMarkedFrameReachesTheCallingProgramOnTheHost() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let session = Session(
            arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", helper]),
            servers: HostServers(), clipboard: SharedClipboard(pasteboard: .withUniqueName()), player: TestPlayer())
        defer { session.disconnect(andWait: true) }
        let nobody = FileManager.default.temporaryDirectory.appending(path: "yonda-none-\(UUID().uuidString)")
        let calls = Calls(desk: CallDesk.open(directory: nobody.path))
        calls.follow(session)
        session.connect()
        try await awaitEvent("the test window", session) { session.windows.contains { $0.title == "Test pattern" } }
        let window = try #require(session.windows.first { $0.title == "Test pattern" })
        session.open(window.id)

        let agent = Process()
        agent.executableURL = URL(filePath: helper)
        agent.arguments = ["call", "Where?", "--window", window.app, "--no-open", "--json"]
        agent.environment = env.filter { $0.key != "YONDA_HOME" }.merging(["HOME": try #require(env["YONDA_TEST_HOST_HOME"])]) { $1 }
        let output = Pipe()
        agent.standardOutput = output
        try agent.run()
        defer { if agent.isRunning { agent.terminate() } }

        try await awaitEvent("a question about the displayed frame", session) { !calls.questions(for: session.first).isEmpty }
        let asked = try #require(calls.questions(for: session.first).first)
        let source = try #require(calls.source(for: asked, in: session.first))
        let frame = try await FrozenWindow(asked: asked, title: source.title, image: source.take(), destination: session.host)
        #expect(frame.size == CGSize(width: 1280, height: 960))
        // The live picture can go away between pointing and sending.
        session.first.closeWindow()
        try await awaitEvent("the end of the picture", session) { session.first.video.layer?.contents == nil }
        let mark = PictureMark(x: 123, y: 456, width: 1, height: 1)
        try await calls.send(frame, mark: mark, saying: .said("就这里"))
        try await awaitEvent("the calling program to read it", session) { !agent.isRunning }
        let printed = try output.fileHandleForReading.readToEnd() ?? Data()
        let heard = try #require(JSONSerialization.jsonObject(with: printed) as? [String: Any])
        let given = try #require(heard["answer"] as? [String: Any])
        #expect(given["words"] as? String == "就这里")
        let picture = try #require(given["windowPicture"] as? [String: Any])
        #expect(picture["mark"] as? [String: Int] == ["x": 123, "y": 456, "width": 1, "height": 1])
        let file = URL(filePath: try #require(given["picture"] as? String))
        let original = try Data(contentsOf: file)
        #expect(try original == frame.png(mark: mark))

        // The live window is gone. Only the waiting follow-up number crosses SSH to
        // fetch its exact still. A correction comes back with no second attachment.
        let follow = Process()
        follow.executableURL = URL(filePath: helper)
        follow.arguments = ["call", "Earlier?", "--on", "\(asked.call.number)", "--at", "73,456", "--no-open", "--json"]
        follow.environment = agent.environment
        let reply = Pipe()
        follow.standardOutput = reply
        try follow.run()
        defer { if follow.isRunning { follow.terminate() } }
        try await awaitEvent("the agent pointing back", session) { calls.waiting.contains { $0.call.onPicture?.source == asked.call.number } }
        let again = try #require(calls.waiting.first { $0.call.onPicture?.source == asked.call.number })
        #expect(again.call.onPicture?.mark == PictureMark(x: 73, y: 456, width: 1, height: 1))
        #expect(try await calls.picture(for: again) == original)
        let shared = try await calls.sharedFrame(for: again)
        #expect(shared.size == frame.size && shared.destination == session.host)
        try await calls.send(shared, mark: PictureMark(x: 98, y: 456, width: 1, height: 1), saying: .said("再往后一点"))
        try await awaitEvent("the correction to reach the agent", session) { !follow.isRunning }
        let data = try reply.fileHandleForReading.readToEnd() ?? Data()
        let result = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let correction = try #require(result["answer"] as? [String: Any])
        #expect(correction["words"] as? String == "再往后一点" && correction["picture"] == nil)
        let whereNow = try #require(correction["windowPicture"] as? [String: Any])
        #expect(whereNow["mark"] as? [String: Int] == ["x": 98, "y": 456, "width": 1, "height": 1])
        #expect(try Data(contentsOf: file) == original)
    }

    @Test func filesOfOneNameAreCopiedWhole() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        let folder = FileManager.default.temporaryDirectory.appending(path: "yonda-send-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        let files = try (0..<2).map { number in
            let file = folder.appending(path: "\(number)/一张 picture.bin")
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data((0..<700_000).map { UInt8(truncatingIfNeeded: $0 &* 31 &+ number) }).write(to: file)
            return file
        }
        let there = try await Task.detached { try sendFiles(host: target, sshArgs: ["-F", ssh], files: files.map(\.path)) }.value
        #expect(Set(there).count == 2)
        let drops = try #require(env["YONDA_TEST_HOST_HOME"]) + "/.yonda/drops/"
        for (file, path) in zip(files, there) {
            #expect(path.hasPrefix(drops) && path.hasSuffix("-一张-picture.bin"))
            #expect(try Data(contentsOf: URL(filePath: path)) == Data(contentsOf: file))
        }
        await #expect(throws: YondaError.self) {
            try await Task.detached { try sendFiles(host: target, sshArgs: ["-F", ssh], files: [folder.path]) }.value
        }
    }

    @Test func useTheNativeSessionOverSsh() async throws {
        let env = ProcessInfo.processInfo.environment
        let ssh = try #require(env["YONDA_TEST_SSH_CONFIG"])
        let helper = try #require(env["YONDA_TEST_REMOTE"])
        let target = try #require(env["YONDA_TEST_TARGET"])
        // The test pattern sounds, and nobody is to hear it.
        let player = TestPlayer()
        let suite = "yonda-sound-loopback"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
        defer { defaults.removePersistentDomain(forName: suite) }
        func client(_ path: String) -> Session {
            Session(
                arguments: Arguments(["--host", target, "--ssh-arg", "-F", "--ssh-arg", ssh, "--remote-yonda", path]),
                servers: HostServers(), clipboard: SharedClipboard(), player: player, soundDefaults: defaults)
        }
        let session = client(helper)
        defer { session.disconnect() }
        session.connect()
        session.connect()
        try await awaitEvent("the test window", session) { session.windows.contains { $0.id == 1 && $0.title == "Test pattern" } }
        #expect(session.phase == .connected)
        #expect(session.recentHosts.isEmpty)
        session.open(1)
        #expect(session.first.opening == 1)
        try await awaitEvent("a decoded picture and statistics", session) {
            session.first.video.layer?.contents != nil && session.first.stats != nil
        }
        #expect(session.first.openWindow == 1)
        #expect(session.first.opening == nil)
        #expect(session.first.pictureSize == CGSize(width: 1280, height: 960))
        #expect(session.first.silentSeconds == nil)
        try await awaitEvent("sound to play", session) { session.first.sound != .unknown && player.next != nil }
        // Stopped in the middle, after which nobody asks for what comes.
        session.play(sound: false)
        #expect(player.next == nil)
        session.play(sound: true)
        try await awaitEvent("sound again", session) { player.next != nil }
        session.first.closeWindow()
        try await awaitEvent("a closed stream", session) { session.first.selection == nil }
        #expect(session.phase == .connected)
        #expect(session.problem == nil)
        #expect(session.first.video.layer?.contents == nil)
        session.open(9)
        try await awaitEvent("a rejected window", session) { session.problem != nil && session.first.opening == nil }
        #expect(session.phase == .connected)
        session.open(1)
        try await awaitEvent("a second picture", session) { session.first.video.layer?.contents != nil }
        #expect(session.problem == nil)
        session.disconnect()
        #expect(session.phase == .idle)
        #expect(session.windows.isEmpty)
        #expect(session.first.video.layer?.contents == nil)

        let missing = client(ssh + ".absent")
        defer { missing.disconnect() }
        missing.connect()
        try await awaitEvent("a missing SSH helper", missing) { missing.phase == .idle }
        #expect(missing.first.connectionFailure?.kind == .helperUnavailable)
    }
}
