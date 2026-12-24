import Foundation
import YondaCore

/// What went wrong, in the core's own words when it was the core that said so.
public func message(of error: Error) -> String {
    switch error as? YondaError {
    case .Failed(let message), .Refused(let message, _): message
    case nil: error.localizedDescription
    }
}

/// Set YONDA_DEBUG to see, on stderr, what is sent and when pictures start arriving.
public let debugging = ProcessInfo.processInfo.environment["YONDA_DEBUG"] != nil

public func debugLog(_ text: @autoclosure () -> String) {
    if debugging { FileHandle.standardError.write(Data("yonda: \(text())\n".utf8)) }
}

public func printError(_ text: String) {
    FileHandle.standardError.write(Data("yonda: \(text)\n".utf8))
}

/// The words a program was started with, after its name.
public struct Arguments: Sendable {
    public let words: [String]

    public init(_ words: [String] = Array(CommandLine.arguments.dropFirst())) {
        self.words = words
    }

    public func has(_ name: String) -> Bool {
        words.contains(name)
    }

    /// The word after the first `name`.
    public func value(_ name: String) -> String? {
        values(name).first
    }

    /// The word after every `name`.
    public func values(_ name: String) -> [String] {
        words.indices.filter { words[$0] == name && words.indices.contains($0 + 1) }.map { words[$0 + 1] }
    }
}
