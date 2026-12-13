import YondaHostKit
import YondaSupport
import YondaViewerKit

// Yonda, the app: view and control another Mac's windows from this one, and let this Mac's
// windows be viewed from another. One program does both, so the same app goes on every Mac.
//
//   Yonda [--host <host>] [--ssh-arg <arg>]... [--remote-yonda <path>]
//   Yonda --serve [--test-pattern] [--socket <path>]   share without any interface
//   Yonda --probe --host <host> ...                    check that a stream arrives and decodes

@main
enum Launcher {
    static func main() {
        let arguments = Arguments()
        if arguments.has("--probe") { ProbeCommand.run(arguments) }
        if arguments.has("--serve") { HostCommand.run(arguments) }
        YondaApp.main()
    }
}
