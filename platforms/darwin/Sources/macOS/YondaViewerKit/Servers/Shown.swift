import Observation
import YondaCore

/// The pages of this Mac and the other as they were left, and which of this Mac's is before
/// the person. It belongs to the app and not to a window, so that closing the window and
/// opening it again loses none of it.
@MainActor
@Observable
package final class Shown {
    let here: ServersHere
    let pages: ServerPages
    let pagesHere = ServerPages()
    let stills: Stills
    /// The page of this Mac's own that is in the main window.
    private(set) var pageHere: UInt16?
    /// How often the way home was asked for, as far as the main window has followed.
    @ObservationIgnored var homeVisits = 0
    @ObservationIgnored private let session: Session

    package convenience init(session: Session) { self.init(session: session, here: ServersHere()) }

    init(session: Session, here: ServersHere, pages: ServerPages? = nil, stills: Stills? = nil) {
        self.session = session
        self.here = here
        self.pages = pages ?? ServerPages()
        self.stills = stills ?? Stills()
        // There may be no window to hear of it.
        session.turnsThere = { [weak self] in MainActor.assumeIsolated { self?.pageHere = nil } }
        session.managing.letGo = { [weak pages = self.pages] in await pages?.letGo($0) }
        here.managing.letGo = { [weak pagesHere] in await pagesHere?.letGo($0) }
    }

    /// Shows a page of this Mac's own in the main window.
    func show(here port: UInt16) {
        pageHere = port
        session.turnedToPageHere()
    }

    /// Shows neither a page nor a window there.
    func leave() {
        pageHere = nil
        session.leave()
    }
}
