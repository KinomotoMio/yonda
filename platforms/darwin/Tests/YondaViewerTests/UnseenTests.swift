import AppKit
import Testing
import YondaCore
@testable import YondaViewerKit

@MainActor
@Suite struct UnseenTests {
    /// What can be seen and what time it is, for a test to say.
    private final class World {
        var isVisible = true
        var now: TimeInterval = 100
        var said: [Bool] = []
    }

    private func watching(_ world: World, _ view: VideoView? = nil) -> Unseen {
        let unseen = Unseen(view ?? VideoView(frame: .zero))
        unseen.isVisible = { world.isVisible }
        unseen.now = { world.now }
        unseen.changed = { world.said.append($0) }
        return unseen
    }

    @Test func aMomentOutOfSightIsNothing() {
        let world = World()
        let unseen = watching(world)
        world.isVisible = false
        unseen.look()
        world.now += 2
        unseen.look()
        world.isVisible = true
        unseen.look()
        #expect(world.said.isEmpty)
        // Counted anew the next time.
        world.isVisible = false
        unseen.look()
        world.now += 2
        unseen.look()
        #expect(world.said.isEmpty)
    }

    @Test func threeSecondsAreOneRestAndWakingIsImmediate() {
        let world = World()
        let unseen = watching(world)
        world.isVisible = false
        unseen.look()
        world.now += 3
        unseen.look()
        world.now += 60
        unseen.look()
        #expect(world.said == [true])
        #expect(unseen.isResting)
        world.isVisible = true
        unseen.look()
        unseen.look()
        #expect(world.said == [true, false])
    }

    /// Nothing more is heard of a window that stays covered, so it looks by itself.
    @Test func itLooksAgainByItself() async throws {
        let world = World()
        let unseen = watching(world)
        world.isVisible = false
        unseen.look()
        world.now += Unseen.patience - 0.05
        unseen.look()
        world.now += 0.05
        let limit = ContinuousClock.now + .seconds(20)
        while world.said.isEmpty, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
        #expect(world.said == [true])
    }

    @Test func itHearsOfItsOwnWindowOnly() async throws {
        let world = World()
        let view = VideoView(frame: .zero)
        let unseen = watching(world, view)
        // Never ordered in: nothing of them is seen.
        func made() -> NSWindow {
            let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 99, height: 99), styleMask: .titled, backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            return window
        }
        let (own, other) = (made(), made())
        own.contentView = view
        world.isVisible = false
        unseen.look()
        world.now += 3
        func covered(_ window: NSWindow) {
            NotificationCenter.default.post(name: NSWindow.didChangeOcclusionStateNotification, object: window)
        }
        covered(other)
        #expect(world.said.isEmpty)
        covered(own)
        #expect(world.said == [true])
        // Taken out of its window it is not held to be out of sight.
        world.isVisible = true
        own.contentView = nil
        #expect(world.said == [true, false])
        #expect(Unseen(VideoView(frame: .zero)).isVisible())
    }
}
