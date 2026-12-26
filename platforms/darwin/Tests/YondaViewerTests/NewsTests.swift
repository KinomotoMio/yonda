import Foundation
import Testing
import YondaCore
@testable import YondaViewerKit

@MainActor
private final class Told: NewsNotices {
    var announced: [[String]] = []
    var takenBack: [String] = []
    func announce(_ news: [AgentNotice]) { announced.append(news.map { $0.notice.session }.sorted()) }
    func takeBack(news identifiers: [String]) { takenBack += identifiers.sorted() }
    var kept: Set<String>?
    func keepOnly(news identifiers: Set<String>) { kept = identifiers }
}

private final class Desk: NoticeDeskProtocol, @unchecked Sendable {
    var all: [Notice] = []
    func standing() throws -> [Notice] { all }
}

/// Agents that stop and wait, a clock, and a person who looks somewhere.
@MainActor
private final class Scene {
    let desk = Desk()
    let told = Told()
    var time = Date(timeIntervalSince1970: 1_800_000_000)
    var front: String?
    var isAtTheScreen = true
    private let suite = "yonda-news-\(UUID().uuidString)"
    private(set) var news: AgentNews!

    init() { open() }

    /// The app starts, or starts again.
    func open() {
        news = AgentNews(desk: desk, defaults: UserDefaults(suiteName: suite)!, isAtTheScreen: { self.isAtTheScreen }, now: { self.time })
        news.notices = told
        news.inFront = { [unowned self] host in host == nil ? front : nil }
    }

    func stop(_ session: String, _ id: String = "1", about: NoticeAbout = .stopped, project: String? = "shop") {
        desk.all.removeAll { $0.session == session }
        let app = AgentApp(name: "Terminal", bundle: "terminal", pid: nil)
        desk.all.append(
            Notice(id: "\(session)-\(id)", session: session, at: UInt64(time.timeIntervalSince1970), about: about, words: "Done.",
                options: [], project: project, agent: "Codex", app: app))
    }

    func pass(_ seconds: Int) async {
        for _ in 0..<seconds {
            time += 1
            await news.look()
        }
    }

    deinit { UserDefaults.standard.removePersistentDomain(forName: suite) }
}

@MainActor
struct NewsTests {
    private let scene = Scene()

    @Test func aQuietDeviceKeepsTheNewsButNeverReplaysOldBanners() async {
        scene.news.select(local: false, remote: true)
        scene.stop("a")
        await scene.pass(6)
        #expect(scene.news.all.count == 1)
        scene.news.select(local: true, remote: false)
        await scene.pass(6)
        #expect(scene.told.announced.isEmpty)
        scene.stop("b")
        await scene.pass(6)
        #expect(scene.told.announced == [["b"]])
        scene.news.select(local: false, remote: true)
        #expect(scene.told.takenBack == ["notice//b"])
    }

    @Test func aViewerWaitsForSelectionBeforeShowingAnAlert() async throws {
        let servers = TestMirrors().servers()
        scene.news.follow(servers) { "there" }
        scene.news.select(local: true, remote: nil)
        scene.stop("a")
        servers.onNotices?(scene.desk.all)
        scene.desk.all = []
        await scene.pass(6)
        #expect(scene.told.announced.isEmpty)
        scene.news.select(local: true, remote: true)
        await scene.pass(6)
        #expect(scene.told.announced == [["a"]])
    }

    @Test func stopAndWaitFiltersPersistIndependentlyOfProjectExceptions() async {
        scene.news.set("Project 21", muted: true)
        scene.news.stops = false
        scene.open()
        #expect(!scene.news.stops && scene.news.waits)
        for index in 1...50 { scene.stop("s\(index)", project: "Project \(index)") }
        scene.stop("waiting", about: .permission)
        await scene.pass(6)
        #expect(scene.told.announced == [["waiting"]])
        #expect(scene.news.matchingProjects("  PROJECT 21 ") == ["Project 21"])
        #expect(scene.news.muted == ["Project 21"])
        scene.news.waits = false
        scene.open()
        #expect(!scene.news.stops && !scene.news.waits)
    }

    @Test func anAgentThatStoppedIsToldOnceAndTakenBackWhenItGoesOn() async {
        scene.stop("a")
        await scene.pass(1)
        #expect(scene.told.announced.isEmpty, "another may stop at about the same time")
        await scene.pass(9)
        #expect(scene.told.announced == [["a"]])

        // The same conversation again: the new takes the place of the old.
        scene.stop("a", "2")
        await scene.pass(5)
        #expect(scene.told.announced == [["a"], ["a"]])
        #expect(scene.news.all.count == 1)
        scene.told.takenBack = []
        scene.desk.all = []
        await scene.pass(1)
        #expect(scene.told.takenBack == ["notice//a"])
        #expect(scene.news.all.isEmpty)
    }

    @Test func whatComesWithinAFewSecondsIsToldAsOne() async {
        scene.stop("a")
        await scene.pass(2)
        scene.stop("b", project: "blog")
        scene.stop("c")
        await scene.pass(5)
        #expect(scene.told.announced == [["a", "b", "c"]])
        scene.desk.all.removeLast()
        await scene.pass(1)
        #expect(scene.told.takenBack.isEmpty)
        scene.desk.all = []
        await scene.pass(1)
        #expect(scene.told.takenBack.count == 1)
    }

    @Test func whatThePersonSeesForThemselvesIsNotTold() async {
        scene.front = "terminal"
        scene.stop("a")
        await scene.pass(6)
        #expect(scene.told.announced.isEmpty && scene.news.all.isEmpty)
        scene.front = "browser"
        await scene.pass(6)
        #expect(scene.told.announced.isEmpty)

        // The window is in front, and the screen locked or the person at another device.
        scene.front = "terminal"
        scene.isAtTheScreen = false
        scene.stop("b")
        await scene.pass(6)
        #expect(scene.told.announced == [["b"]])
        // Back at the Mac, they have it before them.
        scene.isAtTheScreen = true
        await scene.pass(2)
        #expect(scene.news.all.count == 1, "they may only be passing through")
        await scene.pass(3)
        #expect(scene.told.takenBack == ["notice//b"] && scene.news.all.isEmpty)
    }

    @Test func nothingIsToldOfAMutedProjectAndNothingOldAfterwards() async {
        scene.stop("a", project: "shop · agent/new")
        await scene.pass(6)
        #expect(scene.news.projects == ["shop"])
        scene.news.set("shop", muted: true)
        #expect(scene.news.all.isEmpty && scene.told.takenBack == ["notice//a"])
        scene.stop("a", "2")
        scene.stop("b", project: "blog")
        await scene.pass(6)
        #expect(scene.told.announced == [["a"], ["b"]])
        scene.open()
        #expect(scene.news.muted == ["shop"])
        scene.news.set("shop", muted: false)
        await scene.pass(6)
        #expect(scene.told.announced.count == 2)
    }

    @Test func openedAgainTheAppTellsOnlyWhatIsNew() async {
        scene.stop("a")
        scene.stop("b")
        await scene.pass(6)
        scene.stop("c")
        scene.desk.all.removeAll { $0.session == "b" }
        scene.open()
        await scene.pass(6)
        #expect(scene.told.announced == [["a", "b"], ["c"]])
        #expect(scene.told.kept == ["notice//a"])
        #expect(Set(scene.news.all.map(\.notice.session)) == ["a", "c"])
    }

    @Test func oneThatWaitsIsToldWithWhatItWaitsFor() async throws {
        var notice = Notice(
            id: "1", session: "a", at: 1, about: .asks, words: "Which\n one?", options: ["Keep", "Delete"], project: nil, agent: nil, app: nil)
        #expect(AgentNotice(notice: notice).words == "Which one?\nKeep / Delete")
        #expect(AgentNotice(notice: notice).isHeldUp)
        notice.about = .stopped
        #expect(!AgentNotice(notice: notice).isHeldUp)
    }
}
