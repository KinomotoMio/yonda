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
    @Environment(\.isFullScreen) private var isFullScreen

    var body: some View {
        ZStack {
            // The page begins below the toolbar, or what it has in its corner could not be
            // reached. Behind the toolbar its own edge goes on.
            EdgeArea(view: page.edge)
                .ignoresSafeArea()
                .opacity(absence == nil && page.problem == nil ? 1 : 0)
            VStack(spacing: 0) {
                WebArea(view: page.view, below: page.isBusyBelow ? 0 : coveredBelow)
                    .overlay(alignment: .top) {
                        EdgeArea(view: page.fade)
                            .frame(height: 18)
                            .opacity(page.isScrolled ? 1 : 0)
                            .animation(.smooth(duration: 0.2), value: page.isScrolled)
                    }
                if page.isBusyBelow { EdgeArea(view: page.foot).frame(height: coveredBelow) }
            }
            // Next to the toolbar the system lays a lighter strip over the page's edge in full
            // screen, as it does for anything that scrolls (`scrollsBelowToolbar`).
            .padding(.top, isFullScreen ? 1 : 0)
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

private struct EdgeArea: NSViewRepresentable {
    let view: PageEdgeView

    func makeNSView(context: Context) -> PageEdgeView { view }
    func updateNSView(_ nsView: PageEdgeView, context: Context) {}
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
