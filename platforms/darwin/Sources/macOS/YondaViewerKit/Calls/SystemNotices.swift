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
}

extension UNUserNotificationCenter: NoticeCenter {
    func authorizationStatus() async -> UNAuthorizationStatus {
        await notificationSettings().authorizationStatus
    }
}

/// Calls as the system's notifications. Following one shows the page it is about.
@MainActor
final class SystemNotices: NSObject, CallNotices, UNUserNotificationCenterDelegate {
    private weak var calls: Calls?
    private let center: (any NoticeCenter)?

    /// The system only knows applications in a bundle; a bare program does without.
    convenience init(calls: Calls) {
        self.init(calls: calls, center: Bundle.main.bundlePath.hasSuffix(".app") ? UNUserNotificationCenter.current() : nil)
    }

    init(calls: Calls, center: (any NoticeCenter)?) {
        self.calls = calls
        self.center = center
        super.init()
        center?.delegate = self
    }

    func announce(_ asked: Asked) {
        guard let center else {
            calls?.announced = .notAllowed
            return
        }
        let content = UNMutableNotificationContent()
        content.title = asked.project
        content.subtitle = [asked.caller, asked.host].compactMap(\.self).joined(separator: " · ")
        content.body = asked.call.question
        content.sound = .default
        content.userInfo = ["port": Int(asked.place.port), "host": asked.host ?? ""]
        let request = UNNotificationRequest(identifier: asked.id, content: content, trigger: nil)
        Task {
            do {
                // Asked with the first call, when the reason is plain to see.
                if try await center.requestAuthorization(options: [.alert, .sound]) {
                    calls?.unannounced = nil
                    try await center.add(request)
                    calls?.announced = .taken
                    return
                }
            } catch {
                debugLog("call \(asked.id): \(error)")
            }
            let status = await center.authorizationStatus()
            calls?.announced = Notices(status) == .allowed ? .notTaken : .notAllowed
            // Not even asked about, an app without a developer's signature is outside the
            // Applications folder. A link to it from there does not count.
            calls?.unannounced =
                status == .notDetermined
                ? String(localized: "To be notified of calls, move Yonda into the Applications folder")
                : String(localized: "To be notified of calls, allow Yonda in System Settings, under Notifications")
            NSApp?.requestUserAttention(.informationalRequest)
        }
    }

    func takeBack(_ identifiers: [Asked.ID]) {
        center?.removePendingNotificationRequests(withIdentifiers: identifiers)
        center?.removeDeliveredNotifications(withIdentifiers: identifiers)
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list, .sound]
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        let about = response.notification.request.content.userInfo
        guard let port = (about["port"] as? Int).flatMap(UInt16.init(exactly:)) else { return }
        let host = (about["host"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        await MainActor.run { calls?.wanted = CallPlace(host: host, port: port) }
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
