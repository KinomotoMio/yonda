import SwiftUI

/// A page that runs on this Mac or the other, in all of the window, or why there is none to
/// see. What can be done with it is on the glass over its top (`PageBar`).
struct PageArea<Back: View, Actions: View>: View {
    let page: LivePage
    /// Others that run behind it, to be turned to at once.
    var among: [LivePage] = []
    let title: String
    var subtitle = ""
    let address: URL?
    var absence: PageAbsence?
    /// The Mac it runs on, while that cannot be reached.
    var away: Away?
    /// How much of the bottom the page has to keep clear.
    var coveredBelow: CGFloat = 0
    /// What else is to be said over the page. In one column with what the page has saved, so
    /// that neither covers the other.
    var notes: SessionNotes?
    @ViewBuilder let back: Back
    @ViewBuilder let actions: Actions

    @Environment(\.colorScheme) private var systemScheme

    /// What was asked for in the meantime did not come. The page is there all the same.
    private var problem: String? { away != nil && page.hasPage ? nil : page.problem }
    private var isAbsent: Bool { absence != nil || problem != nil || page.isFile }

    var body: some View {
        ZStack {
            WebArea(front: page.view, all: among.map(\.view), below: coveredBelow, isReplaced: isAbsent)
                .opacity(isAbsent ? 0 : 1)
            if let absence {
                ContentUnavailableView {
                    if let symbol = absence.symbol {
                        Label(absence.title, systemImage: symbol)
                    } else {
                        VStack(spacing: 14) {
                            ProgressView()
                            Text(absence.title)
                        }
                    }
                } description: {
                    Text(absence.reason)
                }
            } else if let problem {
                ContentUnavailableView {
                    Label("The Page Did Not Open", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(problem)
                } actions: {
                    Button("Try Again", action: page.reload)
                }
            } else if page.isFile {
                ContentUnavailableView {
                    Label("This Is a File", systemImage: "doc")
                } description: {
                    Text("It cannot be shown here. Save it to open it in another app.")
                } actions: {
                    Button("Save to Downloads", action: page.saveFile)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // It runs on, and there is nothing to be seen of it that says so.
        .onChange(of: isAbsent) { if isAbsent { page.stopRecording() } }
        .overlay(alignment: .top) {
            VStack(spacing: 8) {
                if let words = away?.words, absence == nil {
                    StillTrying(words: Text(words)).frame(maxWidth: 560).transition(.opacity)
                }
                notes
                DownloadNote(downloads: page.downloads)
            }
            // The one below moves up when the one above goes.
            .animation(.snappy, value: notes?.session.first.bringing)
            .animation(.snappy, value: notes?.session.problem)
            .animation(.snappy, value: notes?.said)
            .animation(.smooth(duration: 0.35), value: away?.words)
            .padding(.top, 2 * PageBar<Back, Actions>.margin + PageBar<Back, Actions>.height)
            .environment(\.colorScheme, isAbsent ? systemScheme : page.isDarkAbove.map { $0 ? .dark : .light } ?? systemScheme)
        }
        .ignoresSafeArea()
        .modifier(
            PageBar(
                title: title, subtitle: subtitle, isDarkAbove: page.isDarkAbove, arrivals: page.arrivals,
                uses: page.uses, look: { Task { await page.look() } }, stays: isAbsent
            ) {
                back
            } actions: {
                BarGroup { PageButtons(page: page, address: address, isReached: away?.words == nil) }
                actions
            })
    }
}

/// A page whose Mac cannot be reached now.
struct Away: Equatable {
    /// Nil at first: it may be over in a moment.
    var words: LocalizedStringKey?
}

/// What stands in for a page that is not there.
struct PageAbsence: Equatable {
    let title: LocalizedStringKey
    /// Nil while something goes on that will be over soon.
    let symbol: String?
    let reason: LocalizedStringKey

    /// There was nothing to be seen of it yet when its Mac went out of reach.
    static func unreached(_ host: String) -> PageAbsence {
        PageAbsence(
            title: "\(host) cannot be reached right now.", symbol: "network.slash",
            reason: "The page appears here as soon as the connection is back.")
    }
}

private struct WebArea: NSViewRepresentable {
    let front: PointableWebView
    let all: [PointableWebView]
    let below: CGFloat
    let isReplaced: Bool

    /// Those behind are covered and not hidden: hidden, a page would stop drawing itself, and
    /// be a moment late when it is turned to.
    final class Pile: NSView {
        override var isFlipped: Bool { true }

        /// What was in here once.
        private let had = NSHashTable<NSView>.weakObjects()

        func show(_ front: PointableWebView, among all: [PointableWebView]) {
            var wanted = all.filter { $0 !== front } + [front]
            // A page that has moved to another window is not taken back by the one it left, which
            // may still be drawn for a moment.
            wanted.removeAll { had.contains($0) && $0.superview !== self && $0.superview is Pile }
            wanted.forEach(had.add)
            guard subviews != wanted else { return }
            let hadKeyboard = (window?.firstResponder as? NSView)?.isDescendant(of: self) ?? false
            for view in subviews where !wanted.contains(where: { $0 === view }) { view.removeFromSuperview() }
            for view in wanted where view.superview !== self {
                view.frame = bounds
                view.autoresizingMask = [.width, .height]
                addSubview(view, positioned: .below, relativeTo: nil)
            }
            sortSubviews({ a, b, front in
                let front = front.map { Unmanaged<NSView>.fromOpaque($0).takeUnretainedValue() }
                return a === front ? .orderedDescending : b === front ? .orderedAscending : .orderedSame
            }, context: Unmanaged.passUnretained(front).toOpaque())
            for view in wanted { view.setAccessibilityHidden(view !== front) }
            if hadKeyboard, front.superview === self { window?.makeFirstResponder(front.web) }
        }

        func letGo() { for view in subviews { view.removeFromSuperview() } }
    }

    func makeNSView(context: Context) -> Pile { Pile() }
    static func dismantleNSView(_ pile: Pile, coordinator: ()) { pile.letGo() }
    func updateNSView(_ pile: Pile, context: Context) {
        pile.show(front, among: all)
        // Behind another it is not in front in any case.
        for view in all + [front] { view.isReplaced = isReplaced }
        for view in all + [front] { view.covered = NSEdgeInsets(top: 0, left: 0, bottom: below, right: 0) }
    }
}

/// What can be done with any page.
private struct PageButtons: View {
    let page: LivePage
    let address: URL?
    let isReached: Bool
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button("Reload", systemImage: "arrow.clockwise", action: page.reload)
            .labelStyle(.iconOnly)
            .keyboardShortcut("r")
            .disabled(!isReached)
            .help("Load the page again")
        Button("Open in Browser", systemImage: "safari") {
            if let address = page.view.web.url ?? address { openURL(address) }
        }
        .labelStyle(.iconOnly)
        .keyboardShortcut("o")
        .disabled(address == nil || !isReached)
        .help("Open the page in your browser, where you are signed in")
    }
}
