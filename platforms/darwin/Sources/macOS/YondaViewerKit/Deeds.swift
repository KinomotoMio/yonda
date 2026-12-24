import Foundation
import Observation
import YondaCore

/// Stopping a server, closing a window and quitting an application of one Mac: what the person
/// is asked first, what is going on, and what came of it. Each is kept by the process or the
/// window it was asked for, and never by what is shown by then. Lives on the main thread.
@Observable
final class Deeds {
    /// The words are those of the messages between the Macs.
    enum Act: String {
        case close, quit
    }

    enum Question: Equatable {
        case stop(DevServer, forced: Bool)
        /// `agents` are at work in the application of the window, and maybe in it.
        case close(WindowInfo, agents: [String])
        /// `agents` as above, or nil while nobody has looked for them.
        case quit(WindowInfo, agents: [String]?)
    }

    /// What came of something, and what can be done about it.
    struct Said: Equatable {
        enum Offer: Equatable {
            case force(DevServer)
            /// The window in which something is asked.
            case show(WindowInfo)
            /// The window that is on another desktop.
            case open(WindowInfo)
        }

        var words: String
        var offer: Offer?
        /// The window it is about. With that it has nothing more to say.
        var window: UInt32?
        /// One that is said again is another one.
        fileprivate(set) var number = 0
    }

    /// Nothing was sent, since there was no way to send it.
    struct NotReached: Error {}

    /// A process, whatever port it is seen on. Its number alone may be another's by now.
    private struct Process: Hashable {
        let pid: Int32
        let started: UInt64

        init?(_ server: DevServer) {
            guard let started = server.started else { return nil }
            (pid, self.started) = (server.pid, started)
        }
    }

    private struct Acting: Equatable {
        let act: Act
        let window: WindowInfo

        /// Quitting goes for every window of the application.
        func concerns(_ other: WindowInfo) -> Bool {
            other.id == window.id || (act == .quit && other.kind == .window && Deeds.application(of: other) == Deeds.application(of: window))
        }

        var unknown: String {
            switch act {
            case .close: String(localized: "Whether “\(window.shortTitle)” closed is not known yet. The list will show it.")
            case .quit: String(localized: "Whether \(window.app) quit is not known yet. The list will show it.")
            }
        }
    }

    private(set) var question: Question? {
        didSet { if question != nil { askedIn = inUse() } }
    }
    /// The window it is asked in, and stays in.
    private(set) var askedIn = ViewerPlace.main
    private(set) var said: Said?
    /// Said while there was still something to do about the one before.
    private var unsaid: [Said] = []
    private var stopping: Set<Process> = []
    /// They ended, and are still in the list of a moment ago.
    private var stopped: Set<Process> = []
    /// In the order they were asked for: the other Mac does one after the other.
    private var acting: [Acting] = []
    private var acted: [Acting] = []

    /// How the Mac is called in a sentence.
    @ObservationIgnored var name: () -> String = { "" }
    @ObservationIgnored var stop: (DevServer, _ forced: Bool) async throws -> Stopped = { _, _ in throw NotReached() }
    /// Has the answer come to `answered`.
    @ObservationIgnored var act: (WindowInfo, Act, _ sure: Bool) throws -> Void = { _, _, _ in throw NotReached() }
    /// Whether the Mac can be told to stop something right now.
    @ObservationIgnored var isReached: () -> Bool = { true }
    /// Whether the connection that windows are reached over carries anything right now.
    @ObservationIgnored var isCarrying: () -> Bool = { true }
    /// Closes the pages of these ports that are open here. A server that ends properly waits
    /// for its connections, and those would be what holds it up.
    @ObservationIgnored var letGo: ([UInt16]) async -> Void = { _ in }
    /// Brings the list of what is running up to date, where it does not come by itself.
    @ObservationIgnored var look: () async -> Void = {}
    @ObservationIgnored var open: (WindowInfo) -> Void = { _ in }
    /// Has the list of windows come to `listed` anew.
    @ObservationIgnored var list: () -> Void = {}
    /// The window of the viewer that the person is in.
    @ObservationIgnored var inUse: () -> ViewerPlace = { .main }
    /// The windows there whose picture is shown here.
    @ObservationIgnored var shown: () -> Set<UInt32> = { [] }
    /// The one in the window of the viewer that the person is in, if it has one.
    @ObservationIgnored var before: () -> UInt32? = { nil }

    /// After how many seconds without an answer about a window the person is told so, counted
    /// from when it is its turn. The answer still counts when it comes.
    @ObservationIgnored var patience = 8.0
    /// For how many seconds a list may still show what has ended.
    @ObservationIgnored var lag = 5.0

    /// Questions that came up while another was before the person.
    @ObservationIgnored private var later: [Question] = []
    @ObservationIgnored private var servers: Set<Process>?
    @ObservationIgnored private var windows: [WindowInfo] = []
    @ObservationIgnored private var waiting: DispatchWorkItem?
    /// Goes up when nothing that was asked for before is of any concern.
    @ObservationIgnored private var era = 0
    @ObservationIgnored private var count = 0

    // MARK: What is going on

    func isStopping(_ server: DevServer) -> Bool {
        Process(server).map { stopping.contains($0) || stopped.contains($0) } ?? false
    }

    /// What is being done to a window, also where it is asked of another one of its application.
    func act(on window: WindowInfo) -> Act? {
        (acting + acted).first { $0.concerns(window) }?.act
    }

    func canStop(_ server: DevServer) -> Bool { server.started != nil && !isStopping(server) }

    /// What can be done to a window, as its Mac offers it.
    func acts(on window: WindowInfo) -> [Act] {
        guard window.kind == .window, act(on: window) == nil, isCarrying() else { return [] }
        return [Act.close, .quit].filter { window.deeds.contains($0.rawValue) }
    }

    // MARK: What the person wants

    func askToStop(_ server: DevServer) {
        if canStop(server) { ask(.stop(server, forced: false)) }
    }

    /// Closing asks nothing by itself: two steps led there, and an application asks about what
    /// is not saved.
    func close(_ window: WindowInfo) {
        if acts(on: window).contains(.close) { begin(.close, window, sure: false) }
    }

    func askToQuit(_ window: WindowInfo) {
        if acts(on: window).contains(.quit) { ask(.quit(window, agents: nil)) }
    }

    /// The person says yes to this question, whatever has become of the thing meanwhile: the
    /// Mac it is on looks whether it is still the one that was seen.
    func confirm(_ question: Question) {
        answer()
        switch question {
        case .stop(let server, let forced): begin(stopping: server, forced: forced)
        case .close(let window, _): begin(.close, window, sure: true)
        case .quit(let window, let agents): begin(.quit, window, sure: agents != nil)
        }
    }

    /// The question before the person is answered, with yes or no.
    func answer() {
        question = nil
        guard !later.isEmpty else { return }
        // The one before has to leave the window first.
        after(0.4) { deeds in
            if deeds.question == nil, !deeds.later.isEmpty { deeds.question = deeds.later.removeFirst() }
        }
    }

    /// A window of the viewer was closed, and what was asked in it goes unanswered.
    func gone(_ window: ViewerPlace) {
        if question != nil, askedIn == window { answer() }
    }

    func take(_ offer: Said.Offer) {
        next()
        switch offer {
        case .force(let server): ask(.stop(server, forced: true))
        case .show(let window), .open(let window): open(window)
        }
    }

    func dismiss() { next() }

    private func ask(_ next: Question) {
        if question == nil { question = next } else if question != next, !later.contains(next) { later.append(next) }
    }

    private func say(_ words: String, _ offer: Said.Offer? = nil, window: UInt32? = nil) {
        count += 1
        let new = Said(words: words, offer: offer, window: window, number: count)
        if said?.offer == nil { said = new } else { unsaid.append(new) }
    }

    private func next() { said = unsaid.isEmpty ? nil : unsaid.removeFirst() }

    /// Those have nothing more to say.
    private func takeBack(where isOver: (Said) -> Bool) {
        unsaid.removeAll(where: isOver)
        if said.map(isOver) == true { next() }
    }

    // MARK: Stopping

    private func begin(stopping server: DevServer, forced: Bool) {
        guard canStop(server), let process = Process(server) else { return }
        takeBack { $0.offer == nil || $0.offer == .force(server) }
        // Before its page is closed, which may have something on it that was not sent.
        guard isReached() else { return say(Self.notReached) }
        stopping.insert(process)
        let era = era
        Task { @MainActor [weak self] in
            await self?.letGo([server.port] + server.along)
            guard let stop = self?.stop else { return }
            let result: Result<Stopped, Error>
            do { result = .success(try await stop(server, forced)) } catch { result = .failure(error) }
            // Whether it is still listed is part of what there is to say.
            await self?.look()
            guard let self, era == self.era else { return }
            stopping.remove(process)
            ended(server, process, forced, result)
        }
    }

    private func ended(_ server: DevServer, _ process: Process, _ forced: Bool, _ result: Result<Stopped, Error>) {
        let isListed = servers?.contains(process) ?? true
        switch result {
        case .failure(is NotReached): say(Self.notReached)
        case .failure: say(Self.unknown(server))
        case .success(let came):
            if [.closed, .gone, .other].contains(came.came), isListed {
                stopped.insert(process)
                after(lag) { $0.stopped.remove(process) }
            }
            if let said = Self.said(of: came, server, forced: forced, isListed: isListed, on: name()) { say(said.words, said.offer) }
        }
    }

    private static var notReached: String { String(localized: "The other Mac cannot be reached right now.") }
    private static func unknown(_ server: DevServer) -> String {
        String(localized: "Whether “\(server.fullName)” stopped is not known yet. The list will show it.")
    }

    /// Nothing, where the page or the tile that leaves says it all.
    static func said(of stopped: Stopped, _ server: DevServer, forced: Bool, isListed: Bool, on name: String) -> Said? {
        // By name: the person may be elsewhere by now, or have stopped several.
        let port = String(server.port), it = server.fullName
        var said: Said?
        switch stopped.came {
        case .closed: said = stopped.also.isEmpty ? nil : Said(words: String(localized: "“\(it)” stopped."))
        // The person was told that it had not stopped, and pressed once more.
        case .gone: said = forced ? Said(words: String(localized: "Nothing is served on port \(port) any more.")) : nil
        case .again: said = Said(words: String(localized: "“\(it)” was started again. Something on \(name) keeps it running."))
        case .still where isListed:
            said = Said(words: String(localized: "“\(it)” has not stopped yet."), offer: forced ? nil : .force(server))
        // Forcing would find nobody on the port, and touch nothing.
        case .still:
            said = Said(words: String(localized: "Port \(port) is closed. What started the server is still running and may start it again."))
        case .agent: said = Said(words: String(localized: "An agent is at work inside “\(it)”. It was left running."))
        case .other: said = Said(words: String(localized: "Something else is served on port \(port) now. Nothing was stopped."))
        case .refused: said = Said(words: String(localized: "Yonda does not stop “\(it)”."))
        case .unknown: said = Said(words: unknown(server))
        }
        if let before = said, !stopped.also.isEmpty {
            let ports = stopped.also.map(String.init).listed
            said?.words = String(localized: "\(before.words) What was started with it ended too: \(ports).")
        }
        return said
    }

    /// What is running there now, or nil while that is not known.
    func serving(_ running: [DevServer]?) {
        servers = running.map { Set($0.compactMap(Process.init)) }
        guard let servers else { return }
        if !stopped.isSubset(of: servers) { stopped.formIntersection(servers) }
        // It ended after all.
        takeBack {
            guard case .force(let server) = $0.offer, let process = Process(server) else { return false }
            return !servers.contains(process)
        }
    }

    // MARK: Closing and quitting

    private func begin(_ act: Act, _ window: WindowInfo, sure: Bool) {
        guard self.act(on: window) == nil else { return }
        takeBack { $0.offer == nil || $0.window == window.id }
        // It would get there once the connection is back, when nobody expects it any more.
        guard isCarrying() else { return say(Self.notReached) }
        do {
            try self.act(window, act, sure)
            acting.append(Acting(act: act, window: window))
            if acting.count == 1 { wait() }
        } catch {
            say(Self.notReached)
        }
    }

    /// Gives the first of them its time. The next has its own once this one is answered.
    private func wait() {
        waiting?.cancel()
        guard let first = acting.first else { return }
        // It may be under way there all the same, so nothing is said to have failed.
        let over = DispatchWorkItem { [weak self] in
            if self?.windows.contains(where: first.concerns) == true { self?.say(first.unknown, window: first.window.id) }
        }
        waiting = over
        DispatchQueue.main.asyncAfter(deadline: .now() + patience, execute: over)
    }

    /// What the other Mac says came of it. Returns whether the window is gone.
    @discardableResult
    func answered(window: UInt32, what: String, came: ActCame, message: String?) -> Bool {
        guard let index = acting.firstIndex(where: { $0.window.id == window && $0.act.rawValue == what }) else { return false }
        let one = acting.remove(at: index)
        wait()
        takeBack { $0.window == window }
        let app = one.window.app
        let before = before(), inView = windows.first { $0.id == before }
        switch came {
        case .done, .gone:
            guard windows.contains(where: one.concerns) else { return false }
            acted.append(one)
            after(lag) { $0.acted.removeAll { $0 == one } }
            return true
        case .agent:
            let agents = (message ?? "").split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            ask(one.act == .close ? .close(one.window, agents: agents) : .quit(one.window, agents: agents))
        case .asks:
            // Of a window it is in its picture. An application that is to quit may ask in any of
            // its windows, or in one of its own that has no title and is not listed. The display
            // shows it wherever it is, and the first is where that is likeliest.
            let place = one.act == .close ? one.window : windows.first { $0.kind == .display } ?? one.window
            let isInView = inView.map { $0.id == place.id || $0.kind == .display } ?? false
            say(String(localized: "\(app) asks something first."), isInView ? nil : .show(place), window: window)
        case .elsewhere where one.act == .close && !shown().contains(window):
            say(String(localized: "“\(one.window.shortTitle)” cannot be reached there now. It may be on another desktop or behind another tab."), .open(one.window), window: window)
        case .unknown: say(one.unknown, window: window)
        case .stays, .elsewhere:
            let words = one.act == .close ? String(localized: "“\(one.window.shortTitle)” is still open.") : String(localized: "\(app) is still running.")
            let reason = message.flatMap(Self.reason)
            // A Chinese full stop has its space in it.
            say([words, reason].compactMap(\.self).joined(separator: words.hasSuffix("。") ? "" : " "), window: window)
            // The other Mac has waited for a few seconds only, and some take longer.
            after(lag) { $0.list() }
        }
        return false
    }

    /// What the other Mac gives as the reason, in the language of the person. One that is not
    /// known here is left out: that nothing came of it is said all the same.
    static func reason(_ message: String) -> String? {
        switch message {
        case "The host is locked.": String(localized: "That Mac is locked.")
        case "Two windows look the same.": String(localized: "Another window looks just like it.")
        case "The application does not answer.": String(localized: "The application does not answer.")
        case "The window has no close button.": String(localized: "It has no close button.")
        case "The application does not show its menu.": String(localized: "Its menu cannot be reached.")
        case "The application has no Quit in its menu.": String(localized: "It has no Quit in its menu.")
        default: nil
        }
    }

    /// Which windows there are now.
    func listed(_ windows: [WindowInfo]) {
        self.windows = windows
        acted.removeAll { one in !windows.contains(where: one.concerns) }
        takeBack { said in said.window.map { window in !windows.contains { $0.id == window } } ?? false }
    }

    static func application(of window: WindowInfo) -> String { window.bundle ?? window.app }

    // MARK: When the connection ends

    /// No answer about a window comes any more.
    func forgetWindows() {
        waiting?.cancel()
        let unanswered = acting
        (acting, acted, windows) = ([], [], [])
        func isOfAWindow(_ question: Question) -> Bool { if case .stop = question { false } else { true } }
        later.removeAll(where: isOfAWindow)
        if question.map(isOfAWindow) == true { answer() }
        takeBack {
            switch $0.offer {
            case .show, .open: true
            case .force, nil: false
            }
        }
        // What was begun there is finished.
        if let last = unanswered.last { say(unanswered.map(\.unknown).joined(separator: " "), window: last.window.id) }
    }

    /// The person has left this Mac.
    func forget() {
        era += 1
        later = []
        forgetWindows()
        (question, said, unsaid, servers) = (nil, nil, [], nil)
        (stopping, stopped) = ([], [])
    }

    private func after(_ seconds: Double, _ then: @escaping (Deeds) -> Void) {
        let era = era
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
            if let self, era == self.era { then(self) }
        }
    }
}

extension Deeds.Question {
    func title(on name: String) -> String {
        switch self {
        case .stop(let server, _): String(localized: "Stop “\(server.fullName)” on \(name)?")
        case .close(let window, _): String(localized: "Close “\(window.shortTitle)” of \(window.app)?")
        case .quit(let window, _): String(localized: "Quit \(window.app) on \(name)?")
        }
    }

    /// What it leads to, a sentence for each.
    func words(on name: String) -> String {
        switch self {
        case .stop(_, forced: true): return String(localized: "What it has not saved is lost.")
        case .stop(let server, _):
            var words = [String(localized: "Port \(String(server.port)) closes. To have it back, start it on \(name) or ask your agent.")]
            if !server.along.isEmpty {
                words.append(String(localized: "It also serves \(server.along.map(String.init).listed)."))
            }
            if let agent = server.agent { words.append(String(localized: "\(agent) started it and may start it again.")) }
            return words.joined(separator: "\n")
        case .close(let window, let agents):
            let names = agents.listed
            return agents.count > 1
                ? String(localized: "\(names) are at work in \(window.app) and may be in this window.")
                : String(localized: "\(names.isEmpty ? String(localized: "An agent") : names) is at work in \(window.app) and may be in this window.")
        case .quit(let window, let agents?):
            return agents.count > 1
                ? String(localized: "\(agents.listed) are at work in \(window.app) and end with it.")
                : String(localized: "\(agents.first ?? String(localized: "An agent")) is at work in \(window.app) and ends with it.")
        case .quit: return String(localized: "Its windows close, and what runs in them ends.")
        }
    }

    var yes: String {
        switch self {
        case .stop(_, let forced): forced ? String(localized: "Force Stop") : String(localized: "Stop")
        case .close: String(localized: "Close")
        case .quit: String(localized: "Quit")
        }
    }
}

extension DevServer {
    /// With the branch, which tells two worktrees apart.
    fileprivate var fullName: String { project ?? process }
}

extension WindowInfo {
    /// Its title, short enough for a sentence. The ends of it tell most.
    fileprivate var shortTitle: String { title.count > 48 ? "\(title.prefix(28))…\(title.suffix(16))" : title }
}

extension [String] {
    /// In the language of the sentence they are put into, which need not be that of the region.
    fileprivate var listed: String {
        formatted(.list(type: .and).locale(Locale(identifier: Bundle.main.preferredLocalizations.first ?? "en")))
    }
}
