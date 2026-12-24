import CoreGraphics
import Foundation

/// Candidates have already passed the host's layer, size, title and owner checks.
struct WindowCatalog {
    struct Identity: Hashable {
        let process: pid_t
        let window: CGWindowID
    }

    struct Candidate {
        let id: Identity
        let title: String
        let app: String
        var bundle: String? = nil
        let frame: CGRect
        let isOnScreen: Bool
    }

    // Keep identities only for the lifetime of this sharing service. Titles, geometry
    // and ownership always come from the current ScreenCaptureKit snapshot.
    private var order: [Identity] = []

    mutating func update(
        _ candidates: [Candidate], canControl: Bool, known: (pid_t) -> [AccessibilityWindows.Described]
    ) -> [Candidate] {
        let listed = Set(order)
        var reachable: [pid_t: [AccessibilityWindows.Described]] = [:]
        var current: [Identity: Candidate] = [:]
        var visible: [Identity] = []
        var offscreen: [Identity] = []
        for window in candidates {
            let id = window.id
            guard current[id] == nil else { continue }
            if !window.isOnScreen {
                guard canControl else { continue }
                // AX can omit an entire desktop while a full-screen Space is active.
                // Only new offscreen candidates need independent confirmation.
                if !listed.contains(id) {
                    let windows = reachable[id.process] ?? known(id.process)
                    reachable[id.process] = windows
                    guard AccessibilityWindows.has(id.window, at: window.frame, among: windows) else { continue }
                }
            }
            current[id] = window
            if !listed.contains(id) {
                if window.isOnScreen { visible.append(id) } else { offscreen.append(id) }
            }
        }
        order = order.filter { current[$0] != nil } + visible + offscreen
        return order.compactMap { current[$0] }
    }

    /// These closed. An app may keep a closed window out of sight, and then the system still has
    /// it: it is listed again once it is on screen or accessibility has it.
    mutating func forget(where isOver: (Identity) -> Bool) {
        order.removeAll(where: isOver)
    }
}
