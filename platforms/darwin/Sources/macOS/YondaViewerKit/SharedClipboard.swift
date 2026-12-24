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
    /// What `shared` was set to for files left to the host, and the state those are from.
    private var left: (shared: Int, files: Int?)?

    private let isShared: () -> Bool
    private var isOn: Bool { isShared() }

    init(
        pasteboard: NSPasteboard = .general,
        isOn: @escaping () -> Bool = { UserDefaults.standard.object(forKey: SharedClipboard.key) as? Bool ?? true }
    ) {
        self.pasteboard = pasteboard
        isShared = isOn
    }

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

    /// The files copied here last, if the host has not been given them, and the state of the
    /// pasteboard that is so.
    func filesToPaste() -> (files: [URL], state: Int)? {
        let state = pasteboard.changeCount
        guard isOn, state != shared,
            let files = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
            !files.isEmpty
        else { return nil }
        return (files, state)
    }

    /// The host has been given files. They are what was on the pasteboard in this state, or,
    /// with none, were dropped: then what was copied here is still what a paste is to be of.
    func gave(filesOf state: Int?) { shared = state }

    /// The host has been given files as above, and while the person is told so the next paste is
    /// to be of them, whatever was copied here.
    func leaveToHost(filesOf state: Int?) {
        shared = pasteboard.changeCount
        left = (pasteboard.changeCount, state)
    }

    /// The person is no longer told so, and has not pasted them.
    func takeBack() {
        if let left, left.shared == shared { gave(filesOf: left.files) }
        left = nil
    }

    func copiedThere(_ clipboard: Clipboard) {
        guard isOn else { return }
        clipboard.put(on: pasteboard)
        shared = pasteboard.changeCount
    }

    /// Another host, or the same one again, which may hold something else by now.
    func forget() { shared = nil }
}
