import Foundation
import YondaCore

extension DevServer {
    /// The project, without the branch that follows it in a worktree.
    var name: String { project.map { Self.parts(of: $0).name } ?? process }
    var branch: String? { project.flatMap { Self.parts(of: $0).branch } }

    /// The port that leads to it on this Mac, which is the one to say wherever it is said.
    var portHere: UInt16 { localPort ?? port }
    /// The same, with the one it has on its own Mac where that is another.
    var ports: String { portHere == port ? String(port) : "\(portHere) → \(port)" }

    /// The address, and what the second port is, for whoever rests the pointer on it. Nil where the
    /// address says it all.
    func portNote(on host: String) -> String? {
        guard portHere != port else { return nil }
        return "localhost:\(portHere)\n" + String(localized: "Port \(String(port)) on \(host)")
    }

    static func parts(of project: String) -> (name: String, branch: String?) {
        let parts = project.split(separator: " · ", maxSplits: 1).map(String.init)
        return (parts.first ?? project, parts.count == 2 ? parts[1] : nil)
    }
}
