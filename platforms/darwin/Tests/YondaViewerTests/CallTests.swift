import AppKit
import Foundation
import Testing
import UserNotifications
import WebKit
import YondaCore
@testable import YondaViewerKit

@MainActor
private final class Notices: CallNotices {
    var announced: [String] = []
    var takenBack: [String] = []
    func announce(_ asked: Asked) { announced.append(asked.id) }
    func takeBack(_ calls: [Asked.ID]) { takenBack += calls.sorted() }
}

/// Calls as an agent's command leaves them, in a directory of their own.
private final class State {
    let directory = FileManager.default.temporaryDirectory.appending(path: "yonda-call-tests-\(UUID().uuidString)")

    func call(_ number: UInt32, port: UInt16 = 5173, path: String = "/", caller: String = "null") throws {
        let text = """
            {"number":\(number),"at":1800000000,"question":"Quick enough?","page":{"port":\(port),"connectHost":"127.0.0.1","path":"\(path)"},"project":"shop","caller":\(caller)}
            """
        try write(text, as: "call.json", of: number)
    }

    func ask(_ number: UInt32, _ more: String = "") throws {
        try write(#"{"number":\#(number),"at":1800000000,"question":"Keep it?"\#(more)}"#, as: "call.json", of: number)
    }

    func write(_ text: String, as name: String, of number: UInt32) throws {
        let place = directory.appending(path: "calls/\(number)")
        try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true)
        try Data(text.utf8).write(to: place.appending(path: name), options: .atomic)
    }

    func read(_ name: String, of number: UInt32) throws -> Data {
        try Data(contentsOf: directory.appending(path: "calls/\(number)/\(name)"))
    }

    deinit { try? FileManager.default.removeItem(at: directory) }
}

@MainActor
struct CallTests {
    private let state = State()
    private let notices = Notices()
    private var calls: Calls { Calls(desk: CallDesk.open(directory: state.directory.path), notices: notices) }

    @Test func aPendingCallIsStillAnswerableOnTheQuietDevice() async throws {
        let calls = calls
        calls.select(local: false, remote: true)
        try state.call(1)
        await calls.look()
        #expect(notices.announced.isEmpty)
        #expect(calls.waiting.map(\.call.number) == [1])
        calls.select(local: true, remote: false)
        #expect(notices.announced == ["/1"])
        calls.select(local: false, remote: true)
        #expect(notices.takenBack == ["/1"])
        calls.select(local: true, remote: false)
        #expect(notices.announced == ["/1"])
        calls.select(local: false, remote: true)
        let call = try #require(calls.waiting.first)
        try await calls.answer(call, with: Answer(at: 1, verdict: .good, words: nil, seen: nil, pointed: nil, picture: nil), picture: nil)
        await calls.look()
        #expect(calls.waiting.isEmpty)
    }

    @Test func eachCallIsAnnouncedOnceAndTakenBackWhenItNoLongerWaits() async throws {
        let calls = calls
        try state.call(1)
        await calls.look()
        await calls.look()
        #expect(notices.announced == ["/1"])

        try state.call(2, port: 3000)
        try state.write(#"{"reason":"withdrawn"}"#, as: "closed.json", of: 1)
        await calls.look()
        #expect(notices.announced == ["/1", "/2"])
        #expect(notices.takenBack == ["/1"])
        #expect(calls.waiting.map(\.call.number) == [2])
    }

    @Test func aCallSaysWhoAsksAndWhatForAsFarAsThatIsKnown() async throws {
        let calls = calls
        try state.call(1, port: 1)
        try state.call(2, port: 2, caller: #"{"agent":"Codex","session":"a-1"}"#)
        try state.call(3, port: 3, caller: #"{"agent":"Codex","task":"Make Buy stand out"}"#)
        await calls.look()
        #expect(calls.waiting.map(\.caller) == [nil, "Codex", "Codex · Make Buy stand out"])
    }

    @Test func aCallAboutThePageInFrontOfThePersonIsNotAnnounced() async throws {
        let calls = calls
        calls.attended = CallPlace(port: 5173)
        try state.call(1)
        try state.call(2, port: 3000)
        await calls.look()
        #expect(notices.announced == ["/2"])
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 1)
    }

    @Test func aWindowShowsWhatWaitsLongestAndThenWhatBecameOfTheLatest() async throws {
        let calls = calls
        try state.call(1, path: "/a")
        try state.call(2, path: "/b")
        await calls.look()
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 1)

        for number: UInt32 in [1, 2] {
            let call = try #require(calls.current(at: CallPlace(port: 5173)))
            #expect(call.call.number == number)
            let answer = Answer(at: 1, verdict: .good, words: nil, seen: nil, pointed: nil, picture: nil)
            try await calls.answer(call, with: answer, picture: nil)
        }
        #expect(calls.current(at: CallPlace(port: 5173))?.call.number == 2)
        #expect(calls.current(at: CallPlace(port: 5173))?.state == .answered)
        #expect(calls.current(at: CallPlace(port: 3000)) == nil)
    }

    @Test func theCallThatIsFollowedIsTheOneInTheWindow() async throws {
        let calls = calls
        let place = CallPlace(port: 5173)
        try state.call(3, path: "/shop")
        try state.call(5, path: "/app")
        calls.show("/5", at: place)
        #expect(calls.current(at: place) == nil, "it may be followed before it is heard of")
        await calls.look()
        #expect(calls.current(at: place)?.call.number == 5 && calls.takeWanted() == place && calls.wanted == nil)
        calls.show(try #require(calls.all.first { $0.call.number == 3 }))
        #expect(calls.current(at: place)?.call.number == 3)
        calls.show("/5", at: place)

        // Asked again about its page, and then answered.
        try state.write(#"{"reason":"replaced","by":6}"#, as: "closed.json", of: 5)
        try state.call(6, path: "/app")
        await calls.look()
        let again = try #require(calls.current(at: place))
        #expect(again.call.number == 6)
        try await calls.answer(again, with: Saying.done().answer, picture: nil)
        #expect(calls.current(at: place)?.call.number == 3)
    }

    @Test func separateConversationsAtOneAddressKeepTheirOwnWindowsAndWords() async throws {
        let calls = calls
        let first = #"{"agent":"Codex","session":"a"}"#
        try state.call(1, caller: first)
        await calls.look()
        let one = try #require(calls.waiting.first)
        calls.attended = one.place
        calls.begun[one.id] = .init(asked: one, words: "Faster", walk: Walk(one.call))
        try state.call(2, caller: #"{"agent":"Codex","session":"b"}"#)
        await calls.look()
        let two = try #require(calls.waiting.last)
        #expect(one.place != two.place)
        #expect(notices.announced == ["/1", "/2"])
        #expect(calls.current(at: two.place)?.id == two.id)
        try state.write(#"{"reason":"replaced","by":3}"#, as: "closed.json", of: 1)
        try state.call(3, caller: first)
        await calls.look()
        let next = try #require(calls.current(at: one.place))
        #expect(next.id == "/3" && calls.begun(for: next)?.words == "Faster")
        #expect(calls.begun(for: two) == nil)
        #expect(calls.current(at: two.place)?.id == two.id)
    }

    @Test func whatIsBeingWrittenGoesOnWithTheQuestionThatIsAskedAgain() async throws {
        let calls = calls
        try state.call(1, path: "/a")
        try state.call(2, path: "/b")
        await calls.look()
        for asked in calls.all { calls.begun[asked.id] = .init(asked: asked, words: "to \(asked.call.number)", walk: Walk(asked.call)) }
        try state.write(#"{"reason":"replaced","by":3}"#, as: "closed.json", of: 1)
        try state.call(3, path: "/a")
        await calls.look()
        let again = try #require(calls.all.first { $0.call.number == 3 })
        #expect(calls.begun(for: again)?.words == "to 1")
        #expect(calls.adopt(again) && !calls.adopt(again))
        #expect(calls.begun.keys.sorted() == ["/2", "/3"], "not that of a question that still waits")
        // Taken back, it is not asked again: what comes next is another question.
        try state.write(#"{"reason":"withdrawn"}"#, as: "closed.json", of: 2)
        await calls.look()
        #expect(calls.begun.keys.sorted() == ["/3"])
        try state.call(4, port: 3000, path: "/a")
        await calls.look()
        #expect(calls.begun(for: try #require(calls.all.first { $0.call.number == 4 })) == nil)
    }

    @Test func aCallWithoutAPageHasAPlaceOfItsOwnAndLeadsToTheOneThatReplacedIt() async throws {
        let calls = calls
        try state.ask(1)
        try state.ask(2)
        try state.call(3)
        await calls.look()
        #expect(notices.announced.sorted() == ["/1", "/2", "/3"])
        #expect(Set(calls.waiting.map(\.place)) == [CallPlace(number: 1), CallPlace(number: 2), CallPlace(port: 5173)])
        #expect(calls.waiting.first { $0.call.number == 1 }?.project == "The agent")

        try state.write(#"{"reason":"replaced","by":4}"#, as: "closed.json", of: 1)
        await calls.look()
        #expect(calls.current(at: CallPlace(number: 1))?.state == .replaced(by: 4), "the other is not there yet")
        try state.ask(4)
        await calls.look()
        #expect(calls.current(at: CallPlace(number: 1))?.call.number == 4)
        #expect(calls.current(at: CallPlace(number: 2))?.call.number == 2)
        #expect(calls.current(at: CallPlace(host: "studio", number: 2)) == nil)
    }

    @Test func notNowIsQuietUntilThenAndThenHeardAgain() async throws {
        var now = Date()
        let calls = Calls(desk: CallDesk.open(directory: state.directory.path), notices: notices, now: { now })
        try state.ask(1)
        await calls.look()
        try await calls.putOff(#require(calls.waiting.first), for: 60)
        #expect(notices.takenBack == ["/1"])
        #expect(calls.waiting.isEmpty && calls.later.map(\.id) == ["/1"])
        #expect(calls.current(at: CallPlace(number: 1))?.state == .waiting, "it can be answered before then")
        now += 30
        await calls.look()
        #expect(notices.announced == ["/1"])
        // By the clock of the desk, which has gone on since `now` was taken.
        now += 45
        await calls.look()
        await calls.look()
        #expect(notices.announced == ["/1", "/1"])
        #expect(calls.waiting.count == 1 && calls.later.isEmpty)
    }

    @Test func aHeadsUpDoesNotNeedThePerson() async throws {
        let calls = calls
        try state.ask(1, #","wants":"nothing""#)
        await calls.look()
        #expect(notices.announced == ["/1"])
        #expect(calls.waiting.isEmpty && calls.told.map(\.id) == ["/1"])
        await calls.hand(.noted, to: "/1", at: CallPlace(number: 1))
        #expect(calls.told.isEmpty)
    }

    @Test func whatIsSaidWithoutAPageReachesTheAgent() async throws {
        func left(_ number: UInt32) throws -> NSDictionary {
            try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: number)) as? NSDictionary)
        }
        let calls = calls
        try state.ask(1, #","options":["Keep it","Delete it"]"#)
        try state.ask(2, #","wants":"hands""#)
        try state.ask(3)
        await calls.look()
        await calls.hand(.chose("Delete it", " but not today "), to: "/1", at: CallPlace(number: 1))
        #expect(try left(1)["chosen"] as? String == "Delete it" && left(1)["words"] as? String == "but not today")
        await calls.hand(.cannot(), to: "/2", at: CallPlace(number: 2))
        #expect(try left(2)["cannot"] as? Bool == true)
        #expect(calls.unsent.isEmpty && calls.wanted == nil)

        // A yes says nothing here. What could not be sent is shown, with the words.
        await calls.hand(.done("Fine by me"), to: "/3", at: CallPlace(number: 3))
        #expect(calls.unsent["/3"] != nil && calls.wanted == CallPlace(number: 3))
        #expect(calls.drafts[CallPlace(number: 3)] == "Fine by me")
        #expect(calls.waiting.map(\.id) == ["/3"])
    }

    @Test func onlyTheChosenQuestionGetsThePictureAndItsOriginalPixels() async throws {
        let calls = calls
        try state.ask(1, #","window":"Player","caller":{"agent":"A","session":"one"}"#)
        try state.ask(2, #","window":"Player","caller":{"agent":"B","session":"two"}"#)
        var captures: [UInt32] = []
        calls.localWindows = { name in
            #expect(name == "Player")
            return [UInt32(5), 6].map { id in
                WindowSource(id: id, title: "Take \(id)") {
                    captures.append(id)
                    return try windowTestImage()
                }
            }
        }
        await calls.look()
        let asked = try #require(calls.current(at: CallPlace(number: 2)))
        let sources = try await calls.sources(for: asked)
        #expect(sources.count == 2 && captures.isEmpty)
        let source = try #require(sources.last)
        let frame = try await FrozenWindow(asked: asked, title: source.title, image: source.take(), destination: nil)
        let mark = PictureMark(x: 83, y: 34, width: 1, height: 1)
        #expect(frame.saying(words: " ", mark: mark).words == "Right here")
        #expect(frame.saying(words: "", mark: nil).words != nil)
        #expect(calls.waiting.count == 2 && captures == [6])
        try await calls.send(frame, mark: mark, saying: frame.saying(words: " 就这里 ", mark: mark))
        #expect(calls.waiting.map(\.id) == ["/1"])
        #expect(!calls.canAnswer(frame))
        #expect(try state.read("picture.png", of: 2) == frame.png(mark: mark))
        let reply = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 2)) as? NSDictionary)
        #expect(reply["words"] as? String == "就这里" && reply["pointed"] == nil)
        let picture = try #require(reply["windowPicture"] as? NSDictionary)
        #expect(picture["width"] as? Int == 240 && picture["height"] as? Int == 120)
        #expect(picture["mark"] as? [String: Int] == ["x": 83, "y": 34, "width": 1, "height": 1])
        #expect(throws: (any Error).self) { try state.read("picture.png", of: 1) }
    }

    @Test func aPreviewIsReusedOnlyForItsOriginalQuestionAndClosingItDoesNotAnswer() async throws {
        let calls = calls
        try state.ask(1, #","window":"Player""#)
        try state.ask(2, #","window":"Player""#)
        await calls.look()
        let first = try #require(calls.current(at: CallPlace(number: 1)))
        let other = try #require(calls.current(at: CallPlace(number: 2)))
        let frame = try FrozenWindow(asked: first, title: "Take", image: windowTestImage(), destination: nil)
        calls.previews[frame.id] = WindowPreview(frame: frame, words: "keep", sent: nil)
        #expect(calls.preview(for: first) == frame.id)
        #expect(calls.preview(for: other) == nil)
        try state.write(#"{"reason":"replaced","by":2}"#, as: "closed.json", of: 1)
        await calls.look()
        #expect(calls.preview(for: first) == nil)
        #expect(calls.preview(for: other) == nil)
        calls.previews[frame.id] = nil
        #expect(calls.previews.isEmpty)
        #expect(throws: (any Error).self) { try state.read("picture.png", of: 1) }
        #expect(throws: (any Error).self) { try state.read("answer.json", of: 2) }
    }

    @Test func theAgentCanPointBackWithoutCapturingAnotherWindow() async throws {
        let calls = calls
        calls.localWindows = { _ in
            Issue.record("a question about a shared picture should not request screen access")
            return []
        }
        let at = UInt64(Date().timeIntervalSince1970)
        try state.write(#"{"number":1,"at":\#(at),"question":"Where?","window":"Player"}"#, as: "call.json", of: 1)
        await calls.look()
        let first = try #require(calls.waiting.first)
        let original = try FrozenWindow(asked: first, title: "Take", image: windowTestImage(), destination: nil)
        try await calls.send(original, mark: PictureMark(x: 75, y: 54, width: 1, height: 1), saying: .said("Here"))
        let png = try state.read("picture.png", of: 1)
        let reference = #","onPicture":{"source":1,"sourceAt":\#(at),"app":"Player","width":240,"height":120,"mark":{"x":55,"y":54,"width":1,"height":1}}"#
        try state.ask(2, reference)
        await calls.look()
        let asked = try #require(calls.waiting.first)
        #expect(asked.place.about == .picture(2))
        #expect(CallWindow.id(for: asked.place) == CallWindow.id(for: CallPlace(port: 5173)))
        #expect(try await calls.sources(for: asked).isEmpty)
        let again = try await calls.sharedFrame(for: asked)
        #expect(again.size == original.size && again.title == "Player")
        #expect(again.asked.call.onPicture?.mark.x == 55)
        #expect(again.saying(words: " ", mark: nil).words == nil, "empty input has no verdict")
        let mark = PictureMark(x: 65, y: 54, width: 4, height: 4)
        try await calls.send(again, mark: mark, saying: again.saying(words: "", mark: mark))
        #expect(!calls.canAnswer(again))
        let reply = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 2)) as? NSDictionary)
        let correction = try #require(reply["windowPicture"] as? NSDictionary)
        #expect(correction["mark"] as? [String: Int] == ["x": 65, "y": 54, "width": 4, "height": 4])
        #expect(reply["picture"] == nil)
        #expect(throws: (any Error).self) { try state.read("picture.png", of: 2) }

        try state.ask(3, reference)
        await calls.look()
        let next = try await calls.sharedFrame(for: #require(calls.waiting.first))
        try await calls.send(next, mark: nil, saying: .said("Yes"))
        let plain = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 3)) as? NSDictionary)
        #expect(plain["words"] as? String == "Yes" && plain["windowPicture"] == nil && plain["picture"] == nil)
        #expect(throws: (any Error).self) { try state.read("picture.png", of: 3) }
        #expect(try state.read("picture.png", of: 1) == png)
    }

    @Test func aPictureDoesNotFollowAReplacementAndCanOnlyAnswerAWindowQuestion() async throws {
        let calls = calls
        try state.ask(1, #","window":"Player","wants":"hands""#)
        try state.ask(2, #","window":"Player","wants":"nothing""#)
        try state.ask(3)
        await calls.look()
        func frame(_ number: UInt32) throws -> FrozenWindow {
            let asked = try #require(calls.current(at: CallPlace(number: number)))
            return try FrozenWindow(asked: asked, title: "Take", image: windowTestImage(), destination: nil)
        }
        let first = try frame(1)
        #expect(calls.canAnswer(first))
        #expect(first.saying(words: "", mark: nil).verdict == .good)
        #expect(try !calls.canAnswer(frame(2)))
        #expect(try !calls.canAnswer(frame(3)))
        try state.ask(4, #","window":"Player","options":["Here","Later"]"#)
        try state.write(#"{"reason":"replaced","by":4}"#, as: "closed.json", of: 1)
        await calls.look()
        #expect(!calls.canAnswer(first))
        await #expect(throws: YondaError.self) { try await calls.send(first, mark: nil, saying: .done()) }
        #expect(throws: (any Error).self) { try state.read("picture.png", of: 4) }
        let replacement = try frame(4)
        let mark = PictureMark(x: 20, y: 10, width: 80, height: 45)
        await #expect(throws: YondaError.self) { try await calls.send(replacement, mark: mark, saying: .chose("Other")) }
        #expect(calls.canAnswer(replacement))
        try await calls.send(replacement, mark: mark, saying: .chose("Later"))
        let reply = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 4)) as? NSDictionary)
        #expect(reply["chosen"] as? String == "Later")
        #expect(try state.read("picture.png", of: 4) == replacement.png(mark: mark))
    }

    @Test func inTheMorningIsTheNextNineOClock() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try #require(TimeZone(identifier: "Asia/Shanghai"))
        func at(_ hour: Int) throws -> Date { try #require(calendar.date(from: DateComponents(year: 2027, month: 1, day: 5, hour: hour))) }
        #expect(try Later.morning.seconds(from: at(22), in: calendar) == 11 * 3600)
        #expect(try Later.morning.seconds(from: at(4), in: calendar) == 5 * 3600)
        #expect(Later.hour.seconds() == 3600)
    }

    @Test func eachVersionHasAWayToItAndSaysWhetherItIsThere() async throws {
        func page(_ port: UInt16) -> Page { Page(port: port, connectHost: "127.0.0.1", path: "/x") }
        let call = Call(
            number: 1, at: 1, question: "Which?", wants: .answer, page: page(5173),
            versions: [.init(name: "A", page: page(5173), project: "shop", servedFrom: nil), .init(name: "B", page: page(5174), project: "wide", servedFrom: nil)],
            project: "shop", servedFrom: nil, caller: nil)
        let here = Asked(call: call, state: .waiting)
        #expect(here.pages.map(\.address?.port) == [5173, 5174] && here.place == CallPlace(port: 5173))
        let places = [Asked.There(standing: .same, localPort: 6000), .init(standing: .same, localPort: nil)]
        let there = Asked(host: "studio", call: call, state: .waiting, there: places[0], versionsThere: places)
        #expect(there.pages.map(\.address?.absoluteString) == ["http://localhost:6000/x", nil])
        #expect(await calls.standings(of: there) == [.same, .gone])
    }

    @Test func theAnswerIsLeftForTheAgentWithItsPicture() async throws {
        let calls = calls
        try state.call(1)
        await calls.look()
        let call = try #require(calls.waiting.first)
        let pointed = Pointed(selector: "#fold", element: "button", text: "收起", x: 40, y: 30, width: 120, height: 40)
        let answer = Answer(at: 1, verdict: .said, words: "再快一点", seen: nil, pointed: pointed, picture: nil)
        try await calls.answer(call, with: answer, picture: Data("picture".utf8))

        let left = try #require(JSONSerialization.jsonObject(with: state.read("answer.json", of: 1)) as? [String: Any])
        #expect(left["words"] as? String == "再快一点")
        #expect((left["pointed"] as? [String: Any])?["selector"] as? String == "#fold")
        #expect(try state.read("picture.png", of: 1) == Data("picture".utf8))
        await #expect(throws: (any Error).self) { try await calls.answer(call, with: answer, picture: nil) }
    }
}

/// A notification center that does as it is told.
@MainActor
private final class Center: NoticeCenter {
    weak var delegate: (any UNUserNotificationCenterDelegate)?
    var allows = true
    var takes = true
    private(set) var taken: [String] = []
    private(set) var contents: [UNNotificationContent] = []
    private(set) var kinds: Set<UNNotificationCategory> = []
    private(set) var removed: [String] = []
    var delivered: [String] = []

    func requestAuthorization(options: UNAuthorizationOptions) async throws -> Bool { allows }
    func authorizationStatus() async -> UNAuthorizationStatus { allows ? .authorized : .denied }
    func add(_ request: UNNotificationRequest) async throws {
        guard takes else { throw CocoaError(.featureUnsupported) }
        taken.append(request.identifier)
        contents.append(request.content)
    }
    func removePendingNotificationRequests(withIdentifiers identifiers: [String]) {}
    func removeDeliveredNotifications(withIdentifiers identifiers: [String]) { removed += identifiers }
    func deliveredIdentifiers() async -> [String] { delivered }
    func setNotificationCategories(_ categories: Set<UNNotificationCategory>) { kinds = categories }
    func notificationCategories() async -> Set<UNNotificationCategory> { kinds }
}

@MainActor
struct SystemNoticesTests {
    private let calls = Calls(desk: CallDesk.open(directory: "/nowhere"))
    private let center = Center()

    /// What is known of the call once it has been announced, or not.
    private func outcome(_ number: UInt32, through center: Center?) async throws -> Announcement? {
        calls.announced = nil
        let page = Page(port: 5173, connectHost: "127.0.0.1", path: "/")
        let call = Call(number: number, at: 1, question: "Good?", wants: .answer, page: page, project: nil, servedFrom: nil, caller: nil)
        SystemNotices(calls: calls, center: center).announce(Asked(call: call, state: .waiting))
        for _ in 0..<200 where calls.announced == nil { try await Task.sleep(for: .milliseconds(10)) }
        return calls.announced
    }

    @Test func whetherTheSystemTookTheLatestCallIsKnown() async throws {
        #expect(calls.announced == nil)
        #expect(try await outcome(1, through: center) == .taken)
        center.takes = false
        #expect(try await outcome(2, through: center) == .notTaken)
        center.takes = true
        #expect(try await outcome(3, through: center) == .taken)
        center.allows = false
        #expect(try await outcome(4, through: center) == .notAllowed)
        #expect(center.taken == ["/1", "/3"])
        #expect(try await outcome(5, through: nil) == .notAllowed)
    }

    @Test func aPictureNotificationOpensTheMarkEvenBeforeTheQuestionHasArrived() async throws {
        let state = State()
        let desk = Calls(desk: CallDesk.open(directory: state.directory.path))
        try state.ask(2, #","options":["Yes","No"],"onPicture":{"source":1,"sourceAt":1,"app":"Player","width":10,"height":10,"mark":{"x":0,"y":0,"width":1,"height":1}}"#)
        await desk.look()
        let asked = try #require(desk.waiting.first)
        let system = SystemNotices(calls: calls, center: center)
        system.announce(asked)
        for _ in 0..<200 where center.contents.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        let info = try #require(center.contents.first?.userInfo)
        let category = try #require(center.kinds.first { $0.identifier == asked.id })
        #expect(category.actions.map(\.identifier) == ["later"])
        #expect(info["picture"] as? Bool == true && info["source"] == nil)
        await system.followed(try #require(SystemNotices.About(info)), by: UNNotificationDefaultActionIdentifier, typed: nil)
        #expect(calls.takeWanted() == asked.place)
        #expect(calls.all.isEmpty)
    }

    @Test func aCallIsAnsweredInItsNotificationAsFarAsNoPageIsNeeded() async throws {
        let state = State()
        let calls = Calls(desk: CallDesk.open(directory: state.directory.path))
        let system = SystemNotices(calls: calls, center: center)
        try state.ask(1, #","options":["Keep it","Delete it"],"about":"It is from 2024.""#)
        try state.ask(2, #","wants":"hands""#)
        try state.ask(3, #","wants":"nothing""#)
        try state.call(4, caller: #"{"agent":"Codex","session":"a"}"#)
        try state.ask(5)
        await calls.look()
        for asked in calls.all { system.announce(asked) }
        for _ in 0..<200 where center.taken.count < 5 { try await Task.sleep(for: .milliseconds(10)) }
        func acts(_ id: String) -> [String] { center.kinds.first { $0.identifier == id }?.actions.map(\.identifier) ?? [] }
        #expect(acts("/1") == ["option 0", "option 1", "write", "later"])
        #expect(acts("/2") == ["done", "cannot", "later"])
        #expect(acts("/3") == ["noted", "write"])
        #expect(acts("/4") == ["write", "later"], "whether a page is good is seen in the page")
        let first = try #require(center.contents.first { $0.categoryIdentifier == "/1" })
        #expect(first.body == "Keep it?\nIt is from 2024.")

        func follow(_ id: String, _ action: String, _ typed: String? = nil) async throws {
            let content = try #require(center.contents.first { $0.categoryIdentifier == id })
            await system.followed(try #require(SystemNotices.About(content.userInfo)), by: action, typed: typed)
        }
        try await follow("/1", "option 1")
        #expect(try String(decoding: state.read("answer.json", of: 1), as: UTF8.self).contains("Delete it"))
        try await follow("/2", "cannot", "No cable")
        #expect(try String(decoding: state.read("answer.json", of: 2), as: UTF8.self).contains("No cable"))
        try await follow("/3", "noted")
        try await follow("/5", "later")
        #expect(calls.waiting.map(\.id) == ["/4"] && calls.told.isEmpty && calls.later.map(\.id) == ["/5"])
        #expect(calls.wanted == nil)
        try await follow("/4", UNNotificationDefaultActionIdentifier)
        #expect(calls.wanted == calls.waiting.first?.place && calls.wanted != CallPlace(port: 5173))
        try await follow("/5", UNNotificationDefaultActionIdentifier)
        #expect(calls.wanted == CallPlace(number: 5))
        system.takeBack(["/1"])
        #expect(center.removed == ["/1"])
    }

    @Test func aRefusalDoesNotOutliveTheMissingPermission() {
        #expect(Announcement.notAllowed.wasTaken(isAllowedNow: false) == false)
        #expect(Announcement.notAllowed.wasTaken(isAllowedNow: true) == nil)
        #expect(Announcement.notTaken.wasTaken(isAllowedNow: true) == false)
        #expect(Announcement.taken.wasTaken(isAllowedNow: true) == true)
    }
}

struct WalkTests {
    private func call(_ marks: Int, options: [String] = [], wants: Wants = .answer) -> Call {
        Call(
            number: 1, at: 1, question: "Right?", wants: wants, about: nil, options: options,
            page: Page(port: 5173, connectHost: "127.0.0.1", path: "/"),
            marks: (0..<marks).map { YondaCore.Mark(selector: "#p\($0)", note: nil) }, project: nil, servedFrom: nil, caller: nil)
    }

    @Test func whatIsSaidToEachPlaceIsOneAnswer() {
        var walk = Walk(call(4))
        #expect(walk.asksEach && walk.place == 0)
        walk.say(nil)
        walk.say(" too tight ", pointed: Pointed(selector: "#buy", element: "button", text: "Buy", x: 0, y: 0, width: 1, height: 1))
        #expect(walk.place == 2 && !walk.isAtEnd)
        walk.go(to: 3, leaving: "")
        walk.go(to: 4, leaving: "")
        #expect(walk.isAtEnd && walk.place == nil && !walk.canGo(by: 1))

        let answer = walk.answer("Nearly", missing: [3])
        #expect(answer.verdict == .said && answer.words == "Nearly")
        #expect(
            answer.replies == [
                YondaCore.Reply(mark: 1, verdict: .good, words: nil),
                YondaCore.Reply(mark: 2, verdict: .said, words: "too tight [pointing at <button> “Buy”, selector #buy]"),
                YondaCore.Reply(mark: 3, verdict: .setAside, words: nil),
            ], "passed over is no yes, and what was not there was not passed over")
    }

    @Test func itIsGoodOnlyIfAllOfItIs() {
        var walk = Walk(call(2))
        walk.say(nil)
        #expect(walk.answer("", missing: []).verdict == .said)
        walk.say(nil)
        #expect(walk.isAtEnd && walk.answer("", missing: []).verdict == .good)
        #expect(walk.answer("But", missing: []).verdict == .said)
    }

    @Test func wordsStayWithThePlaceTheyWereWrittenFor() {
        var walk = Walk(call(2))
        walk.go(to: 1, leaving: "half a thou")
        #expect(walk.words == "")
        walk.go(to: 2, leaving: "")
        walk.go(to: 0, leaving: "to all")
        #expect(walk.words == "half a thou")
        // Taken out again, nothing is said there.
        walk.go(to: 2, leaving: " ")
        #expect(walk.remarks.isEmpty && walk.words == "to all")
        walk.go(to: 0, leaving: "to all")
        walk.say(nil)
        walk.go(to: 0, leaving: "")
        walk.go(to: 1, leaving: "")
        #expect(walk.remarks[0]?.isGood == true)
    }

    @Test func withSomethingToPickThePlacesAreOnlyLookedAt() {
        for call in [call(3, options: ["A", "B"]), call(3, wants: .hands), call(1)] {
            var walk = Walk(call)
            #expect(!walk.asksEach && walk.words == "")
            walk.go(to: 9, leaving: "x")
            #expect(walk.step == call.marks.count - 1 && !walk.isAtEnd && walk.remarks.isEmpty)
        }
        #expect(Walk(call(0)).place == nil)
    }
}

@MainActor
struct LivePageTests {
    /// A page that forbids scripts, as a strict site does, with parts that are hard to point at.
    private static let html = """
        <!doctype html><meta charset="utf-8">
        <meta http-equiv="Content-Security-Policy" content="script-src 'none'">
        <body style="margin:0;height:3000px;background:white">
        <button id="fold" style="position:absolute;left:40px;top:30px;width:120px;height:40px">收起</button>
        <button disabled style="position:absolute;left:40px;top:100px;width:120px;height:40px">Off</button>
        <ul style="position:absolute;left:300px;top:0;margin:0;padding:0;width:200px">
          <li style="height:50px">one</li><li style="height:50px">two</li></ul>
        </body>
        """

    private func page() async throws -> LivePage {
        let page = LivePage()
        page.view.frame = CGRect(x: 0, y: 0, width: 800, height: 600)
        page.view.layoutSubtreeIfNeeded()
        page.view.web.loadHTMLString(Self.html, baseURL: URL(string: "http://localhost:5173/settings?tab=2#top"))
        try await until { !page.view.web.isLoading && page.view.web.url != nil }
        return page
    }

    private func until(at place: SourceLocation = #_sourceLocation, _ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        Issue.record("waited five seconds", sourceLocation: place)
    }

    private func pointed(at point: CGPoint, on page: LivePage) async throws -> Pointed {
        page.startPointing()
        page.choose(at: point)
        try await until { page.pointed != nil }
        return try #require(page.pointed)
    }

    @Test func pointingNamesThePartOfThePage() async throws {
        let page = try await page()
        let fold = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        #expect(fold == Pointed(selector: "#fold", element: "button", text: "收起", x: 40, y: 30, width: 120, height: 40))
        #expect(!page.pointing)

        let off = try await pointed(at: CGPoint(x: 60, y: 120), on: page)
        #expect(off.text == "Off", "a disabled button can be pointed at too")
        let two = try await pointed(at: CGPoint(x: 310, y: 60), on: page)
        #expect(two.selector == "html > body > ul > li:nth-of-type(2)")
    }

    @Test func whilePointingThePageGetsNoClicks() async throws {
        let page = try await page()
        let point = CGPoint(x: 60, y: 50)
        #expect(page.view.hitTest(point) !== page.view.catcher)
        page.startPointing()
        #expect(page.view.hitTest(point) === page.view.catcher)
        page.view.catcher.cancelled()
        #expect(!page.pointing)
        #expect(page.view.hitTest(point) !== page.view.catcher)
    }

    @Test func theOutlineFollowsThePageAsItScrolls() async throws {
        let page = try await page()
        _ = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        #expect(page.view.outline?.minY == 30)
        _ = try await page.view.web.evaluateJavaScript("scrollTo(0, 20)")
        try await until { page.view.outline?.minY == 10 }
    }

    private func mark(_ selectors: [String], in page: LivePage) {
        page.marking.mark(selectors.map { YondaCore.Mark(selector: $0, note: "Here") }, anew: true)
        page.marking.arrived()
        page.marking.go(to: 0, smoothly: false)
    }

    private func run(_ script: String, in page: LivePage) async throws { _ = try await page.view.web.evaluateJavaScript(script + "; 0") }

    @Test func aMarkIsBroughtIntoViewWhereItScrollsAndFollowed() async throws {
        let page = try await page()
        // This fixture is detached. Let WebKit report scroll and layout changes as
        // it would for the visible page whose marks the person is following.
        page.view.web.configuration.preferences.inactiveSchedulingPolicy = .none
        try await fill(
            page, tall: true,
            with: "<header style=\"position: sticky; top: 0; height: 60px; background: white\">Top</header><div style=\"height: 900px\"></div>"
                + "<div id=\"list\" style=\"height: 200px; overflow: auto\">" + (0..<40).map { "<p id=\"p\($0)\" style=\"height: 30px; margin: 0\">\($0)</p>" }.joined()
                + "</div><div style=\"height: 2000px\"></div>")
        mark(["#p30", ".late", "#p1 >>"], in: page)
        try await until { page.marking.sights.first == .inSight }
        #expect(try await page.view.web.evaluateJavaScript("list.scrollTop > 600 && scrollY > 400") as? Bool == true)
        #expect(page.view.hitTest(CGPoint(x: 100, y: 300)) !== page.marking.view, "the page keeps the pointer")

        // Scrolled away in its list by the person, and under what is stuck at the top.
        page.marking.used()
        try await run("list.scrollTop = 0", in: page)
        try await until { page.marking.sights.first == .outOfSight }
        page.marking.go(to: 0, smoothly: false)
        try await until { page.marking.sights.first == .inSight }
        page.marking.used()
        try await run("scrollBy(0, p30.getBoundingClientRect().top - 20)", in: page)
        try await until { page.marking.sights.first == .outOfSight }

        // What the page draws again is the same place, and what comes late is found.
        try await run("list.scrollIntoView(); scrollBy(0, -200); p30.outerHTML = '<p id=p30 class=new style=\"height: 50px\">30</p>'; list.scrollTop = 800", in: page)
        try await until { page.marking.sights.first == .inSight }
        #expect(page.marking.sight(of: 1) != .inSight && !page.marking.found.contains(1))
        try await until { page.marking.sight(of: 1) == .missing }
        #expect(page.marking.sight(of: 2) == .missing, "what is no selector finds nothing")
        try await run("p31.className = 'late'", in: page)
        try await until { page.marking.sight(of: 1) == .inSight }

        try await run("p30.remove()", in: page)
        try await until { page.marking.sights.first == .gone }
        #expect(page.marking.found == [0, 1])
    }

    @Test func marksChangeNothingInThePage() async throws {
        let page = try await page()
        let look = "document.documentElement.outerHTML + JSON.stringify([...document.querySelectorAll('*')].map((e) => e.getBoundingClientRect()))"
        let before = try await page.view.web.evaluateJavaScript(look) as? String
        mark(["#fold", "ul"], in: page)
        try await until { page.marking.sights == [.inSight, .inSight] }
        #expect(try await page.view.web.evaluateJavaScript(look) as? String == before)
    }

    @Test func aPageKeepsClearOfTheReplyForWhatItCannotScroll() async throws {
        let page = try await page()
        page.reply = CGSize(width: 760, height: 130)
        try await fill(page, with: "<button id=\"send\" style=\"position: fixed; bottom: 12px; left: 380px\">Send</button>")
        mark(["#send"], in: page)
        try await until { page.marking.isUnderReply }
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: 130, right: 0)
        try await until { page.marking.view.open.height == 470 }
        await page.measure()
        #expect(!page.isBusyBelow && page.marking.isUnderReply)
    }

    @Test func anotherVersionIsScrolledAlike() async throws {
        let (one, two) = (try await page(), try await page())
        let list = "<div id=\"list\" style=\"height: 200px; overflow: auto\"><div style=\"height: 900px\"></div></div><div style=\"height: 3000px\"></div>"
        for page in [one, two] { try await fill(page, tall: true, with: list) }
        try await run("scrollTo(0, 120); list.scrollTop = 310", in: one)
        try await until { await one.scrolled().count == 2 }
        await two.scroll(to: one.scrolled())
        let there = try await two.view.web.evaluateJavaScript("[scrollY, list.scrollTop].join()") as? String
        #expect(there == "120,310")
    }

    @Test func theNoteIsBesideThePlaceAndInTheWindow() {
        let (room, size) = (CGRect(x: 10, y: 10, width: 780, height: 500), CGSize(width: 200, height: 30))
        func sides(_ mark: CGRect) -> [Bool] { MarksView.sides(of: mark, for: size, isNumbered: true, in: room).map { $0 != nil } }
        #expect(sides(CGRect(x: 300, y: 200, width: 100, height: 40)) == [true, true, true, true, true, true])
        #expect(sides(CGRect(x: 0, y: 0, width: 800, height: 60)) == [false, false, false, true, false, true])
        #expect(!sides(CGRect(x: 0, y: 0, width: 800, height: 600)).contains(true))
        for side in MarksView.sides(of: CGRect(x: 700, y: 200, width: 80, height: 40), for: size, isNumbered: true, in: room) {
            #expect(side.map { room.contains($0) && !$0.intersects(CGRect(x: 700, y: 200, width: 80, height: 40)) } ?? true)
        }
    }

    @Test func aPictureShowsThePageWithWhatWasPointedAtOutlined() async throws {
        let page = try await page()
        let seen = await page.seen()
        #expect(seen == Seen(path: "/settings?tab=2#top", width: 800, height: 600))

        func colour(_ data: Data?, at point: CGPoint) throws -> NSColor {
            let image = try #require(data.flatMap(NSBitmapImageRep.init(data:)))
            let scale = CGFloat(image.pixelsWide) / 800
            return try #require(image.colorAt(x: Int(point.x * scale), y: Int(point.y * scale))?.usingColorSpace(.deviceRGB))
        }
        // Just above the button, where the outline runs.
        let edge = CGPoint(x: 100, y: 28)
        let plain = try colour(await page.picture(), at: edge)
        #expect(plain.redComponent > 0.95 && plain.blueComponent > 0.95)
        _ = try await pointed(at: CGPoint(x: 60, y: 50), on: page)
        let outlined = try colour(await page.picture(), at: edge)
        #expect(outlined != plain)
    }

    @Test func whatFloatsOverThePageMovesNothingThatIsPointedAt() async throws {
        let page = try await page()
        page.view.covered = NSEdgeInsets(top: 50, left: 0, bottom: 100, right: 0)
        try await until { await page.seen()?.height == 450 }
        // The button is where the page says it is, and 50 further down in the window.
        page.startPointing()
        page.view.catcher.clicked(CGPoint(x: 60, y: 100))
        try await until { page.pointed != nil }
        #expect(page.pointed?.selector == "#fold")
        #expect(page.pointed?.y == 30)

        // The picture is of the page alone, without what is under the glass.
        let picture = try #require(await page.picture().flatMap(NSBitmapImageRep.init(data:)))
        #expect(picture.pixelsWide * 450 == picture.pixelsHigh * 800)
        let scale = CGFloat(picture.pixelsWide) / 800
        let edge = try #require(picture.colorAt(x: Int(100 * scale), y: Int(28 * scale))?.usingColorSpace(.deviceRGB))
        #expect(edge.redComponent > edge.blueComponent + 0.3, "the outline is around the button in the picture too")
    }

    @Test func aPageThatScrollsIsToldFromOneThatIsAllInView() async throws {
        let page = try await page()
        await page.measure()
        #expect(page.scrolls)
        #expect(page.isDarkAbove == false && page.isDarkBelow == false)
        _ = try await page.view.web.evaluateJavaScript("document.body.style.height = '100vh'; document.body.style.background = 'linear-gradient(#111, #111 50%, #eee 51%)'; 0")
        try await until {
            await page.measure()
            return !page.scrolls && page.isDarkAbove == true && page.isDarkBelow == false
        }
        // Room taken by what floats there does not make it one that scrolls.
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: 150, right: 0)
        await page.measure()
        #expect(!page.scrolls)
    }

    @Test func aPageALittleTallerThanItsWindowDoesNotGoBackAndForth() async throws {
        let page = try await page()
        let style = "document.body.style.cssText = 'margin: 0; padding-top: 90px; height: 100vh; box-sizing: content-box'; 0"
        _ = try await page.view.web.evaluateJavaScript(style)
        var said: [Bool] = []
        for _ in 0..<6 {
            await page.measure()
            said.append(page.scrolls)
            // What the window does with the answer.
            page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: page.scrolls ? 150 : 0, right: 0)
            try await Task.sleep(for: .milliseconds(80))
        }
        #expect(said == Array(repeating: true, count: 6))

        // One that forbids scrolling has no end to keep clear.
        _ = try await page.view.web.evaluateJavaScript("document.body.style.overflow = 'hidden'; 0")
        await page.measure()
        #expect(!page.scrolls)
    }

    /// Fills the page with this, all in view unless it is `tall`.
    private func fill(_ page: LivePage, tall: Bool = false, with html: String) async throws {
        _ = try await page.view.web.evaluateJavaScript(
            "document.body.style.cssText = 'margin: 0\(tall ? "" : "; height: 100vh; overflow: hidden")'; document.body.innerHTML = `\(html)`; 0")
        await page.measure()
    }

    @Test func theReplyGivesWayToWhatThePageHasAtItsBottom() async throws {
        let page = try await page()
        page.reply = CGSize(width: 760, height: 130)
        // A page that can be clicked anywhere has nothing to use down there.
        try await fill(page, with: "<div onclick=\"0\" style=\"height: 100vh; cursor: pointer\"></div>")
        #expect(!page.isBusyBelow && page.room == .middle)

        func button(_ place: String) -> String { "<button style=\"position: fixed; bottom: 12px; \(place)\">Next</button>" }
        try await fill(page, with: button("left: 20px"))
        #expect(page.isBusyBelow && page.room == .middle, "small, it is not in the way of a button in the corner")
        try await fill(page, with: button("left: 380px"))
        #expect(page.isBusyBelow && page.room == .left)
        // It does not go back and forth between places that are as good.
        try await fill(page, with: button("right: 20px"))
        #expect(page.room == .left)
        try await fill(page, with: button("left: 20px") + button("left: 380px"))
        #expect(page.room == .right)
        #expect(page.view.covered.bottom == 0 && !page.isCramped, "the page is left as it is")

        // One that writes across all of its bottom has to make room itself, and keeps to that.
        try await fill(page, with: "<input style=\"position: fixed; left: 0; bottom: 0; width: 100%; height: 40px\">")
        #expect(page.isCramped)
        page.view.covered = NSEdgeInsets(top: 0, left: 0, bottom: LivePage.smallReply.height, right: 0)
        await page.measure()
        #expect(page.isCramped)
    }

    @Test func aPageThatScrollsDoesNotMoveTheReplyForAButtonThatPasses() async throws {
        let page = try await page()
        page.reply = CGSize(width: 760, height: 130)
        let buttons = "document.body.style.cssText = 'margin: 0'; document.body.innerHTML = '<button style=\"display: block; width: 700px; height: 90px\">Buy</button>'.repeat(20); 0"
        _ = try await page.view.web.evaluateJavaScript(buttons)
        await page.measure()
        #expect(page.scrolls && !page.isBusyBelow && !page.isCramped && page.room == .middle)
    }

    @Test func aPageIsOpenedByTheNameAPersonWouldUse() {
        func address(_ host: String) -> String? {
            LivePage.address(of: Page(port: 5173, connectHost: host, path: "/a?b=1"))?.absoluteString
        }
        #expect(address("127.0.0.1") == "http://localhost:5173/a?b=1")
        #expect(address("::1") == "http://localhost:5173/a?b=1")
        #expect(address("192.0.2.7") == "http://192.0.2.7:5173/a?b=1")
        #expect(address("fe80::1") == "http://[fe80::1]:5173/a?b=1")
    }
}
