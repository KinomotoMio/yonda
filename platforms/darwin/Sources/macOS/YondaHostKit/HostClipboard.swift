import AppKit
import YondaCore
import YondaSupport

/// This Mac's clipboard, for a client. Several clients ask from threads of their own, and a
/// pasteboard is only safe to use from one at a time.
enum HostClipboard {
    private static let turn = DispatchQueue(label: "yonda.host.clipboard")

    static var changes: UInt64 { turn.sync { UInt64(max(NSPasteboard.general.changeCount, 0)) } }
    static func read() -> Clipboard { turn.sync { Clipboard(reading: .general) } }
    static func put(_ clipboard: Clipboard) { turn.sync { put(clipboard, on: .general, drops: drops) } }

    /// Where files that a client sends arrive.
    private static let drops = FileManager.default.homeDirectoryForCurrentUser.appending(path: ".yonda/drops").path

    /// Files are put there as if copied in Finder, each with its path for what takes only
    /// text. The client names them, and only those it can have sent count.
    static func put(_ clipboard: Clipboard, on pasteboard: NSPasteboard, drops: String) {
        let items = clipboard.files.compactMap { path -> NSPasteboardItem? in
            guard let real = followed(path), let drops = followed(drops), real.hasPrefix(drops + "/") else { return nil }
            let item = NSPasteboardItem()
            item.setString(URL(filePath: real).absoluteString, forType: .fileURL)
            item.setString(real, forType: .string)
            return item
        }
        guard !items.isEmpty else { return clipboard.put(on: pasteboard) }
        pasteboard.clearContents()
        pasteboard.writeObjects(items)
    }

    /// Where a path leads once every link and `..` in it is followed, if there is something.
    private static func followed(_ path: String) -> String? {
        guard let real = realpath(path, nil) else { return nil }
        defer { free(real) }
        return String(cString: real)
    }
}
