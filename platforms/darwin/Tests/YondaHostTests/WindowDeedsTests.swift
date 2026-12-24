import Testing
import YondaCore
@testable import YondaHostKit

@Suite struct WindowDeedsTests {
    private typealias Seen = WindowDeeds.Seen
    private typealias Shortcut = WindowDeeds.Shortcut

    @Test func quittingIsNotOfferedWhereItWouldCostMoreThanTheApp() {
        #expect(WindowDeeds.offered(to: .init(), canControl: true) == [.close, .quit])
        for owner: WindowDeeds.Owner in [
            .init(isRegular: false), .init(isFinder: true), .init(isYonda: true), .init(hasSystemExtension: true),
        ] {
            #expect(WindowDeeds.offered(to: owner, canControl: true) == [.close])
        }
        #expect(WindowDeeds.offered(to: .init(), canControl: false).isEmpty)
    }

    @Test func whatIsNotAllowedHereIsSaidInACodeToo() {
        struct Broken: Error {}
        guard case .Refused(let message, "noControl") = InputInjector.notAllowed else { return #expect(Bool(false)) }
        // How version 0.2.0 of the viewer knows it, and how this one knows 0.2.0.
        #expect(message.hasPrefix("Yonda is not allowed to control this Mac yet."))
        guard case .Refused(let words, "noScreen") = ScreenWindowProvider.refusal(for: Broken(), canSee: false) else { return #expect(Bool(false)) }
        #expect(words.hasPrefix("Yonda is not allowed to see this Mac's screen yet."))
        guard case .Failed = ScreenWindowProvider.refusal(for: Broken(), canSee: true) else { return #expect(Bool(false)) }
    }

    @Test func aWindowIsClosedOnlyOnceTwoThingsSaySo() {
        #expect(WindowDeeds.closing(Seen()) == nil)
        // The host changed desktop.
        #expect(WindowDeeds.closing(Seen(isListed: false)) == nil)
        #expect(WindowDeeds.closing(Seen(isInvalid: true)) == nil)
        #expect(WindowDeeds.closing(Seen(isListed: false, isInvalid: true)) == .done)
        // Some applications quit with their last window.
        #expect(WindowDeeds.closing(Seen(hasQuit: true)) == .done)
    }

    @Test func aQuestionIsToldApartFromARefusal() {
        #expect(WindowDeeds.closing(Seen(hasSheet: true)) == .asks)
        #expect(WindowDeeds.closing(Seen(asksAnew: true)) == .asks)
        #expect(WindowDeeds.quitting(Seen()) == nil)
        #expect(WindowDeeds.quitting(Seen(asksAnew: true)) == .asks)
        #expect(WindowDeeds.quitting(Seen(hasQuit: true)) == .done)
        // Its windows may go before it does, or without it.
        #expect(WindowDeeds.quitting(Seen(isListed: false, isInvalid: true)) == nil)
    }

    @Test func quitIsFoundByItsKeyInTheMenuOfTheApplicationOnly() {
        let apple = [
            Shortcut(), Shortcut(character: "Q", modifiers: 4), Shortcut(character: "Q", modifiers: 1),
            Shortcut(character: "Q", modifiers: 0),
        ]
        let own = [
            Shortcut(), Shortcut(character: ",", modifiers: 0), Shortcut(character: "H", modifiers: 0),
            Shortcut(character: "Q", modifiers: 2), Shortcut(character: "Q", modifiers: 0),
        ]
        var opened: [[Shortcut]] = []
        func find(_ bar: [[Shortcut]]) -> Int? {
            opened = []
            return WindowDeeds.quitItem(in: bar) {
                opened.append($0)
                return $0
            }
        }
        #expect(find([apple, own, apple]) == 4)
        #expect(opened == [own], "the Apple menu is not even looked into")
        #expect(find([apple, [Shortcut(character: "Q", modifiers: 2)], own]) == nil)
        #expect(find([apple]) == nil)
        #expect(find([]) == nil)
    }
}
