import SwiftUI

/// A page that runs on this Mac or the other, or why there is none to see.
struct PageArea: View {
    /// What stands in for a page that is not there.
    struct Absence: Equatable {
        let title: LocalizedStringKey
        let symbol: String
        let reason: LocalizedStringKey
    }

    let page: LivePage
    var absence: Absence?
    /// How much of the bottom is under what floats over the page there.
    var coveredBelow: CGFloat = 0

    var body: some View {
        ZStack {
            // The toolbar goes on in the colour the page begins with. The page itself keeps
            // below it: run on under it, WebKit fills that part with a colour of its own.
            (page.colours.map { Color(nsColor: $0.top) } ?? Color(nsColor: .windowBackgroundColor))
                .ignoresSafeArea()
                .animation(.smooth(duration: 0.3), value: page.colours)
                .opacity(absence == nil ? 1 : 0)
            WebArea(view: page.view, below: coveredBelow)
                .opacity(absence == nil && page.problem == nil ? 1 : 0)
            if let absence {
                ContentUnavailableView {
                    Label(absence.title, systemImage: absence.symbol)
                } description: {
                    Text(absence.reason)
                }
            } else if let problem = page.problem {
                ContentUnavailableView {
                    Label("The Page Did Not Open", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(problem)
                } actions: {
                    Button("Try Again", action: page.reload)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct WebArea: NSViewRepresentable {
    let view: PointableWebView
    let below: CGFloat

    func makeNSView(context: Context) -> PointableWebView { view }
    func updateNSView(_ nsView: PointableWebView, context: Context) {
        nsView.covered = NSEdgeInsets(top: 0, left: 0, bottom: below, right: 0)
    }
}

/// What can be done with a page, in the toolbar over it.
struct PageButtons: View {
    let page: LivePage
    let address: URL?
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button("Reload", systemImage: "arrow.clockwise", action: page.reload)
            .keyboardShortcut("r")
            .help("Load the page again")
        Button("Open in Browser", systemImage: "safari") {
            if let address = page.view.web.url ?? address { openURL(address) }
        }
        .keyboardShortcut("o")
        .disabled(address == nil)
        .help("Open the page in your browser, where you are signed in")
    }
}
