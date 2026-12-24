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
        _ candidates: [Candidate], canControl: Bool, frames: (pid_t) -> [CGRect]
    ) -> [Candidate] {
        let known = Set(order)
        var reachable: [pid_t: [CGRect]] = [:]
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
                if !known.contains(id) {
                    if reachable[id.process] == nil { reachable[id.process] = frames(id.process) }
                    guard reachable[id.process]?.contains(where: { AccessibilityWindows.isSame($0, window.frame) }) == true
                    else { continue }
                }
            }
            current[id] = window
            if !known.contains(id) {
                if window.isOnScreen { visible.append(id) } else { offscreen.append(id) }
            }
        }
        order = order.filter { current[$0] != nil } + visible + offscreen
        return order.compactMap { current[$0] }
    }
}
