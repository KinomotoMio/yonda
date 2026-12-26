import AppKit
import UserNotifications
import YondaCore
import YondaSupport

/// What is asked of the system's notification center, which only answers an application.
@MainActor
protocol NoticeCenter: AnyObject {
    var delegate: (any UNUserNotificationCenterDelegate)? { get set }
    func requestAuthorization(options: UNAuthorizationOptions) async throws -> Bool
    func authorizationStatus() async -> UNAuthorizationStatus
    func add(_ request: UNNotificationRequest) async throws
    func removePendingNotificationRequests(withIdentifiers identifiers: [String])
    func removeDeliveredNotifications(withIdentifiers identifiers: [String])
    func deliveredIdentifiers() async -> [String]
    func setNotificationCategories(_ categories: Set<UNNotificationCategory>)
    func notificationCategories() async -> Set<UNNotificationCategory>
}

extension UNUserNotificationCenter: NoticeCenter {
    func authorizationStatus() async -> UNAuthorizationStatus {
        await notificationSettings().authorizationStatus
    }

    func deliveredIdentifiers() async -> [String] {
        await deliveredNotifications().map(\.request.identifier)
    }
}

/// Calls, and that agents stopped or wait, as the system's notifications. A call can be
/// answered there as far as that needs no page. Following one leads to what it is about.
@MainActor
final class SystemNotices: NSObject, CallNotices, NewsNotices, UNUserNotificationCenterDelegate {
    private weak var calls: Calls?
    private let center: (any NoticeCenter)?
    /// A call has buttons of its own, which the system wants to know of as a kind.
    private var kinds: [String: UNNotificationCategory]

    /// The system only knows applications in a bundle; a bare program does without.
    convenience init(calls: Calls) {
        self.init(calls: calls, center: Bundle.main.bundlePath.hasSuffix(".app") ? UNUserNotificationCenter.current() : nil)
    }

    init(calls: Calls, center: (any NoticeCenter)?) {
        self.calls = calls
        self.center = center
        let mute = UNNotificationAction(identifier: Act.mute.name, title: String(localized: "Mute This Project"))
        kinds = [Self.news: UNNotificationCategory(identifier: Self.news, actions: [mute], intentIdentifiers: [])]
        super.init()
        center?.delegate = self
        center?.setNotificationCategories(Set(kinds.values))
    }

    private static let news = "news"

    // MARK: Calls

    func announce(_ asked: Asked) {
        let content = UNMutableNotificationContent()
        content.title = asked.project
        content.subtitle = [asked.caller, asked.host].compactMap(\.self).joined(separator: " · ")
        content.body = [asked.call.question, asked.call.about].compactMap(\.self).joined(separator: "\n")
        content.sound = .default
        content.threadIdentifier = "calls"
        content.categoryIdentifier = asked.id
        content.userInfo = ["call": Int(asked.call.number), "port": asked.port.map(Int.init) ?? 0, "host": asked.host ?? ""]
        if asked.call.onPicture != nil { content.userInfo["picture"] = true }
        content.userInfo["agent"] = asked.place.agent
        content.userInfo["session"] = asked.place.session
        kinds[asked.id] = UNNotificationCategory(identifier: asked.id, actions: Self.actions(for: asked), intentIdentifiers: [])
        guard let center else {
            calls?.announced = .notAllowed
            return
        }
        Task {
            let isAdded = await add(UNNotificationRequest(identifier: asked.id, content: content, trigger: nil), to: center)
            if isAdded {
                calls?.announced = .taken
            } else {
                calls?.announced = Notices(await center.authorizationStatus()) == .allowed ? .notTaken : .notAllowed
                NSApp?.requestUserAttention(.informationalRequest)
            }
        }
    }

    /// Everything that can be said without seeing the page. That a page is good is not.
    static func actions(for asked: Asked) -> [UNNotificationAction] {
        func button(_ act: Act, _ title: String) -> UNNotificationAction { UNNotificationAction(identifier: act.name, title: title) }
        func field(_ act: Act, _ title: String, _ prompt: String) -> UNNotificationAction {
            UNTextInputNotificationAction(
                identifier: act.name, title: title, options: [], textInputButtonTitle: String(localized: "Send"), textInputPlaceholder: prompt)
        }
        let write = field(.write, String(localized: "Answer…"), String(localized: "Say what you think"))
        let later = button(.later, String(localized: "Not Now"))
        // “Here?” has no meaning without the mark. Open the picture before answering it.
        if asked.call.onPicture != nil { return [later] }
        switch asked.call.wants {
        case .nothing:
            return [button(.noted, String(localized: "Got It")), write]
        case .hands:
            return [
                button(.done, String(localized: "Done")),
                field(.cannot, String(localized: "Cannot Be Done…"), String(localized: "What is in the way?")), later,
            ]
        case .answer:
            return asked.call.options.enumerated().map { button(.option($0.offset), $0.element) } + [write, later]
        }
    }

    func takeBack(_ identifiers: [Asked.ID]) {
        for identifier in identifiers { kinds[identifier] = nil }
        remove(identifiers)
    }

    // MARK: Agents that stopped or wait

    func announce(_ news: [AgentNotice]) {
        guard let center, let first = news.first else { return }
        let content = UNMutableNotificationContent()
        content.threadIdentifier = Self.news
        // What went well can be read later. An agent that is held up can go on sooner.
        content.sound = news.contains(where: \.isHeldUp) ? .default : nil
        if news.count == 1 {
            content.title = first.title
            content.subtitle = [first.status, first.host].compactMap(\.self).joined(separator: " · ")
            content.body = first.words ?? ""
            content.categoryIdentifier = first.name == nil ? "" : Self.news
            content.userInfo = ["news": first.id, "project": first.name ?? ""]
        } else {
            content.title = String(localized: "News from \(news.count) agents")
            content.body = news.prefix(4).map { "\($0.title): \($0.isHeldUp ? $0.status : $0.words ?? $0.status)" }
                .map { $0.split(separator: "\n").joined(separator: " ") }
                .map { $0.count > 70 ? $0.prefix(69) + "…" : $0 }.joined(separator: "\n")
            content.userInfo = ["news": ""]
        }
        Task { _ = await add(UNNotificationRequest(identifier: AgentNews.identifier(of: news), content: content, trigger: nil), to: center) }
    }

    func takeBack(news identifiers: [String]) { remove(identifiers) }

    func keepOnly(news identifiers: Set<String>) {
        guard let center else { return }
        Task {
            // Those of the other Mac are not known yet, and may still stand.
            let old = await center.deliveredIdentifiers().filter {
                $0.hasPrefix("notices/") || ($0.hasPrefix("notice//") && !identifiers.contains($0))
            }
            if !old.isEmpty { center.removeDeliveredNotifications(withIdentifiers: old) }
        }
    }

    // MARK: The system

    /// Whether the system took it. If it did not, the app says why.
    private func add(_ request: UNNotificationRequest, to center: any NoticeCenter) async -> Bool {
        do {
            // Asked with the first of them, when the reason is plain to see.
            if try await center.requestAuthorization(options: [.alert, .sound]) {
                calls?.unannounced = nil
                center.setNotificationCategories(Set(kinds.values))
                // Set in its own time. Once it answers it knows them, and shows the buttons.
                _ = await center.notificationCategories()
                try await center.add(request)
                return true
            }
        } catch {
            debugLog("notification \(request.identifier): \(error)")
        }
        // Not even asked about, an app without a developer's signature is outside the
        // Applications folder. A link to it from there does not count.
        calls?.unannounced =
            await center.authorizationStatus() == .notDetermined
            ? String(localized: "To be notified, move Yonda into the Applications folder")
            : String(localized: "To be notified, allow Yonda in System Settings, under Notifications")
        return false
    }

    private func remove(_ identifiers: [String]) {
        center?.removePendingNotificationRequests(withIdentifiers: identifiers)
        center?.removeDeliveredNotifications(withIdentifiers: identifiers)
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let about = About(response.notification.request.content.userInfo)
        let (action, typed) = (response.actionIdentifier, (response as? UNTextInputNotificationResponse)?.userText)
        if let about { await followed(about, by: action, typed: typed) }
    }

    /// What a notification was about, as it was written into it.
    enum About: Equatable, Sendable {
        case call(Asked.ID, CallPlace)
        /// One notice and its project, or several.
        case news(AgentNotice.ID?, project: String?)

        init?(_ info: [AnyHashable: Any]) {
            func text(_ key: String) -> String? { (info[key] as? String).flatMap { $0.isEmpty ? nil : $0 } }
            if info["news"] != nil {
                self = .news(text("news"), project: text("project"))
            } else if let number = (info["call"] as? Int).flatMap(UInt32.init(exactly:)) {
                let port = (info["port"] as? Int).flatMap(UInt16.init(exactly:)) ?? 0
                let host = text("host")
                let place = port == 0
                    ? CallPlace(host: host, number: number, picture: info["picture"] as? Bool == true)
                    : CallPlace(host: host, port: port, agent: text("agent"), session: text("session"))
                self = .call("\(host ?? "")/\(number)", place)
            } else {
                return nil
            }
        }
    }

    func followed(_ about: About, by action: String, typed: String?) async {
        guard let calls, action != UNNotificationDismissActionIdentifier else { return }
        let act = Act(action)
        switch about {
        case .call(let id, let place):
            let typed = typed ?? ""
            switch act {
            case nil: calls.show(id, at: place)
            case .write where typed.isEmpty, .mute: calls.show(id, at: place)
            case .write: await calls.hand(.said(typed), to: id, at: place)
            case .cannot: await calls.hand(.cannot(typed), to: id, at: place)
            case .done: await calls.hand(.done(), to: id, at: place)
            case .noted: await calls.hand(.noted, to: id, at: place)
            case .option(let index):
                guard let options = await calls.find(id)?.call.options, options.indices.contains(index) else { return calls.show(id, at: place) }
                await calls.hand(.chose(options[index]), to: id, at: place)
            case .later:
                guard let asked = await calls.find(id), (try? await calls.putOff(asked, for: Later.hour.seconds())) != nil else {
                    return calls.show(id, at: place)
                }
            }
        case .news(let id, let project):
            if act == .mute, let project { return calls.news.set(project, muted: true) }
            await calls.news.look()
            if let item = id.flatMap(calls.news.item) { await calls.follow(item) } else { calls.showHome() }
        }
    }

    /// The buttons of a notification.
    enum Act: Equatable {
        case option(Int), write, done, cannot, noted, later, mute

        var name: String {
            switch self {
            case .option(let index): "option \(index)"
            case .write: "write"
            case .done: "done"
            case .cannot: "cannot"
            case .noted: "noted"
            case .later: "later"
            case .mute: "mute"
            }
        }

        init?(_ name: String) {
            let all: [Act] = [.write, .done, .cannot, .noted, .later, .mute] + (0..<4).map(Act.option)
            guard let found = all.first(where: { $0.name == name }) else { return nil }
            self = found
        }
    }
}

extension Notices {
    public init(_ status: UNAuthorizationStatus) {
        self =
            switch status {
            case .authorized, .provisional: .allowed
            case .denied: .denied
            case .notDetermined: .notAsked
            default: .unknown
            }
    }
}
