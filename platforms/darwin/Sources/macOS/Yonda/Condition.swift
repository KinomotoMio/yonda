import AppKit
import Observation
import UserNotifications
import YondaCore
import YondaHostKit
import YondaSupport
import YondaViewerKit

/// Says what macOS allows this app, and whether it shares, where `yonda doctor` finds it.
/// macOS answers a command in Terminal for Terminal, so only the app can say. It looks and
/// never asks for anything.
@MainActor
final class Condition {
    private let sharing: HostService
    private let calls: Calls
    private let report: AppReport
    private var watches: [Task<Void, Never>] = []
    /// Whether macOS keeps something from the app that it wants.
    private var lacksSomething = false

    init(sharing: HostService, calls: Calls, report: AppReport) {
        self.sharing = sharing
        self.calls = calls
        self.report = report
    }

    func start() {
        guard watches.isEmpty else { return }
        let changes = Observations { [sharing, calls] in
            (sharing.isSharing, sharing.problem, calls.announced)
        }
        watches = [
            // The first of them is how things stand now.
            Task { [weak self] in
                for await _ in changes { await self?.say() }
            },
            // The person may come from System Settings.
            Task { [weak self] in
                for await _ in NotificationCenter.default.notifications(named: NSApplication.didBecomeActiveNotification).map({ _ in }) {
                    await self?.say()
                }
            },
            // What was said long ago is taken for the word of an app that hangs. While something
            // is not allowed the person may be about to allow it, and then asks doctor again.
            Task { [weak self] in
                while !Task.isCancelled {
                    let isSoon = self?.lacksSomething == true
                    try? await Task.sleep(for: .seconds(isSoon ? 5 : 60), tolerance: .seconds(isSoon ? 1 : 10))
                    await self?.say()
                }
            },
        ]
    }

    /// The app is about to quit.
    func withdraw() {
        watches.forEach { $0.cancel() }
        report.withdraw()
    }

    private func say() async {
        // The system only knows applications in a bundle.
        let settings = Bundle.main.bundlePath.hasSuffix(".app") ? await UNUserNotificationCenter.current().notificationSettings() : nil
        let notices = settings.map { Notices($0.authorizationStatus) }
        calls.setAlertsAllowed(notices != .denied)
        let hasBanner = settings.map { $0.alertSetting == .enabled && $0.alertStyle != .none }
        sharing.refreshPermissions()
        lacksSomething =
            notices == .denied || (notices == .allowed && hasBanner == false)
            || (sharing.isSharing && !(sharing.canSeeScreen && sharing.canControl))
        do {
            // Read after the wait, so that of two at once the last to write says the latest.
            try report.say(
                sharing: sharing.isSharing ? .on : sharing.problem == nil ? .off : .failed,
                seesScreen: sharing.canSeeScreen, controls: sharing.canControl,
                notices: notices,
                banner: hasBanner,
                announced: calls.announced?.wasTaken(isAllowedNow: notices == .allowed))
        } catch {
            debugLog("condition: \(message(of: error))")
        }
    }
}
