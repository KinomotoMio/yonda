import Foundation
import YondaCore
import YondaSupport

/// Sharing with no interface: serves until the program is stopped.
///
///   --test-pattern   serve one made-up window and no real ones (needs no permissions)
///   --busy           with --test-pattern: a picture that changes all the time
///   --socket <path>  listen somewhere other than ~/.yonda/host.sock
public enum HostCommand {
    public static func run(_ arguments: Arguments) -> Never {
        let testPattern = arguments.has("--test-pattern")
        let provider: WindowProvider =
            testPattern ? TestPatternProvider(busy: arguments.has("--busy")) : ScreenWindowProvider()
        let server: HostServer
        do {
            server = try HostServer.start(socketPath: arguments.value("--socket"), provider: provider)
        } catch {
            printError(message(of: error))
            exit(1)
        }
        print("yonda host \(coreVersion()): serving \(testPattern ? "the test pattern" : "this Mac's windows") at \(server.socketPath())")
        fflush(stdout)
        if !testPattern {
            // A program started from a terminal is allowed what the terminal is allowed.
            if !ScreenWindowProvider.canSeeTheScreen {
                printError("not allowed to see this Mac's windows yet: allow Screen & System Audio Recording in System Settings → Privacy & Security")
            }
            if !InputInjector.isAllowed {
                printError("not allowed to control this Mac yet: allow Accessibility in System Settings → Privacy & Security")
            }
        }

        // Stopping cleanly disconnects the clients and removes the socket.
        let signals = [SIGINT, SIGTERM].map { number -> DispatchSourceSignal in
            signal(number, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
            source.setEventHandler {
                server.stop()
                exit(0)
            }
            source.resume()
            return source
        }
        withExtendedLifetime(signals) { dispatchMain() }
    }
}
