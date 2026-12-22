#if os(macOS)
import AppKit
import YondaCore

/// The clipboard as it is carried between machines: text, and a picture if there is one.
extension Clipboard {
    public init(reading pasteboard: NSPasteboard) {
        // A copied file brings its icon along as a picture, which nobody meant to paste.
        let isFile = pasteboard.types?.contains(.fileURL) == true
        self.init(
            text: pasteboard.string(forType: .string),
            png: isFile ? nil : Self.picture(on: pasteboard)?.base64EncodedString())
    }

    private static func picture(on pasteboard: NSPasteboard) -> Data? {
        if let png = pasteboard.data(forType: .png) { return png }
        guard let tiff = pasteboard.data(forType: .tiff) else { return nil }
        return NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:])
    }

    public func put(on pasteboard: NSPasteboard) {
        pasteboard.clearContents()
        if let text { pasteboard.setString(text, forType: .string) }
        if let png, let data = Data(base64Encoded: png) { pasteboard.setData(data, forType: .png) }
    }

    public var isEmpty: Bool { (text ?? "").isEmpty && (png ?? "").isEmpty }
}
#endif
