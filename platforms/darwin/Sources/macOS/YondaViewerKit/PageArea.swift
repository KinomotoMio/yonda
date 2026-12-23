import SwiftUI

/// A page that runs on this Mac or the other, in all of the window, or why there is none to
/// see. What can be done with it is on the glass over its top (`PageBar`).
struct PageArea<Back: View, Actions: View>: View {
    let page: LivePage
    let title: String
    var subtitle = ""
    let address: URL?
    var absence: PageAbsence?
    /// How much of the bottom the page has to keep clear.
    var coveredBelow: CGFloat = 0
    @ViewBuilder let back: Back
    @ViewBuilder let actions: Actions

    private var isAbsent: Bool { absence != nil || page.problem != nil }

    var body: some View {
        ZStack {
            WebArea(view: page.view, below: coveredBelow)
                .opacity(isAbsent ? 0 : 1)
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
        .ignoresSafeArea()
        .modifier(
            PageBar(title: title, subtitle: subtitle, page: page, stays: isAbsent) {
                back
            } actions: {
                BarGroup { PageButtons(page: page, address: address) }
                actions
            })
    }
}

/// What stands in for a page that is not there.
struct PageAbsence: Equatable {
    let title: LocalizedStringKey
    let symbol: String
    let reason: LocalizedStringKey
}

private struct WebArea: NSViewRepresentable {
    let view: PointableWebView
    let below: CGFloat

    func makeNSView(context: Context) -> PointableWebView { view }
    func updateNSView(_ nsView: PointableWebView, context: Context) {
        nsView.covered = NSEdgeInsets(top: 0, left: 0, bottom: below, right: 0)
    }
}

/// What can be done with any page.
private struct PageButtons: View {
    let page: LivePage
    let address: URL?
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button("Reload", systemImage: "arrow.clockwise", action: page.reload)
            .labelStyle(.iconOnly)
            .keyboardShortcut("r")
            .help("Load the page again")
        Button("Open in Browser", systemImage: "safari") {
            if let address = page.view.web.url ?? address { openURL(address) }
        }
        .labelStyle(.iconOnly)
        .keyboardShortcut("o")
        .disabled(address == nil)
        .help("Open the page in your browser, where you are signed in")
    }
}
