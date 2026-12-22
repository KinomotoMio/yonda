import AppKit
import YondaCore
import YondaSupport

/// This Mac's clipboard, for a client. Several clients ask from threads of their own, and a
/// pasteboard is only safe to use from one at a time.
enum HostClipboard {
    private static let turn = DispatchQueue(label: "yonda.host.clipboard")

    static var changes: UInt64 { turn.sync { UInt64(max(NSPasteboard.general.changeCount, 0)) } }
    static func read() -> Clipboard { turn.sync { Clipboard(reading: .general) } }
    static func put(_ clipboard: Clipboard) { turn.sync { clipboard.put(on: .general) } }
}
