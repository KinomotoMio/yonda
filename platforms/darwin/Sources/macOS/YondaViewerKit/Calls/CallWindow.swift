import AppKit
import SwiftUI
import YondaCore
import YondaSupport

/// A window for each page the person was called to: the page, running, and under it the
/// question and their answer. When the agent asks again about the same page, the question
/// changes in the window that is already open. Shared stills get the same room as a
/// page. A question without either has a small window.
public struct CallWindow: Scene {
    private static let (page, ask) = ("call", "ask")
    static let preview = "window-reply"
    private let calls: Calls

    public init(calls: Calls) {
        self.calls = calls
    }

    public var body: some Scene {
        WindowGroup("Call", id: Self.page, for: CallPlace.self) { $place in
            if let place {
                if case .picture = place.about {
                    PictureCallView(place: place, calls: calls)
                } else {
                    CallView(place: place, calls: calls)
                }
            }
        }
        // The page has the top too, with its own bar on it.
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1100, height: 780)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()

        WindowGroup("Call", id: Self.ask, for: CallPlace.self) { $place in
            if let place { AskView(place: place, calls: calls) }
        }
        .windowStyle(.hiddenTitleBar)
        .windowResizability(.contentSize)
        .windowBackgroundDragBehavior(.enabled)
        .defaultPosition(UnitPoint(x: 0.5, y: 0.3))
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()

        WindowGroup("Window picture", id: Self.preview, for: UUID.self) { $id in
            if let id, let preview = calls.previews[id] {
                WindowReplyView(calls: calls, frame: preview.frame, words: preview.words, sent: preview.sent)
                    .onDisappear { calls.previews[id] = nil }
            }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1100, height: 780)
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
    }

    static func id(for place: CallPlace) -> String {
        if case .call = place.about { ask } else { page }
    }
}

struct CallView: View {
    let place: CallPlace
    let calls: Calls
    @State private var pages = CallPages()
    /// A page that scrolls keeps its end clear of this much, and shows through the glass there.
    @State private var replyHeight: CGFloat = 0
    @Environment(\.controlActiveState) private var activity
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var systemScheme

    private var asked: Asked? { calls.current(at: place) }
    private var page: LivePage { pages.page }
    /// What is in front: the page, or one of its versions.
    private var shown: Asked.Shown? { asked?.pages[safe: pages.front] }

    var body: some View {
        PageArea(
            page: page, among: pages.all, title: title, subtitle: subtitle, address: shown?.address, absence: absence, away: away,
            coveredBelow: coveredBelow
        ) {
        } actions: {
            // Nobody waits for the person to have seen something.
            if asked?.onlyTells != true {
                BarGroup {
                    NotNowMenu(calls: calls, asked: asked) { dismiss() } failed: { if let asked { calls.unsent[asked.id] = $0 } }
                        .menuStyle(.button)
                        .padding(.horizontal, 8)
                }
            }
        }
        .overlay(alignment: .bottom) {
            if let asked {
                ReplyView(calls: calls, pages: pages, asked: asked)
                    .id(asked.id)
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
                        // As high as it has been: the page is not to jump whenever it shrinks.
                        replyHeight = max(replyHeight, size.height)
                        pages.reply = CGSize(width: min(size.width, ReplyView.width + 40), height: replyHeight)
                    }
                    // The page is as light or dark as it is, and glass has to go with that.
                    .environment(\.colorScheme, page.isDarkBelow.map { $0 ? .dark : .light } ?? systemScheme)
                    .transition(.blurReplace)
            }
        }
        .animation(.smooth(duration: 0.25), value: asked?.id)
        .frame(minWidth: 560, minHeight: 420)
        .navigationTitle(title)
        .navigationSubtitle(subtitle)
        .task(id: asked.map { [$0.id, $0.state == .waiting ? "waits" : ""] }) { await follow() }
        .onChange(of: activity, initial: true) { _, activity in attend(activity == .key) }
        .onDisappear(perform: close)
    }

    private var coveredBelow: CGFloat {
        page.scrolls || page.marking.isUnderReply ? replyHeight : page.isCramped ? LivePage.smallReply.height : 0
    }

    private var port: UInt16 {
        if let shown { return shown.page.port }
        return if case .page(let port) = place.about { port } else { 0 }
    }
    private var title: String { asked?.project ?? "localhost:\(port)" }

    /// The part of the site, and whose it is when that is not plain.
    private var subtitle: String {
        let path = shown.flatMap { $0.page.path == "/" ? nil : $0.page.path }
        guard let path, let host = place.host else { return path ?? place.host ?? "" }
        return String(localized: "\(path) on \(host)")
    }

    /// Loads the pages for each new call, and again once their servers are back.
    private func follow() async {
        while !Task.isCancelled, let asked {
            let now = await calls.standings(of: asked)
            guard !Task.isCancelled else { return }
            pages.show(asked, standings: now)
            if pages.standing == .same { await page.measure() }
            try? await Task.sleep(for: .seconds(asked.there == nil ? 2 : 0.5))
        }
    }

    private func attend(_ here: Bool) {
        if here { calls.attended = place } else if calls.attended == place { calls.attended = nil }
    }

    /// Closed is not answered. Only what an agent just wanted to be known is known now.
    private func close() {
        attend(false)
        pages.stopRecording()
        if let asked, asked.onlyTells, asked.state == .waiting, calls.begun[asked.id]?.words.isEmpty ?? true {
            let calls = calls
            Task { try? await calls.answer(asked, with: Saying.noted.answer, picture: nil) }
        }
    }

    /// Its Mac cannot be reached. The page is not gone for that, and an answer can be written.
    private var away: Away? {
        guard asked?.isOutOfReach == true else { return nil }
        return Away(words: calls.isMissed ? "\(place.host ?? "") cannot be reached right now." : nil)
    }

    private var absence: PageAbsence? {
        if let away, away.words != nil || page.problem != nil, !page.hasPage || pages.standing != .same, !page.isFile {
            return .unreached(place.host ?? "")
        }
        let served = place.host.map { String(localized: "\(String(port)) of \($0)") } ?? String(port)
        switch pages.standing {
        case .same: return nil
        case .gone:
            return .init(
                title: "This Page Has Stopped", symbol: "moon.zzz",
                reason: "Nothing is served on port \(served) any more. It appears here as soon as it is back.")
        case .another(let project):
            return .init(
                title: "Another Project Is Here Now", symbol: "arrow.triangle.swap",
                reason: "Port \(served) now serves \(project ?? String(localized: "something else")). You were called about \(shown?.project ?? String(localized: "another page")).")
        }
    }
}
