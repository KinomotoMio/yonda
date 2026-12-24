import AppKit
import Observation
import SwiftUI
import WebKit

/// What a page gives the person to keep: saved to their Downloads folder without a question,
/// as a browser does, and said for a moment at the top of the page.
@MainActor
@Observable
final class PageDownloads: NSObject {
    enum Note: Equatable {
        case saving(String)
        case saved(String)
        case failed(String, String)
    }

    /// Nil while there is nothing to say.
    private(set) var note: Note?
    /// How many files are spoken of at once: those saved since there was last nothing to say.
    private(set) var count = 0
    /// What is read is not taken away under the pointer.
    var isPointedAt = false { didSet { if isPointedAt != oldValue { settle() } } }

    /// Most files are here before anybody could read that they are on their way.
    private static let patience = Duration.milliseconds(500)
    nonisolated static let lingering = Duration.seconds(6)

    private struct Incoming {
        let download: WKDownload
        var file: URL?
        var isSlow = false
    }

    @ObservationIgnored private let folder: URL
    @ObservationIgnored private let lingering: Duration
    @ObservationIgnored private let show: ([URL]) -> Void
    @ObservationIgnored private var incoming: [Incoming] = []
    @ObservationIgnored private var saved: [URL] = []
    @ObservationIgnored private var ending: Task<Void, Never>?
    /// A download refers to its delegate weakly, and outlives the window its page was in.
    private static var busy: Set<PageDownloads> = []
    /// Names that are given away before there is a file of that name, as `folded` has them.
    private static var taken: Set<String> = []

    init(
        folder: URL = .downloadsDirectory, lingering: Duration = PageDownloads.lingering,
        show: @escaping ([URL]) -> Void = { NSWorkspace.shared.activateFileViewerSelecting($0) }
    ) {
        (self.folder, self.lingering, self.show) = (folder, lingering, show)
    }

    func take(_ download: WKDownload) {
        if case .failed = note { note = nil }
        incoming.append(Incoming(download: download))
        Self.busy.insert(self)
        download.delegate = self
        Task { [weak self] in
            try? await Task.sleep(for: Self.patience)
            guard let self, let index = index(of: download) else { return }
            incoming[index].isSlow = true
            tell()
        }
    }

    func showInFinder() { show(saved) }

    func dismiss() {
        ending?.cancel()
        (note, count, saved) = (nil, 0, [])
    }

    /// What a file's name may have on a disk of macOS, in UTF-16.
    private static let longest = 255

    /// `name` in `folder`, or with the first number after it that makes it a new one.
    /// One that is too long for the disk loses the end of its stem.
    static func free(_ name: String, in folder: URL, taken: Set<String> = []) -> URL {
        // The page chooses the name, and not the folder.
        let last = (name as NSString).lastPathComponent
        let name = ["", ".", "..", "/"].contains(last) ? "Download" : last
        // What follows a dot far from the end is no kind of file.
        let isKind = (name as NSString).pathExtension.utf16.count <= 32
        let kind = isKind ? name.dropFirst((name as NSString).deletingPathExtension.count) : ""
        let stem = name.dropLast(kind.count)
        func place(_ number: String) -> URL {
            var stem = stem
            while (stem + number + kind).utf16.count > longest, !stem.isEmpty { stem.removeLast() }
            return folder.appending(path: stem + number + kind, directoryHint: .notDirectory)
        }
        var file = place("")
        var number = 2
        while taken.contains(folded(file)) || (try? file.checkResourceIsReachable()) == true {
            file = place(" \(number)")
            number += 1
        }
        return file
    }

    /// The same for all names that are one name to the disk: to most, "Q.csv" and "q.csv" are.
    static func folded(_ file: URL) -> String { file.path.folding(options: .caseInsensitive, locale: nil) }

    private func index(of download: WKDownload) -> Int? { incoming.firstIndex { $0.download === download } }

    private func ended(_ download: WKDownload, problem: String? = nil) {
        guard let index = index(of: download) else { return }
        let file = incoming.remove(at: index).file
        if let file { Self.taken.remove(Self.folded(file)) }
        if incoming.isEmpty { Self.busy.remove(self) }
        if let problem {
            // What has come of it looks like the file, and is not.
            if let file { try? FileManager.default.removeItem(at: file) }
            let name = file?.lastPathComponent ?? download.originalRequest?.url?.lastPathComponent ?? ""
            ending?.cancel()
            note = .failed(name, problem)
        } else if let file {
            saved.append(file)
            tell()
        }
    }

    private func tell() {
        // It stays until it is dismissed: the person has gone without something.
        if case .failed = note { return }
        count = saved.count + incoming.count
        if let file = incoming.last(where: { $0.isSlow && $0.file != nil })?.file {
            note = .saving(file.lastPathComponent)
        } else if let file = saved.last {
            note = .saved(file.lastPathComponent)
        }
        settle()
    }

    private func settle() {
        ending?.cancel()
        guard case .saved = note, !isPointedAt else { return }
        ending = Task { [weak self, lingering] in
            try? await Task.sleep(for: lingering)
            if !Task.isCancelled { self?.dismiss() }
        }
    }
}

extension PageDownloads: WKDownloadDelegate {
    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
        let file = Self.free(suggestedFilename, in: folder, taken: Self.taken)
        guard let index = index(of: download) else { return nil }
        Self.taken.insert(Self.folded(file))
        incoming[index].file = file
        if incoming[index].isSlow { tell() }
        return file
    }

    func downloadDidFinish(_ download: WKDownload) { ended(download) }

    func download(_ download: WKDownload, didFailWithError error: any Error, resumeData: Data?) {
        ended(download, problem: error.localizedDescription)
    }
}

/// What a page has just saved, on glass at its top.
struct DownloadNote: View {
    let downloads: PageDownloads

    var body: some View {
        ZStack {
            if let note = downloads.note {
                HStack(spacing: 8) {
                    switch note {
                    case .saving(let name):
                        ProgressView().controlSize(.small)
                        Text("Saving \(name)")
                        others
                    case .saved(let name):
                        Image(systemName: "arrow.down.circle.fill").foregroundStyle(.secondary)
                        Text("Saved \(name)")
                        others
                        Button("Show in Finder", action: downloads.showInFinder)
                            .buttonStyle(.plain)
                            .fontWeight(.semibold)
                            .padding(.leading, 4)
                    case .failed(let name, let problem):
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.secondary)
                        Text("\(name) could not be saved: \(problem)").lineLimit(3)
                        Button("Dismiss", systemImage: "xmark", action: downloads.dismiss)
                            .labelStyle(.iconOnly)
                            .buttonStyle(.borderless)
                    }
                }
                .lineLimit(1)
                .truncationMode(.middle)
                .font(.callout)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .glassEffect(.regular, in: .capsule)
                .onHover { downloads.isPointedAt = $0 }
                .onDisappear { downloads.isPointedAt = false }
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .frame(maxWidth: 560)
        .animation(.snappy, value: downloads.note)
    }

    @ViewBuilder private var others: some View {
        if downloads.count > 1 { Text("\(downloads.count) files").foregroundStyle(.secondary).layoutPriority(1) }
    }
}
