import Foundation
import Observation
import YondaCore

/// The pages in the window of a call: the one it is about, or every version of it. All of them
/// run, so that going from one to the next is only a glance, and one is in front.
@MainActor
@Observable
final class CallPages {
    private(set) var all: [LivePage]
    private(set) var front = 0
    private(set) var standings = [Standing.same]
    /// How large the reply over them is, with the space around it.
    @ObservationIgnored var reply: CGSize? { didSet { for page in all { page.reply = reply } } }
    @ObservationIgnored private var shown: Asked.ID?
    @ObservationIgnored private var state: CallState?
    @ObservationIgnored private let make: @MainActor () -> LivePage
    /// Where each was opened. After a reconnection it may be at another port here.
    @ObservationIgnored private var opened: [URL?] = [nil]
    @ObservationIgnored private var turns = 0
    /// Their Mac could not be reached the last time they were shown.
    @ObservationIgnored private var wasOutOfReach = false
    /// The mark the person is at.
    @ObservationIgnored private var mark: Int?

    /// Nobody looks at a page for longer than this before it turns.
    private static let patience = Duration.milliseconds(200)

    init(make: @escaping @MainActor () -> LivePage = { LivePage() }) {
        self.make = make
        all = [make()]
    }

    var page: LivePage { all[front] }
    var standing: Standing { standings[front] }
    /// How often the person has turned to any of them.
    var uses: Int { all.reduce(0) { $0 + $1.uses } }

    /// Opens the pages of a call that has just come, and again those whose server is back.
    func show(_ asked: Asked, standings now: [Standing]) {
        let pages = asked.pages
        guard !pages.isEmpty, now.count == pages.count else { return }
        let isNew = shown != asked.id
        // What the person was asked for is over, and a page may still be listening.
        if isNew || state != asked.state { stopRecording() }
        state = asked.state
        if isNew {
            shown = asked.id
            turns += 1
            front = 0
            if all.count > pages.count { all.removeLast(all.count - pages.count) }
            while all.count < pages.count { all.append(make()) }
            for page in all { page.reply = reply }
            opened = pages.map { _ in nil }
            standings = pages.map { _ in .same }
        }
        let isBack = wasOutOfReach && !asked.isOutOfReach
        wasOutOfReach = asked.isOutOfReach
        // Once it is answered there is nothing to look at in particular.
        let marks = asked.state == .waiting ? asked.call.marks : []
        for (index, page) in all.enumerated() {
            page.marking.mark(marks, anew: isNew)
            if isNew { page.marking.go(to: mark, smoothly: false) }
            guard now[index] == .same, let address = pages[index].address else { continue }
            if standings[index] != .same || opened[index] != address {
                opened[index] = address
                page.open(address)
            } else if isBack {
                page.reached(address)
            }
        }
        if standings != now { standings = now }
    }

    func stopRecording() { for page in all { page.stopRecording() } }

    /// Goes to a mark in all of them, so that it is in view in whichever comes to the front.
    func go(to mark: Int?, smoothly: Bool = true) {
        self.mark = mark
        for (index, page) in all.enumerated() { page.marking.go(to: mark, smoothly: smoothly && index == front) }
    }

    /// The marks that were in none of the pages.
    func missing(of count: Int) -> Set<Int> {
        Set(0..<count).subtracting(all.reduce(into: []) { $0.formUnion($1.marking.found) })
    }

    /// Brings another version to the front, scrolled as far as this one.
    func turn(to index: Int) {
        guard all.indices.contains(index) else { return }
        turns += 1
        let (turn, from, to) = (turns, page, all[index])
        guard index != front else { return }
        from.stopPointing()
        let come = { [weak self] in
            guard let self, turn == turns, front != index else { return }
            from.stopRecording()
            front = index
            Task { await to.measure() }
        }
        Task {
            await to.scroll(to: from.scrolled())
            await to.marking.stay(with: from.marking)
            come()
        }
        // A page that is busy with something does not answer.
        Task {
            try? await Task.sleep(for: Self.patience)
            come()
        }
    }
}
