import CoreGraphics
import Testing
@testable import YondaHostKit

/// A Mac with windows of which one is in front, and a clock that goes on when somebody waits.
private final class Desk {
    var time = ContinuousClock.now
    var inFront: CGWindowID = 0
    var asked: [CGWindowID] = []
    var raised: [CGWindowID] = []
    var waited = 0
    /// Windows that never come to the front, as some panels, and ones whose app hangs.
    var stubborn: Set<CGWindowID> = []
    var hanging: Set<CGWindowID> = []

    private(set) lazy var front = FrontWindow(
        now: { self.time },
        pause: {
            self.waited += 1
            self.time += .milliseconds(15)
        })

    struct Window: Raisable {
        let window: CGWindowID
        let desk: Desk

        func isInFront() -> Bool? {
            desk.asked.append(window)
            return desk.hanging.contains(window) ? nil : desk.inFront == window
        }

        func raise() {
            desk.raised.append(window)
            if !desk.stubborn.contains(window), !desk.hanging.contains(window) { desk.inFront = window }
        }
    }

    func key(for window: CGWindowID) { front.bring(Window(window: window, desk: self)) }
    func scroll(over window: CGWindowID) { front.bringForScrolling(Window(window: window, desk: self)) }
}

@Suite struct FrontWindowTests {
    @Test func whileTypingInOneWindowItIsNotAskedForEachKey() {
        let desk = Desk()
        desk.key(for: 1)
        #expect(desk.raised == [1])
        desk.asked = []
        desk.time += .milliseconds(249)
        desk.key(for: 1)
        #expect(desk.asked.isEmpty)
        desk.time += .milliseconds(1)
        desk.key(for: 1)
        #expect(desk.asked == [1])
        #expect(desk.raised == [1])
        #expect(desk.waited == 0)
    }

    @Test func aKeyForAnotherWindowTakesThePlaceOfTheFirst() {
        let desk = Desk()
        for window: CGWindowID in [1, 2, 1, 1, 2] {
            desk.key(for: window)
            #expect(desk.inFront == window)
        }
        #expect(desk.raised == [1, 2, 1, 2])
        // Also where the other never got there: it may have taken the first from the front.
        desk.stubborn = [3]
        desk.key(for: 3)
        desk.asked = []
        desk.key(for: 2)
        #expect(desk.asked == [2])
    }

    @Test func aWindowThatDoesNotComeIsWaitedForHalfASecondAtMost() {
        let desk = Desk()
        desk.stubborn = [1]
        let began = desk.time
        desk.key(for: 1)
        #expect(desk.time - began >= .milliseconds(500))
        #expect(desk.time - began < .milliseconds(530))
    }

    @Test func anAppThatHangsIsNotWaitedForAtEachKey() {
        let desk = Desk()
        desk.hanging = [1]
        for _ in 1...10 {
            desk.key(for: 1)
            desk.time += .milliseconds(100)
        }
        #expect(desk.asked == [1])
        #expect(desk.waited == 0)
        desk.time += .seconds(1)
        desk.key(for: 1)
        #expect(desk.asked == [1, 1])
        // Keys for another window go there all the same.
        desk.key(for: 2)
        #expect(desk.inFront == 2)
    }

    @Test func aScrollRaisesItsWindowOnceAsItBegins() {
        let desk = Desk()
        // The second never gets there.
        for window: CGWindowID in [1, 2] {
            desk.stubborn = [2]
            desk.raised = []
            desk.asked = []
            for _ in 1...50 {
                desk.scroll(over: window)
                desk.time += .milliseconds(100)
            }
            #expect(desk.raised == [window])
            #expect(desk.asked == [window])
            #expect(desk.waited == 0)
            desk.time += .milliseconds(899)
            desk.scroll(over: window)
            #expect(desk.asked == [window])
            desk.time += .seconds(1)
            desk.scroll(over: window)
            #expect(desk.asked == [window, window])
        }
    }

    @Test func aScrollGoesOnInFrontAfterAKeyForAnotherWindow() {
        let desk = Desk()
        desk.scroll(over: 1)
        desk.key(for: 1)
        desk.scroll(over: 1)
        #expect(desk.raised == [1])
        desk.key(for: 2)
        desk.scroll(over: 1)
        #expect(desk.inFront == 1)
        // And a key for the other does not land in the one that was scrolled.
        desk.key(for: 2)
        #expect(desk.inFront == 2)
        desk.scroll(over: 1)
        desk.scroll(over: 2)
        #expect(desk.inFront == 2)
    }
}
