import YondaCore

extension DevServer {
    /// The project, without the branch that follows it in a worktree.
    var name: String { project.map { Self.parts(of: $0).name } ?? process }
    var branch: String? { project.flatMap { Self.parts(of: $0).branch } }

    static func parts(of project: String) -> (name: String, branch: String?) {
        let parts = project.split(separator: " · ", maxSplits: 1).map(String.init)
        return (parts.first ?? project, parts.count == 2 ? parts[1] : nil)
    }
}
