import AppKit
import SwiftUI
import YondaCore

/// What can be done with a page or a server, the same wherever it is offered. What cannot be
/// done is not in it.
struct PageEntries: View {
    enum Entry { case open, apart, browser, copy, stop }

    let address: URL?
    /// Nil where it is open already, with a button for the browser beside it.
    var open: (() -> Void)?
    /// Nil where it has a window of its own.
    var openApart: (() -> Void)?
    /// Whether a browser would find it.
    var isReached = true
    var stop: (() -> Void)?
    @Environment(\.openURL) private var openURL

    var entries: [Entry] {
        [open == nil ? nil : .open, openApart == nil ? nil : .apart, open == nil || address == nil || !isReached ? nil : .browser, address == nil ? nil : .copy, stop == nil ? nil : .stop]
            .compactMap(\.self)
    }

    var body: some View {
        ForEach(entries, id: \.self) { entry in
            switch entry {
            case .open: Button("Open") { open?() }
            case .apart: Button("Open in New Window") { openApart?() }
            case .browser: Button("Open in Browser") { if let address { openURL(address) } }
            case .copy:
                Button("Copy Address") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(address?.absoluteString ?? "", forType: .string)
                }
            case .stop:
                if entries.count > 1 { Divider() }
                Button("Stop…") { stop?() }
            }
        }
    }
}

extension PageEntries {
    /// Those of a server that runs, on this Mac or the other.
    init(server: DevServer, managing: Deeds, open: (() -> Void)?, openApart: (() -> Void)? = nil) {
        let isStopping = managing.isStopping(server)
        self.init(
            address: server.address, open: isStopping ? nil : open, openApart: isStopping ? nil : openApart, isReached: managing.isReached(),
            stop: managing.canStop(server) && managing.isReached() ? { managing.askToStop(server) } : nil)
    }
}

/// What can be done with a window of the other Mac, or with one of its displays.
struct WindowEntries: View {
    enum Entry { case open, apart, close, quit }

    let window: WindowInfo
    let managing: Deeds
    /// The Mac it is on, where that is not plain from what is around it.
    var place: String?
    /// Nil where it is shown already.
    var open: (() -> Void)?
    /// Nil where it has a window of its own.
    var openApart: (() -> Void)?

    var entries: [Entry] {
        let acts = managing.acts(on: window), isEnding = managing.act(on: window) != nil
        return [open == nil || isEnding ? nil : .open, openApart == nil || isEnding ? nil : .apart, acts.contains(.close) ? .close : nil, acts.contains(.quit) ? .quit : nil]
            .compactMap(\.self)
    }

    var body: some View {
        ForEach(entries, id: \.self) { entry in
            switch entry {
            case .open:
                Button("Open") { open?() }
                if entries.count > 1, !entries.contains(.apart) { Divider() }
            case .apart:
                Button("Open in New Window") { openApart?() }
                if entries.last != .apart { Divider() }
            case .close:
                let title: LocalizedStringKey = place.map { "Close Window on \($0)" } ?? "Close Window"
                Button(title) { managing.close(window) }
            case .quit: Button("Quit \(window.app)…") { managing.askToQuit(window) }
            }
        }
    }
}

/// The three dots that open the entries, for whoever does not think of the other mouse button.
struct MoreMenu<Entries: View>: View {
    @ViewBuilder let entries: Entries

    var body: some View {
        Menu("More Actions", systemImage: "ellipsis") { entries }
            .labelStyle(.iconOnly)
            .menuStyle(.button)
            .menuIndicator(.hidden)
    }
}

/// That something is being ended, in the place of what is said of it otherwise.
struct UnderWay: View {
    let words: String

    var body: some View {
        HStack(spacing: 5) {
            ProgressView().controlSize(.mini)
            Text(verbatim: words)
        }
    }
}
