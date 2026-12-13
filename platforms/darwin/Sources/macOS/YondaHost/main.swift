import YondaHostKit
import YondaSupport

// Only the sharing half of Yonda, with no interface: lets other machines see and control this
// Mac's windows until it is stopped. The Yonda app does the same from a switch in its settings.
//
//   YondaHost [--test-pattern] [--socket <path>]
HostCommand.run(Arguments())
