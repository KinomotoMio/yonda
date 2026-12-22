import AppKit
import YondaCore
import YondaSupport

/// Lets the person copy on one Mac and paste on the other. Nothing is sent until they paste:
/// what they copy here for something else is no business of the host's.
final class SharedClipboard {
    static let key = "shareClipboard"

    private let pasteboard: NSPasteboard
    /// The pasteboard as the host has it too.
    private var shared: Int?

    init(pasteboard: NSPasteboard = .general) {
        self.pasteboard = pasteboard
    }

    private var isOn: Bool { UserDefaults.standard.object(forKey: Self.key) as? Bool ?? true }

    enum Content: Equatable {
        case nothingNew
        case clipboard(Clipboard)
        case tooLarge
    }

    /// What the host has to be given for a paste to be of what was copied here last.
    func toPaste() -> Content {
        guard isOn, pasteboard.changeCount != shared else { return .nothingNew }
        let clipboard = Clipboard(reading: pasteboard)
        guard !clipboard.isEmpty else { return .nothingNew }
        guard isWorthCarrying(clipboard: clipboard) else { return .tooLarge }
        shared = pasteboard.changeCount
        return .clipboard(clipboard)
    }

    func copiedThere(_ clipboard: Clipboard) {
        guard isOn else { return }
        clipboard.put(on: pasteboard)
        shared = pasteboard.changeCount
    }

    /// Another host, or the same one again, which may hold something else by now.
    func forget() { shared = nil }
}
