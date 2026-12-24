import SwiftUI

/// Files of this Mac on their way to the other one, or there and waiting to be pasted.
struct Bringing: Equatable {
    var names: [String]
    var isThere = false

    init(_ files: [URL]) { names = files.map(\.lastPathComponent) }

    /// As much as is copied without a way to stop it or to see how far it is.
    static let most = 200_000_000
    /// Each is copied by itself, which takes a moment however small it is.
    static let mostFiles = 100

    /// Why files cannot be brought, if they cannot. One that is gone is for the copying to
    /// find out.
    static func refusal(of files: [URL]) -> String? {
        if files.count > mostFiles {
            return String(localized: "Those are too many files to copy at once. Choose up to \(mostFiles).")
        }
        let found = files.compactMap {
            try? $0.resolvingSymlinksInPath().resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        }
        if found.contains(where: { $0.isRegularFile == false }) {
            return String(localized: "Folders cannot be copied yet. Choose files.")
        }
        if found.reduce(0, { $0 + ($1.fileSize ?? 0) }) > most {
            return String(localized: "That is too large to drop here. Use yonda drop in a terminal.")
        }
        return nil
    }

    func words(host: String) -> String {
        guard names.count == 1, let name = names.first else {
            return isThere
                ? String(localized: "\(names.count) files are on \(host). Press ⌘V to paste them.")
                : String(localized: "Copying \(names.count) files to \(host)")
        }
        return isThere ? String(localized: "\(name) is on \(host). Press ⌘V to paste it.") : String(localized: "Copying \(name) to \(host)")
    }
}

struct BringingNote: View {
    let bringing: Bringing
    let host: String

    var body: some View {
        HStack(spacing: 8) {
            if bringing.isThere {
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.secondary)
            } else {
                ProgressView().controlSize(.small)
            }
            Text(bringing.words(host: host))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .glassEffect(.regular, in: .capsule)
        .frame(maxWidth: 560)
    }
}
